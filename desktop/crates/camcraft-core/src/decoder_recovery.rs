//! H.264 decoder recovery state machine and keyframe request throttling.

use std::time::{Duration, Instant};

/// Minimum interval between outbound keyframe recovery requests.
pub const KEYFRAME_REQUEST_COOLDOWN: Duration = Duration::from_secs(1);

/// Maximum expected inter-frame PTS gap (microseconds) before suspecting dropped packets.
pub const MAX_INTER_FRAME_GAP_US: u64 = 500_000;

/// Number of consecutive P-frames producing zero decoded pictures before requesting a keyframe.
pub const MAX_EMPTY_P_FRAMES: u32 = 3;

/// Reason why the decoder recovery tracker requested a fresh IDR keyframe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyframeRequestReason {
    MissingInitialKeyframe,
    FrameDropped,
    PtsDiscontinuity,
    DecodeError,
    ConsecutiveEmptyPFrames,
}

/// Decision produced by [`KeyframeRecoveryTracker::on_before_decode`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreDecodeAction {
    Decode,
    DecodeAndRequest(KeyframeRequestReason),
    SkipUntilKeyframe {
        request: Option<KeyframeRequestReason>,
    },
}

/// Pure, time-injectable state machine governing H.264 decoder recovery and keyframe requests.
#[derive(Debug, Clone)]
pub struct KeyframeRecoveryTracker {
    cooldown: Duration,
    has_decoded_keyframe: bool,
    awaiting_keyframe: bool,
    awaiting_reason: KeyframeRequestReason,
    last_pts_us: Option<u64>,
    consecutive_empty_p_frames: u32,
    last_request_at: Option<Instant>,
}

impl Default for KeyframeRecoveryTracker {
    fn default() -> Self {
        Self::new(KEYFRAME_REQUEST_COOLDOWN)
    }
}

impl KeyframeRecoveryTracker {
    /// Creates a new recovery tracker enforcing `cooldown` between emitted requests.
    #[must_use]
    pub fn new(cooldown: Duration) -> Self {
        Self {
            cooldown,
            has_decoded_keyframe: false,
            awaiting_keyframe: false,
            awaiting_reason: KeyframeRequestReason::MissingInitialKeyframe,
            last_pts_us: None,
            consecutive_empty_p_frames: 0,
            last_request_at: None,
        }
    }

    /// Resets stream-level baseline when new SPS/PPS `VIDEO_CONFIG` parameter sets arrive.
    pub fn on_config_received(&mut self) {
        self.has_decoded_keyframe = false;
        self.consecutive_empty_p_frames = 0;
        self.last_pts_us = None;
    }

    /// Records a frame drop detected via sequence discontinuity or queue backpressure.
    pub fn on_frame_dropped(&mut self, now: Instant) -> Option<KeyframeRequestReason> {
        self.awaiting_keyframe = true;
        self.awaiting_reason = KeyframeRequestReason::FrameDropped;
        self.consecutive_empty_p_frames = 0;
        self.try_request(KeyframeRequestReason::FrameDropped, now)
    }

    /// Evaluates whether an incoming packet should be fed to FFmpeg or skipped until an IDR arrives.
    pub fn on_before_decode(
        &mut self,
        pts_us: u64,
        is_keyframe: bool,
        now: Instant,
    ) -> PreDecodeAction {
        if is_keyframe {
            self.last_pts_us = Some(pts_us);
            return PreDecodeAction::Decode;
        }

        if !self.has_decoded_keyframe {
            let request = self.try_request(KeyframeRequestReason::MissingInitialKeyframe, now);
            return PreDecodeAction::SkipUntilKeyframe { request };
        }

        if self.awaiting_keyframe {
            let request = self.try_request(self.awaiting_reason, now);
            return PreDecodeAction::SkipUntilKeyframe { request };
        }

        if let Some(prev_pts) = self.last_pts_us {
            let is_discontinuous =
                pts_us < prev_pts || pts_us.saturating_sub(prev_pts) > MAX_INTER_FRAME_GAP_US;
            self.last_pts_us = Some(pts_us);
            if is_discontinuous
                && let Some(reason) = self.try_request(KeyframeRequestReason::PtsDiscontinuity, now)
            {
                return PreDecodeAction::DecodeAndRequest(reason);
            }
        } else {
            self.last_pts_us = Some(pts_us);
        }

        PreDecodeAction::Decode
    }

    /// Updates state after FFmpeg returns `Ok(())` for a packet that yielded `decoded_count` pictures.
    pub fn on_decode_success(
        &mut self,
        pts_us: u64,
        is_keyframe: bool,
        decoded_count: usize,
        now: Instant,
    ) -> Option<KeyframeRequestReason> {
        if decoded_count > 0 {
            self.consecutive_empty_p_frames = 0;
            self.last_pts_us = Some(pts_us);
            if is_keyframe {
                self.has_decoded_keyframe = true;
                self.awaiting_keyframe = false;
            }
            return None;
        }

        if is_keyframe {
            self.awaiting_keyframe = true;
            self.awaiting_reason = KeyframeRequestReason::DecodeError;
            return self.try_request(KeyframeRequestReason::DecodeError, now);
        }

        self.consecutive_empty_p_frames = self.consecutive_empty_p_frames.saturating_add(1);
        if self.consecutive_empty_p_frames >= MAX_EMPTY_P_FRAMES {
            self.awaiting_keyframe = true;
            self.awaiting_reason = KeyframeRequestReason::ConsecutiveEmptyPFrames;
            return self.try_request(KeyframeRequestReason::ConsecutiveEmptyPFrames, now);
        }

        None
    }

    /// Updates state when FFmpeg fails to decode or flags a frame as corrupt.
    pub fn on_decode_error(&mut self, now: Instant) -> Option<KeyframeRequestReason> {
        self.awaiting_keyframe = true;
        self.awaiting_reason = KeyframeRequestReason::DecodeError;
        self.consecutive_empty_p_frames = 0;
        self.try_request(KeyframeRequestReason::DecodeError, now)
    }

    fn try_request(
        &mut self,
        reason: KeyframeRequestReason,
        now: Instant,
    ) -> Option<KeyframeRequestReason> {
        match self.last_request_at {
            Some(last) if now.saturating_duration_since(last) < self.cooldown => None,
            _ => {
                self.last_request_at = Some(now);
                Some(reason)
            }
        }
    }
}
