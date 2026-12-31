//! End-to-end latency measurement, from the camera timestamp on the phone to the virtual camera.
//!
//! The phone and the PC have unrelated clocks. The phone reports its video clock in every
//! `HEARTBEAT_PONG` (`docs/PROTOCOL.md` §3.1). Each pong gives the clock difference with an error of at
//! most half its round trip, plus what the clocks drift apart afterwards. The best one is used.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};

use camcraft_protocol::PongTiming;

/// Pongs considered when estimating the clock difference (about a minute). Round trips can stay long
/// for many seconds while video fills the connection, so a short window loses the good ones.
const CLOCK_WINDOW: usize = 60;

/// Assumed drift between the two clocks, in microseconds per second.
const CLOCK_DRIFT_PPM: i64 = 50;

/// Written frames kept while waiting for their phone report (about 5 seconds at 60 FPS).
const MAX_WAITING_FRAMES: usize = 300;

/// Phone reports kept while waiting for their frames.
const MAX_WAITING_REPORTS: usize = 10;

/// How often a report may be repeated when there is no newer one.
const MAX_REPEATS: u32 = 3;

/// Frames that may be inside the decoder at once.
const MAX_FRAMES_IN_DECODER: usize = 16;

/// Rounding in the comparison of two clock samples.
const CLOCK_ROUNDING_US: i64 = 10;

/// Larger clock differences or round trips (over 30,000 years) are nonsense from the phone.
/// Rejecting them also keeps the arithmetic below from overflowing.
const MAX_CLOCK_US: i64 = 1 << 60;

/// Totals outside this range mean that the frame timestamps do not use the reported clock.
const PLAUSIBLE_TOTAL_US: std::ops::Range<i64> = -100_000..10_000_000;

/// Average latency of recent frames, in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LatencyBreakdown {
    /// Stages before the PC, or `None` if the phone's averages also cover frames that did not
    /// reach the virtual camera, for example because the PC dropped them.
    pub phone: Option<PhoneStages>,
    /// Decoder queue wait, decoding, and conversion.
    pub decode_ms: f64,
    /// Writing to the virtual camera.
    pub output_ms: f64,
    /// Camera timestamp to the end of the virtual camera write.
    pub total_ms: f64,
    /// Slowest of these frames.
    pub max_total_ms: f64,
    /// Largest possible error of `network_ms`, `total_ms`, and `max_total_ms`.
    pub clock_error_ms: f64,
}

/// The part of [`LatencyBreakdown`] that needs the phone's own measurements.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhoneStages {
    /// Camera timestamp until the camera finished the frame: exposure and image processing.
    /// `None` if the phone cannot tell; `encode_ms` then includes it.
    pub camera_ms: Option<f64>,
    /// Finished camera frame to encoded frame.
    pub encode_ms: f64,
    /// Encoded frame to socket write on the phone, including its send queue.
    pub send_ms: f64,
    /// Socket write on the phone to arrival at the decoder queue on this PC.
    pub network_ms: f64,
}

impl LatencyBreakdown {
    /// Latency added after the camera, which is what the targets in `docs/PRD.md` limit, or
    /// `None` if the camera's share is unknown.
    #[must_use]
    pub fn added_ms(&self) -> Option<f64> {
        Some(self.total_ms - self.phone?.camera_ms?)
    }
}

/// Collects latency samples of one connection. Clones share the same data.
#[derive(Debug, Clone, Default)]
pub struct LatencyTracker(Arc<Mutex<State>>);

#[derive(Debug, Clone, Copy)]
struct ClockSample {
    /// Phone clock minus PC clock.
    offset_us: i64,
    rtt_us: i64,
    received_us: u64,
}

impl ClockSample {
    /// Largest expected error when the sample is used for a frame written at `at_us` (PC time).
    fn error_us(&self, at_us: u64) -> i64 {
        let age_us = diff_us(at_us, self.received_us).abs();
        self.rtt_us / 2 + age_us * CLOCK_DRIFT_PPM / 1_000_000
    }

    /// Whether one clock difference explains both samples. If not, a clock was changed.
    fn agrees_with(&self, other: &Self) -> bool {
        let largest_error_us = self.error_us(other.received_us) + other.rtt_us / 2;
        (self.offset_us - other.offset_us).abs() <= largest_error_us + CLOCK_ROUNDING_US
    }
}

