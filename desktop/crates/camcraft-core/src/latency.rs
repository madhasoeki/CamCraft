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

/// Frames that may be inside the decoder at once.
const MAX_FRAMES_IN_DECODER: usize = 16;

/// A clock difference that moves more than this between pongs means a clock was changed.
const CLOCK_JUMP_US: i64 = 100_000;

/// Totals outside this range mean that the frame timestamps do not use the reported clock.
const PLAUSIBLE_TOTAL_US: std::ops::Range<i64> = -100_000..10_000_000;

/// Average latency per stage since the previous report, in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LatencyBreakdown {
    /// Camera timestamp until the camera finished the frame: exposure and image processing.
    /// Zero if the phone cannot tell; `encode_ms` then includes it.
    pub camera_ms: f64,
    /// Finished camera frame to encoded frame.
    pub encode_ms: f64,
    /// Encoded frame to socket write on the phone, including its send queue.
    pub phone_send_ms: f64,
    /// Socket write on the phone to arrival at the decoder queue on this PC.
    pub network_ms: f64,
    /// Decoder queue wait, decoding, and conversion.
    pub decode_ms: f64,
    /// Writing to the virtual camera.
    pub output_ms: f64,
    /// Camera timestamp to the end of the virtual camera write.
    pub total_ms: f64,
    /// Slowest frame since the previous report.
    pub max_total_ms: f64,
    /// Largest possible error of `network_ms`, `total_ms`, and `max_total_ms`.
    pub clock_error_ms: f64,
}

impl LatencyBreakdown {
    /// Latency added after the camera, which is what the targets in `docs/PRD.md` limit.
    #[must_use]
    pub fn added_ms(&self) -> f64 {
        self.total_ms - self.camera_ms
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
    /// Largest expected error when the sample is used at `now_us` (PC time).
    fn error_us(&self, now_us: u64) -> i64 {
        let age_us = diff_us(now_us, self.received_us).max(0);
        self.rtt_us / 2 + age_us / 1_000_000 * CLOCK_DRIFT_PPM
    }
}

#[derive(Debug, Default)]
struct State {
    clock: VecDeque<ClockSample>,
    phone: Option<PongTiming>,
    /// Frames inside the decoder: camera timestamp and arrival time.
    in_decoder: VecDeque<(u64, u64)>,
    totals: Totals,
}

#[derive(Debug, Default)]
struct Totals {
    frames: i64,
    decode_us: i64,
    output_us: i64,
    total_us: i64,
    max_total_us: i64,
}

fn diff_us(later: u64, earlier: u64) -> i64 {
    later.wrapping_sub(earlier).cast_signed()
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
        if rtt_us < 0 {
            return;
        }
        let sample = ClockSample {
            offset_us: diff_us(timing.clock_us, sent_us) - rtt_us / 2,
            rtt_us,
            received_us,
        };
        let mut state = self.state();
        if let Some(last) = state.clock.back() {
            let tolerance = CLOCK_JUMP_US + (last.rtt_us + rtt_us) / 2;
            if (sample.offset_us - last.offset_us).abs() > tolerance {
                state.clock.clear();
            }
        }
        if state.clock.len() == CLOCK_WINDOW {
            state.clock.pop_front();
        }
        state.clock.push_back(sample);
        state.phone = Some(timing);
    }

    /// Records that the frame with camera timestamp `pts_us` is about to be decoded.
    pub fn on_decode_start(&self, pts_us: u64, received_us: u64) {
        let mut state = self.state();
        if state.in_decoder.len() == MAX_FRAMES_IN_DECODER {
            state.in_decoder.pop_front();
        }
        state.in_decoder.push_back((pts_us, received_us));
    }

    /// Records that the frame with camera timestamp `pts_us` was decoded and written.
    pub fn on_frame_written(&self, pts_us: u64, decoded_us: u64, written_us: u64) {
        let mut state = self.state();
        let Some(index) = state.in_decoder.iter().position(|(pts, _)| *pts == pts_us) else {
            return;
        };
        let received_us = state.in_decoder[index].1;
        // Frames leave the decoder in order, so older ones were dropped.
        state.in_decoder.drain(..=index);

        let Some(clock) = state.best_clock() else {
            return;
        };
        let total_us = diff_us(written_us, pts_us) + clock.offset_us;
        if !PLAUSIBLE_TOTAL_US.contains(&total_us) {
            return;
        }
        let totals = &mut state.totals;
        totals.frames += 1;
        totals.decode_us += diff_us(decoded_us, received_us);
        totals.output_us += diff_us(written_us, decoded_us);
        totals.total_us += total_us;
        totals.max_total_us = totals.max_total_us.max(total_us);
    }