/// A frame that reached the virtual camera.
#[derive(Debug, Clone, Copy)]
struct WrittenFrame {
    pts_us: u64,
    received_us: u64,
    decoded_us: u64,
    written_us: u64,
}

#[derive(Debug, Default)]
struct State {
    clock: VecDeque<ClockSample>,
    /// Phone reports waiting until the frames they describe were written.
    phone: VecDeque<PongTiming>,
    /// Frames inside the decoder: camera timestamp and arrival time.
    in_decoder: VecDeque<(u64, u64)>,
    /// Frames waiting for the phone report that describes them.
    written: VecDeque<WrittenFrame>,
    last_report: Option<LatencyBreakdown>,
    calls_without_report: u32,
}

/// Sums over the frames of one report, in microseconds.
#[derive(Debug, Default)]
struct Totals {
    frames: i64,
    camera_us: i64,
    encode_us: i64,
    send_us: i64,
    decode_us: i64,
    output_us: i64,
    total_us: i64,
    max_total_us: i64,
    clock_error_us: i64,
    /// A phone report did not describe exactly the written frames.
    phone_mismatch: bool,
    camera_unknown: bool,
}

fn diff_us(later: u64, earlier: u64) -> i64 {
    later.wrapping_sub(earlier).cast_signed()
}

fn push_bounded<T>(queue: &mut VecDeque<T>, item: T, limit: usize) {
    if queue.len() == limit {
        queue.pop_front();
    }
    queue.push_back(item);
}

impl LatencyTracker {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Forgets everything; call it when a new connection starts.
    pub fn reset(&self) {
        *self.state() = State::default();
    }

    /// Records a pong for the ping sent at `sent_us`, both in PC time.
    pub fn on_pong(&self, sent_us: u64, received_us: u64, timing: PongTiming) {
        let rtt_us = diff_us(received_us, sent_us);
        if !(0..=MAX_CLOCK_US).contains(&rtt_us) {
            return;
        }
        let offset_us = diff_us(timing.clock_us, sent_us).saturating_sub(rtt_us / 2);
        if !(-MAX_CLOCK_US..=MAX_CLOCK_US).contains(&offset_us) {
            return;
        }
        let sample = ClockSample {
            offset_us,
            rtt_us,
            received_us,
        };
        let mut state = self.state();
        if state.clock.iter().any(|other| !sample.agrees_with(other)) {
            // Frames timed with the old clock cannot be combined with the new one. The last
            // report was still measured correctly and expires on its own.
            *state = State {
                last_report: state.last_report,
                calls_without_report: state.calls_without_report,
                ..State::default()
            };
        }
        push_bounded(&mut state.clock, sample, CLOCK_WINDOW);
        push_bounded(&mut state.phone, timing, MAX_WAITING_REPORTS);
    }

    /// Records that the frame with camera timestamp `pts_us` is about to be decoded.
    pub fn on_decode_start(&self, pts_us: u64, received_us: u64) {
        let mut state = self.state();
        push_bounded(
            &mut state.in_decoder,
            (pts_us, received_us),
            MAX_FRAMES_IN_DECODER,
        );
    }

    /// Records that the frame with camera timestamp `pts_us` reached the virtual camera.
    pub fn on_frame_written(&self, pts_us: u64, decoded_us: u64, written_us: u64) {
        let mut state = self.state();
        let Some(index) = state.in_decoder.iter().position(|(pts, _)| *pts == pts_us) else {
            return;
        };
        let frame = WrittenFrame {
            pts_us,
            received_us: state.in_decoder[index].1,
            decoded_us,
            written_us,
        };
        // Frames leave the decoder in order, so older ones were dropped.
        state.in_decoder.drain(..=index);
        push_bounded(&mut state.written, frame, MAX_WAITING_FRAMES);
    }

    /// Returns the averages of the frames described by phone reports since the previous call.
    ///
    /// Pongs and calls are both about a second apart, so a call can find no new report. It then
    /// repeats the last one, but only a few times. `None` means that latency is unknown.
    #[must_use]
    pub fn take_report(&self) -> Option<LatencyBreakdown> {
        let mut state = self.state();
        if let Some(report) = state.new_report() {
            state.last_report = Some(report);
            state.calls_without_report = 0;
        } else {
            state.calls_without_report += 1;
            if state.calls_without_report > MAX_REPEATS {
                state.last_report = None;
            }
        }
        state.last_report
    }
}

impl State {
    fn new_report(&mut self) -> Option<LatencyBreakdown> {
        let newest = *self.written.back()?;
        let clock = self
            .clock
            .iter()
            .copied()
            .min_by_key(|s| s.error_us(newest.written_us))?;

        let mut totals = Totals::default();
        // Frames are written in order, so a report is complete once its last frame was passed.
        while let Some(phone) = self
            .phone
            .pop_front_if(|phone| phone.last_pts_us <= newest.pts_us)
        {
            let frames_before = totals.frames;
            while let Some(frame) = self
                .written
                .pop_front_if(|frame| frame.pts_us <= phone.last_pts_us)
            {
                // Older frames are not described by any report.
                if frame.pts_us >= phone.first_pts_us {
                    totals.add_frame(&frame, &clock);
                }
            }
            totals.add_phone(&phone, totals.frames - frames_before);
        }
        totals.report()
    }
}

impl Totals {
    fn add_frame(&mut self, frame: &WrittenFrame, clock: &ClockSample) {
        let total_us = diff_us(frame.written_us, frame.pts_us).saturating_add(clock.offset_us);
        if !PLAUSIBLE_TOTAL_US.contains(&total_us) {
            return;
        }
        self.frames += 1;
        self.decode_us += diff_us(frame.decoded_us, frame.received_us);
        self.output_us += diff_us(frame.written_us, frame.decoded_us);
        self.total_us += total_us;
        self.max_total_us = self.max_total_us.max(total_us);
        self.clock_error_us = self.clock_error_us.max(clock.error_us(frame.written_us));
    }

    /// Adds a phone report of which `frames` frames were just added.
    fn add_phone(&mut self, phone: &PongTiming, frames: i64) {
        if frames == 0 {
            return;
        }
        self.phone_mismatch |= frames != i64::from(phone.frames);
        self.camera_unknown |= phone.camera_us == 0;
        self.camera_us += frames * i64::from(phone.camera_us);
        self.encode_us += frames * i64::from(phone.encode_us);
        self.send_us += frames * i64::from(phone.send_us);
    }