    /// Returns the averages since the previous call, or `None` without frames or phone timing.
    #[must_use]
    pub fn take_report(&self) -> Option<LatencyBreakdown> {
        let mut state = self.state();
        let totals = std::mem::take(&mut state.totals);
        let (clock, phone) = (state.best_clock()?, state.phone?);
        let clock_error_us = clock.error_us(state.clock.back()?.received_us);
        if totals.frames == 0 {
            return None;
        }
        let average_ms = |sum_us: i64| sum_us as f64 / totals.frames as f64 / 1000.0;
        let camera_ms = f64::from(phone.camera_us) / 1000.0;
        let encode_ms = f64::from(phone.encode_us) / 1000.0;
        let phone_send_ms = f64::from(phone.send_us) / 1000.0;
        let decode_ms = average_ms(totals.decode_us);
        let output_ms = average_ms(totals.output_us);
        let total_ms = average_ms(totals.total_us);
        let measured_ms = camera_ms + encode_ms + phone_send_ms + decode_ms + output_ms;
        Some(LatencyBreakdown {
            camera_ms,
            encode_ms,
            phone_send_ms,
            // Can come out slightly negative because of the clock error.
            network_ms: (total_ms - measured_ms).max(0.0),
            decode_ms,
            output_ms,
            total_ms,
            max_total_ms: totals.max_total_us as f64 / 1000.0,
            clock_error_ms: clock_error_us as f64 / 1000.0,
        })
    }
}

impl State {
    fn best_clock(&self) -> Option<ClockSample> {
        let now_us = self.clock.back()?.received_us;
        self.clock
            .iter()
            .copied()
            .min_by_key(|s| s.error_us(now_us))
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

    fn timing(clock_us: u64) -> PongTiming {
        PongTiming {
            clock_us,
            camera_us: 12_000,
            encode_us: 8_000,
            send_us: 1_000,
        }
    }

    /// Sends a ping at `sent` whose trip takes `there` and `back` microseconds.
    fn pong(tracker: &LatencyTracker, sent: u64, there: u64, back: u64) {
        let timing = timing(phone_time(sent + there));
        tracker.on_pong(sent, sent + there + back, timing);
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
        pong(&tracker, PC_START, 1_000, 1_000);
        for i in 0..60 {
            frame(&tracker, PC_START + i * 16_667);
        }
        let report = tracker.take_report().unwrap();
        assert_close(report.total_ms, 30.0);
        assert_close(report.max_total_ms, 30.0);
        assert_close(report.camera_ms, 12.0);
        assert_close(report.encode_ms, 8.0);
        assert_close(report.added_ms(), 18.0);
        assert_close(report.phone_send_ms, 1.0);
        assert_close(report.network_ms, 3.0);
        assert_close(report.decode_ms, 5.0);
        assert_close(report.output_ms, 1.0);
        assert_close(report.clock_error_ms, 1.0);
        assert_eq!(
            tracker.take_report(),
            None,
            "a report covers new frames only"
        );
    }

    #[test]
    fn slow_uneven_pongs_do_not_disturb_a_good_estimate() {
        let tracker = LatencyTracker::default();
        pong(&tracker, PC_START, 1_000, 1_000);
        for i in 1..=40 {
            pong(&tracker, PC_START + i * 1_000_000, 80_000, 1_000);
        }
        frame(&tracker, PC_START + 41_000_000);
        let report = tracker.take_report().unwrap();
        assert_close(report.total_ms, 30.0);
        // Half of 2 ms, plus 40 seconds of possible drift.
        assert_close(report.clock_error_ms, 3.0);
    }

    #[test]
    fn a_newer_pong_wins_once_drift_outweighs_its_longer_round_trip() {
        let tracker = LatencyTracker::default();
        pong(&tracker, PC_START, 1_000, 1_000);
        pong(&tracker, PC_START + 50_000_000, 2_000, 2_000);
        frame(&tracker, PC_START + 50_000_000);
        assert_close(tracker.take_report().unwrap().clock_error_ms, 2.0);
    }

    #[test]
    fn a_changed_clock_replaces_the_old_estimate() {
        let tracker = LatencyTracker::default();
        pong(&tracker, PC_START, 1_000, 1_000);
        // The PC clock was set back by one hour; frames and pongs now use the new PC time.
        let hour = 3_600_000_000;
        let sent = PC_START - hour;
        tracker.on_pong(sent, sent + 8_000, timing(phone_time(PC_START + 4_000)));
        let pts = phone_time(PC_START);
        tracker.on_decode_start(pts, sent + 24_000);
        tracker.on_frame_written(pts, sent + 29_000, sent + 30_000);
        let report = tracker.take_report().unwrap();
        assert_close(report.total_ms, 30.0);
        assert_close(report.clock_error_ms, 4.0);
    }

    #[test]
    fn delayed_decoder_output_is_matched_to_its_own_arrival() {
        let tracker = LatencyTracker::default();
        pong(&tracker, PC_START, 1_000, 1_000);
        let (first, second) = (phone_time(PC_START), phone_time(PC_START + 16_000));
        tracker.on_decode_start(first, PC_START + 24_000);
        tracker.on_decode_start(second, PC_START + 40_000);
        // The decoder returns the first frame only after it received the second.
        tracker.on_frame_written(first, PC_START + 45_000, PC_START + 46_000);
        let report = tracker.take_report().unwrap();
        assert_close(report.decode_ms, 21.0);
        assert_close(report.total_ms, 46.0);
    }

    #[test]
    fn reports_nothing_without_phone_timing_or_with_a_foreign_timestamp() {
        let tracker = LatencyTracker::default();
        frame(&tracker, PC_START);
        assert_eq!(tracker.take_report(), None);

        pong(&tracker, PC_START, 1_000, 1_000);
        tracker.on_decode_start(5, PC_START);
        tracker.on_frame_written(5, PC_START, PC_START);
        assert_eq!(tracker.take_report(), None);

        frame(&tracker, PC_START);
        tracker.reset();
        assert_eq!(tracker.take_report(), None);
    }
}