    fn report(&self) -> Option<LatencyBreakdown> {
        if self.frames == 0 {
            return None;
        }
        let average_ms = |sum_us: i64| sum_us as f64 / self.frames as f64 / 1000.0;
        let phone = (!self.phone_mismatch).then(|| {
            let until_encoded_us = self.camera_us + self.encode_us;
            let measured_us = until_encoded_us + self.send_us + self.decode_us + self.output_us;
            let (camera_ms, encode_us) = if self.camera_unknown {
                (None, until_encoded_us)
            } else {
                (Some(average_ms(self.camera_us)), self.encode_us)
            };
            PhoneStages {
                camera_ms,
                encode_ms: average_ms(encode_us),
                send_ms: average_ms(self.send_us),
                // Can come out slightly negative because of the clock error.
                network_ms: average_ms(self.total_us - measured_us).max(0.0),
            }
        });
        Some(LatencyBreakdown {
            phone,
            decode_ms: average_ms(self.decode_us),
            output_ms: average_ms(self.output_us),
            total_ms: average_ms(self.total_us),
            max_total_ms: self.max_total_us as f64 / 1000.0,
            clock_error_ms: self.clock_error_us as f64 / 1000.0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Phone clock minus PC clock.
    const OFFSET: i64 = -1_700_000_000_000_000;
    const PC_START: u64 = 1_790_000_000_000_000;

    fn phone_time(pc_us: u64) -> u64 {
        pc_us.wrapping_add_signed(OFFSET)
    }

    /// Sends a ping at `sent` whose trip takes `there` and `back` microseconds. The answer
    /// describes `frames` frames captured from `first` to `last` (PC time).
    fn pong_for(
        tracker: &LatencyTracker,
        (sent, there, back): (u64, u64, u64),
        (first, last, frames): (u64, u64, u32),
    ) {
        let timing = PongTiming {
            clock_us: phone_time(sent + there),
            first_pts_us: phone_time(first),
            last_pts_us: phone_time(last),
            frames,
            camera_us: 12_000,
            encode_us: 8_000,
            send_us: 1_000,
        };
        tracker.on_pong(sent, sent + there + back, timing);
    }

    /// Like [`pong_for`] with one frame, captured at `captured`.
    fn pong(tracker: &LatencyTracker, sent: u64, there: u64, back: u64, captured: u64) {
        pong_for(tracker, (sent, there, back), (captured, captured, 1));
    }

    /// A frame captured at `captured` that arrives after 24 ms, decodes in 5 ms, writes in 1 ms.
    fn frame(tracker: &LatencyTracker, captured: u64) {
        let pts = phone_time(captured);
        tracker.on_decode_start(pts, captured + 24_000);
        tracker.on_frame_written(pts, captured + 29_000, captured + 30_000);
    }

    fn assert_close(actual: f64, expected: f64) {
        assert!((actual - expected).abs() < 0.001, "{actual} != {expected}");
    }

    #[test]
    fn splits_the_total_into_stages_despite_unrelated_clocks() {
        let tracker = LatencyTracker::default();
        for i in 0..60 {
            frame(&tracker, PC_START + i * 16_667);
        }
        let last = PC_START + 59 * 16_667;
        pong_for(&tracker, (last, 1_000, 1_000), (PC_START, last, 60));
        let report = tracker.take_report().unwrap();
        assert_close(report.total_ms, 30.0);
        assert_close(report.max_total_ms, 30.0);
        let phone = report.phone.unwrap();
        assert_close(phone.camera_ms.unwrap(), 12.0);
        assert_close(phone.encode_ms, 8.0);
        assert_close(report.added_ms().unwrap(), 18.0);
        assert_close(phone.send_ms, 1.0);
        assert_close(phone.network_ms, 3.0);
        assert_close(report.decode_ms, 5.0);
        assert_close(report.output_ms, 1.0);
        // Half of 2 ms, plus 50 ppm drift over the second between the first frame and the pong.
        assert_close(report.clock_error_ms, 1.047);
    }

    #[test]
    fn phone_stages_are_combined_only_with_the_frames_they_describe() {
        let tracker = LatencyTracker::default();
        let second = PC_START + 1_000_000;
        frame(&tracker, PC_START);
        pong(&tracker, PC_START + 40_000, 1_000, 1_000, PC_START);
        // Much slower, and not described by a phone report yet.
        let pts = phone_time(second);
        tracker.on_decode_start(pts, second + 100_000);
        tracker.on_frame_written(pts, second + 199_000, second + 200_000);
        let report = tracker.take_report().unwrap();
        assert_close(report.total_ms, 30.0);
        assert_close(report.phone.unwrap().network_ms, 3.0);

        let sent = second + 210_000;
        let timing = PongTiming {
            clock_us: phone_time(sent + 1_000),
            first_pts_us: pts,
            last_pts_us: pts,
            frames: 1,
            camera_us: 60_000,
            encode_us: 30_000,
            send_us: 5_000,
        };
        tracker.on_pong(sent, sent + 2_000, timing);
        let report = tracker.take_report().unwrap();
        assert_close(report.total_ms, 200.0);
        let phone = report.phone.unwrap();
        assert_close(phone.camera_ms.unwrap(), 60.0);
        assert_close(phone.network_ms, 5.0);
    }

    #[test]
    fn a_report_waits_until_its_last_frame_was_written() {
        let tracker = LatencyTracker::default();
        let last = PC_START + 16_667;
        frame(&tracker, PC_START);
        pong_for(&tracker, (last, 1_000, 1_000), (PC_START, last, 2));
        assert_eq!(tracker.take_report(), None);
        // The last frame was dropped on the PC, but a newer one shows that it is not coming.
        frame(&tracker, last + 16_667);
        let report = tracker.take_report().unwrap();
        assert_close(report.total_ms, 30.0);
        assert_close(report.max_total_ms, 30.0);
        assert_close(report.decode_ms, 5.0);
        // The phone's averages include the dropped frame.
        assert_eq!(report.phone, None);
        assert_eq!(report.added_ms(), None);
    }

    #[test]
    fn frames_the_phone_left_out_are_ignored() {
        let tracker = LatencyTracker::default();
        let (left_out, described) = (PC_START, PC_START + 16_667);
        let pts = phone_time(left_out);
        tracker.on_decode_start(pts, left_out + 100_000);
        tracker.on_frame_written(pts, left_out + 199_000, left_out + 200_000);
        frame(&tracker, described);
        pong(&tracker, described, 1_000, 1_000, described);
        let report = tracker.take_report().unwrap();
        assert_close(report.max_total_ms, 30.0);
        assert_close(report.phone.unwrap().network_ms, 3.0);
    }

    #[test]
    fn an_unknown_camera_time_stays_part_of_encoding() {
        let tracker = LatencyTracker::default();
        frame(&tracker, PC_START);
        let timing = PongTiming {
            clock_us: phone_time(PC_START + 1_000),
            first_pts_us: phone_time(PC_START),
            last_pts_us: phone_time(PC_START),
            frames: 1,
            camera_us: 0,
            encode_us: 20_000,
            send_us: 1_000,
        };
        tracker.on_pong(PC_START, PC_START + 2_000, timing);
        let report = tracker.take_report().unwrap();
        assert_eq!(report.added_ms(), None);
        let phone = report.phone.unwrap();
        assert_eq!(phone.camera_ms, None);
        assert_close(phone.encode_ms, 20.0);
        assert_close(phone.network_ms, 3.0);
    }

    #[test]
    fn a_report_is_repeated_briefly_and_then_expires() {
        let tracker = LatencyTracker::default();
        frame(&tracker, PC_START);
        pong(&tracker, PC_START, 1_000, 1_000, PC_START);
        let report = tracker.take_report();
        assert!(report.is_some());
        for _ in 0..MAX_REPEATS {
            assert_eq!(tracker.take_report(), report);
        }
        assert_eq!(tracker.take_report(), None);
    }

    #[test]
    fn slow_uneven_pongs_do_not_disturb_a_good_estimate() {
        let tracker = LatencyTracker::default();
        pong(&tracker, PC_START, 1_000, 1_000, PC_START);
        let captured = PC_START + 40_000_000;
        for i in 1..=40 {
            let sent = PC_START + i * 1_000_000;
            pong(&tracker, sent, 80_000, 1_000, captured);
        }
        frame(&tracker, captured);
        let report = tracker.take_report().unwrap();
        assert_close(report.total_ms, 30.0);
        // Half of 2 ms, plus 40 seconds of possible drift.
        assert_close(report.clock_error_ms, 3.001);
    }

    #[test]
    fn a_newer_pong_wins_once_drift_outweighs_its_longer_round_trip() {
        let tracker = LatencyTracker::default();
        let captured = PC_START + 50_000_000;
        pong(&tracker, PC_START, 1_000, 1_000, PC_START);
        pong(&tracker, captured, 2_000, 2_000, captured);
        frame(&tracker, captured);
        assert_close(tracker.take_report().unwrap().clock_error_ms, 2.001);
    }

    #[test]
    fn the_error_covers_the_frame_furthest_from_the_clock_sample() {
        let tracker = LatencyTracker::default();
        let last = PC_START + 4_000_000;
        frame(&tracker, PC_START);
        frame(&tracker, last);
        pong_for(&tracker, (last, 1_000, 1_000), (PC_START, last, 2));
        // The first frame was written 3.972 seconds before the pong arrived.
        assert_close(tracker.take_report().unwrap().clock_error_ms, 1.198);
    }

    #[test]
    fn a_changed_clock_replaces_the_old_estimate() {
        let tracker = LatencyTracker::default();
        frame(&tracker, PC_START - 1_000_000);
        pong(&tracker, PC_START, 1_000, 1_000, PC_START - 1_000_000);
        // The PC clock was set back by one hour; frames and pongs now use the new PC time.
        let sent = PC_START - 3_600_000_000;
        let pts = phone_time(PC_START);
        let timing = PongTiming {
            clock_us: phone_time(PC_START + 4_000),
            first_pts_us: pts,
            last_pts_us: pts,
            frames: 1,
            camera_us: 0,
            encode_us: 20_000,
            send_us: 1_000,
        };
        tracker.on_pong(sent, sent + 8_000, timing);
        assert_eq!(tracker.take_report(), None);
        tracker.on_decode_start(pts, sent + 24_000);
        tracker.on_frame_written(pts, sent + 29_000, sent + 30_000);
        let report = tracker.take_report().unwrap();
        assert_close(report.total_ms, 30.0);
        assert_close(report.clock_error_ms, 4.001);
    }

    #[test]
    fn a_small_clock_step_replaces_the_old_estimate() {
        let tracker = LatencyTracker::default();
        frame(&tracker, PC_START);
        pong(&tracker, PC_START, 1_000, 1_000, PC_START);
        let before_step = tracker.take_report();
        assert_close(before_step.unwrap().total_ms, 30.0);

        // Time synchronization sets the PC clock back by 20 ms.
        let step = 20_000;
        let second = PC_START + 1_000_000;
        frame(&tracker, second);
        let timing = |captured: u64| PongTiming {
            clock_us: phone_time(captured + 51_000),
            first_pts_us: phone_time(captured),
            last_pts_us: phone_time(captured),
            frames: 1,
            camera_us: 12_000,
            encode_us: 8_000,
            send_us: 1_000,
        };
        let sent = second + 50_000 - step;
        tracker.on_pong(sent, sent + 2_000, timing(second));
        // The frame was timed with the old clock, so the last report is only repeated.
        assert_eq!(tracker.take_report(), before_step);

        let third = second + 1_000_000;
        let pts = phone_time(third);
        tracker.on_decode_start(pts, third + 24_000 - step);
        tracker.on_frame_written(pts, third + 39_000 - step, third + 40_000 - step);
        let sent = third + 50_000 - step;
        tracker.on_pong(sent, sent + 2_000, timing(third));
        assert_close(tracker.take_report().unwrap().total_ms, 40.0);
    }

    #[test]
    fn nonsense_from_the_phone_is_rejected_without_overflow() {
        let tracker = LatencyTracker::default();
        pong(&tracker, PC_START, 1_000, 1_000, PC_START);
        let timing = |clock_us| PongTiming {
            clock_us,
            first_pts_us: 0,
            last_pts_us: 0,
            frames: 1,
            camera_us: u32::MAX,
            encode_us: u32::MAX,
            send_us: u32::MAX,
        };
        for clock_us in [
            PC_START + (1 << 63),
            PC_START + (1 << 63) - 1,
            PC_START + (1 << 62),
            u64::MAX,
        ] {
            tracker.on_pong(PC_START, PC_START + 2, timing(clock_us));
        }
        // The phone also returns the time of the ping.
        for sent_us in [0, u64::MAX, PC_START + (1 << 63), PC_START + (1 << 63) + 1] {
            tracker.on_pong(sent_us, PC_START, timing(phone_time(PC_START)));
        }
        for pts_us in [0, 1 << 63, u64::MAX] {
            tracker.on_decode_start(pts_us, PC_START);
            tracker.on_frame_written(pts_us, PC_START, PC_START);
            let _ = tracker.take_report();
        }

        let tracker = LatencyTracker::default();
        pong(&tracker, PC_START, 1_000, 1_000, PC_START);
        tracker.on_pong(PC_START, PC_START + 2, timing(PC_START + (1 << 63)));
        frame(&tracker, PC_START);
        assert_close(tracker.take_report().unwrap().total_ms, 30.0);
    }

    #[test]
    fn delayed_decoder_output_is_matched_to_its_own_arrival() {
        let tracker = LatencyTracker::default();
        let (first, second) = (phone_time(PC_START), phone_time(PC_START + 16_000));
        tracker.on_decode_start(first, PC_START + 24_000);
        tracker.on_decode_start(second, PC_START + 40_000);
        // The decoder returns the first frame only after it received the second.
        tracker.on_frame_written(first, PC_START + 45_000, PC_START + 46_000);
        pong(&tracker, PC_START, 1_000, 1_000, PC_START);
        let report = tracker.take_report().unwrap();
        assert_close(report.decode_ms, 21.0);
        assert_close(report.total_ms, 46.0);
    }

    #[test]
    fn reports_nothing_without_phone_timing_or_with_a_foreign_timestamp() {
        let tracker = LatencyTracker::default();
        frame(&tracker, PC_START);
        assert_eq!(tracker.take_report(), None);

        tracker.reset();
        let foreign = phone_time(PC_START) + 3_600_000_000;
        tracker.on_decode_start(foreign, PC_START);
        tracker.on_frame_written(foreign, PC_START, PC_START);
        pong(&tracker, PC_START, 1_000, 1_000, PC_START);
        assert_eq!(tracker.take_report(), None);

        frame(&tracker, PC_START);
        tracker.reset();
        assert_eq!(tracker.take_report(), None);
    }
}
