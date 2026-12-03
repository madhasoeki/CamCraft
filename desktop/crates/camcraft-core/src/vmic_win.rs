//! Windows WASAPI virtual microphone playback sink (routing to VB-Audio Virtual Cable,
//! VoiceMeeter, or a selected playback device via `cpal`) and pure-Rust `opus1` decoder.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream, StreamConfig};
use opus1::{
    Channels as OpusChannels, OpusDecoder as RawOpusDecoder, SampleRate as OpusSampleRate,
};
use tracing::{debug, info, warn};

use crate::vmic::{
    AudioOutputDeviceInfo, DEFAULT_CHANNELS, DEFAULT_FRAME_SAMPLES, DEFAULT_SAMPLE_RATE,
    DEFAULT_SOURCE_DESCRIPTION, VirtualMicInfo, VmicError, validate_pcm_format,
};
use crate::{AudioOutputSink, CoreError};

const MAX_RING_FRAMES_MS: usize = 80;

/// Returns `true` if the Windows audio device name looks like a known virtual audio cable.
#[must_use]
pub fn is_virtual_cable_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("cable input")
        || lower.contains("vb-audio")
        || lower.contains("voicemeeter")
        || lower.contains("virtual audio")
        || lower.contains("hi-fi cable")
}

/// Enumerates active Windows WASAPI playback devices for routing virtual microphone audio.
#[must_use]
pub fn list_audio_output_devices() -> Vec<AudioOutputDeviceInfo> {
    let host = cpal::default_host();
    let default_name = host
        .default_output_device()
        .and_then(|d| d.description().ok().map(|desc| desc.name().to_owned()));

    let Ok(devices) = host.output_devices() else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for dev in devices {
        if let Ok(desc) = dev.description() {
            let name = desc.name().to_owned();
            let is_default = default_name.as_deref() == Some(name.as_str());
            let is_virtual_cable = is_virtual_cable_name(&name);
            out.push(AudioOutputDeviceInfo {
                name,
                is_virtual_cable,
                is_default,
            });
        }
    }

    out.sort_by(|a, b| {
        b.is_virtual_cable
            .cmp(&a.is_virtual_cable)
            .then_with(|| b.is_default.cmp(&a.is_default))
            .then_with(|| a.name.cmp(&b.name))
    });
    out
}

/// Probes Windows WASAPI devices and provisions metadata targeting a virtual audio cable (or
/// an explicitly selected playback device).
pub fn ensure_virtual_mic() -> Result<VirtualMicInfo, VmicError> {
    ensure_virtual_mic_for_device(None, DEFAULT_CHANNELS)
}

/// Variant accepting channel count (`1` or `2`) for Linux API parity.
pub fn ensure_virtual_mic_with_channels(channels: u16) -> Result<VirtualMicInfo, VmicError> {
    ensure_virtual_mic_for_device(None, channels)
}

/// Resolves a Windows WASAPI playback device (`preferred_device` if given, otherwise auto-detecting
/// VB-Audio Virtual Cable / VoiceMeeter).
pub fn ensure_virtual_mic_for_device(
    preferred_device: Option<&str>,
    channels: u16,
) -> Result<VirtualMicInfo, VmicError> {
    validate_pcm_format(DEFAULT_SAMPLE_RATE, channels)?;
    let devices = list_audio_output_devices();

    let preferred = preferred_device
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"));

    let selected = if let Some(target) = preferred {
        let target_lower = target.to_ascii_lowercase();
        devices
            .iter()
            .find(|d| d.name.eq_ignore_ascii_case(target))
            .or_else(|| {
                devices
                    .iter()
                    .find(|d| d.name.to_ascii_lowercase().contains(&target_lower))
            })
            .cloned()
            .ok_or_else(|| VmicError::BackendStart {
                backend: "WASAPI".to_owned(),
                details: format!("Selected audio output device '{target}' was not found."),
            })?
    } else {
        devices
            .iter()
            .find(|d| d.is_virtual_cable)
            .cloned()
            .ok_or_else(|| VmicError::BackendStart {
                backend: "WASAPI".to_owned(),
                details: "No Virtual Audio Cable detected (e.g. VB-Audio Virtual Cable 'CABLE Input'). Install VB-Cable or choose an output device in the Audio tab.".to_owned(),
            })?
    };

    let source_name = if selected.name.to_ascii_lowercase().contains("cable input") {
        "CABLE Output (VB-Audio Virtual Cable)".to_owned()
    } else {
        selected.name.clone()
    };

    Ok(VirtualMicInfo {
        sink_name: selected.name,
        source_name,
        description: DEFAULT_SOURCE_DESCRIPTION.to_owned(),
        created_sink_module: None,
        created_source_module: None,
    })
}

struct PcmRingBuffer {
    samples: VecDeque<f32>,
    max_samples: usize,
}

impl PcmRingBuffer {
    fn new(max_samples: usize) -> Self {
        Self {
            samples: VecDeque::with_capacity(max_samples),
            max_samples: max_samples.max(256),
        }
    }

    fn push_interleaved_f32(&mut self, data: &[f32]) {
        for &s in data {
            if self.samples.len() >= self.max_samples {
                self.samples.pop_front();
            }
            self.samples.push_back(s);
        }
    }

    fn pop_sample(&mut self) -> f32 {
        self.samples.pop_front().unwrap_or(0.0)
    }
}

/// Windows WASAPI virtual microphone sink streaming decoded S16LE PCM into a virtual audio cable
/// or selected playback device via `cpal`.
pub struct VirtualMicSink {
    sink_name: String,
    source_name: String,
    sample_rate: u32,
    channels: u16,
    device_sample_rate: u32,
    device_channels: u16,
    stream: Option<Stream>,
    ring: Option<Arc<Mutex<PcmRingBuffer>>>,
    resample_scratch: Vec<f32>,
}

// SAFETY: `cpal::Stream` on Windows WASAPI owns its audio client thread safely when moved between
// initialization and the `camcraft-vmic` worker thread; access is single-owner (`&mut self`).
unsafe impl Send for VirtualMicSink {}

impl VirtualMicSink {
    /// Creates a sink targeting an explicit Windows WASAPI playback device name.
    #[must_use]
    pub fn new(sink_name: impl Into<String>, source_name: impl Into<String>) -> Self {
        Self {
            sink_name: sink_name.into(),
            source_name: source_name.into(),
            sample_rate: 0,
            channels: 0,
            device_sample_rate: 0,
            device_channels: 0,
            stream: None,
            ring: None,
            resample_scratch: Vec::new(),
        }
    }

    /// Creates a sink configured from [`VirtualMicInfo`] metadata.
    #[must_use]
    pub fn from_info(info: &VirtualMicInfo) -> Self {
        Self::new(info.sink_name.clone(), info.source_name.clone())
    }

    /// Ensures a virtual cable exists and constructs a [`VirtualMicSink`].
    pub fn ensure_and_create() -> Result<(Self, VirtualMicInfo), VmicError> {
        let info = ensure_virtual_mic()?;
        let sink = Self::from_info(&info);
        Ok((sink, info))
    }

    /// Returns the target Windows playback device name.
    #[must_use]
    pub fn sink_name(&self) -> &str {
        &self.sink_name
    }

    /// Returns the paired virtual microphone capture name.
    #[must_use]
    pub fn source_name(&self) -> &str {
        &self.source_name
    }

    /// Returns `true` if a WASAPI output stream is currently active.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.stream.is_some()
    }

    /// Returns `"wasapi"` when active.
    #[must_use]
    pub fn active_backend(&self) -> Option<&'static str> {
        self.stream.as_ref().map(|_| "wasapi")
    }

    /// Opens the WASAPI playback stream on the configured output device.
    pub fn open(&mut self, sample_rate: u32, channels: u16) -> Result<(), VmicError> {
        validate_pcm_format(sample_rate, channels)?;
        if self.stream.is_some() && self.sample_rate == sample_rate && self.channels == channels {
            return Ok(());
        }
        self.close();

        let host = cpal::default_host();
        let devices = host.output_devices().map_err(|e| VmicError::BackendStart {
            backend: "WASAPI".to_owned(),
            details: e.to_string(),
        })?;

        let target_lower = self.sink_name.to_ascii_lowercase();
        let device = devices
            .into_iter()
            .find(|d| {
                d.description()
                    .ok()
                    .is_some_and(|desc| desc.name().to_ascii_lowercase() == target_lower)
            })
            .ok_or_else(|| VmicError::BackendStart {
                backend: "WASAPI".to_owned(),
                details: format!(
                    "Audio output device '{}' is no longer available.",
                    self.sink_name
                ),
            })?;

        let default_cfg = device
            .default_output_config()
            .map_err(|e| VmicError::BackendStart {
                backend: "WASAPI".to_owned(),
                details: format!("failed to query default output config: {e}"),
            })?;

        let dev_rate = default_cfg.sample_rate();
        let dev_channels = default_cfg.channels();
        let sample_format = default_cfg.sample_format();
        let stream_cfg = StreamConfig {
            channels: dev_channels,
            sample_rate: dev_rate,
            buffer_size: cpal::BufferSize::Default,
        };

        let max_ring =
            ((dev_rate as usize) * usize::from(dev_channels) * MAX_RING_FRAMES_MS) / 1000;
        let ring = Arc::new(Mutex::new(PcmRingBuffer::new(max_ring)));
        let ring_cb = Arc::clone(&ring);

        let err_fn = |err| {
            warn!(error = %err, "WASAPI virtual mic playback stream error");
        };

        let stream = match sample_format {
            SampleFormat::F32 => device.build_output_stream(
                stream_cfg,
                move |out: &mut [f32], _| fill_output_f32(&ring_cb, out),
                err_fn,
                None,
            ),
            SampleFormat::I16 => device.build_output_stream(
                stream_cfg,
                move |out: &mut [i16], _| fill_output_i16(&ring_cb, out),
                err_fn,
                None,
            ),
            SampleFormat::U16 => device.build_output_stream(
                stream_cfg,
                move |out: &mut [u16], _| fill_output_u16(&ring_cb, out),
                err_fn,
                None,
            ),
            other => {
                return Err(VmicError::BackendStart {
                    backend: "WASAPI".to_owned(),
                    details: format!("unsupported WASAPI sample format: {other:?}"),
                });
            }
        }
        .map_err(|e| VmicError::BackendStart {
            backend: "WASAPI".to_owned(),
            details: e.to_string(),
        })?;

        stream.play().map_err(|e| VmicError::BackendStart {
            backend: "WASAPI".to_owned(),
            details: format!("failed to start WASAPI playback: {e}"),
        })?;

        self.sample_rate = sample_rate;
        self.channels = channels;
        self.device_sample_rate = dev_rate;
        self.device_channels = dev_channels;
        self.ring = Some(ring);
        self.stream = Some(stream);

        info!(
            device = %self.sink_name,
            sample_rate,
            channels,
            device_rate = dev_rate,
            device_channels = dev_channels,
            "Opened Windows WASAPI virtual microphone output stream"
        );
        Ok(())
    }

    /// Writes S16LE PCM audio bytes to the backing WASAPI playback ring buffer.
    pub fn write_pcm(
        &mut self,
        sample_rate: u32,
        channels: u16,
        pcm_s16le: &[u8],
    ) -> Result<(), VmicError> {
        validate_pcm_format(sample_rate, channels)?;
        if pcm_s16le.is_empty() {
            return Ok(());
        }

        let frame_stride = 2 * usize::from(channels);
        if !pcm_s16le.len().is_multiple_of(frame_stride) {
            return Err(VcamWriteErrorHelper::unaligned(
                pcm_s16le.len(),
                frame_stride,
            ));
        }

        if !self.is_open() || self.sample_rate != sample_rate || self.channels != channels {
            self.open(sample_rate, channels)?;
        }

        convert_and_resample_s16le(
            pcm_s16le,
            sample_rate,
            channels,
            self.device_sample_rate,
            self.device_channels,
            &mut self.resample_scratch,
        );

        if let Some(ref ring) = self.ring {
            let mut guard = ring.lock().unwrap_or_else(|p| p.into_inner());
            guard.push_interleaved_f32(&self.resample_scratch);
            Ok(())
        } else {
            Err(VmicError::WriteError {
                bytes: pcm_s16le.len(),
                details: "WASAPI ring buffer missing".to_owned(),
            })
        }
    }

    /// Closes the active WASAPI playback stream.
    pub fn close(&mut self) {
        self.stream.take();
        self.ring.take();
        self.sample_rate = 0;
        self.channels = 0;
        self.device_sample_rate = 0;
        self.device_channels = 0;
    }
}

struct VcamWriteErrorHelper;
impl VcamWriteErrorHelper {
    fn unaligned(bytes: usize, stride: usize) -> VmicError {
        VmicError::WriteError {
            bytes,
            details: format!(
                "PCM S16LE buffer length {bytes} is not aligned to {stride}-byte sample frames"
            ),
        }
    }
}

impl Drop for VirtualMicSink {
    fn drop(&mut self) {
        self.close();
    }
}

impl AudioOutputSink for VirtualMicSink {
    fn write_samples(
        &mut self,
        sample_rate: u32,
        channels: u16,
        pcm_s16le: &[u8],
    ) -> Result<(), CoreError> {
        self.write_pcm(sample_rate, channels, pcm_s16le)
            .map_err(CoreError::Vmic)
    }
}

fn fill_output_f32(ring: &Arc<Mutex<PcmRingBuffer>>, out: &mut [f32]) {
    let mut guard = ring.lock().unwrap_or_else(|p| p.into_inner());
    for sample in out.iter_mut() {
        *sample = guard.pop_sample();
    }
}

fn fill_output_i16(ring: &Arc<Mutex<PcmRingBuffer>>, out: &mut [i16]) {
    let mut guard = ring.lock().unwrap_or_else(|p| p.into_inner());
    for sample in out.iter_mut() {
        let f = guard.pop_sample().clamp(-1.0, 1.0);
        *sample = (f * 32_767.0).round() as i16;
    }
}

fn fill_output_u16(ring: &Arc<Mutex<PcmRingBuffer>>, out: &mut [u16]) {
    let mut guard = ring.lock().unwrap_or_else(|p| p.into_inner());
    for sample in out.iter_mut() {
        let f = guard.pop_sample().clamp(-1.0, 1.0);
        *sample = ((f * 32_767.0) + 32_768.0).round().clamp(0.0, 65_535.0) as u16;
    }
}

fn convert_and_resample_s16le(
    pcm_s16le: &[u8],
    src_rate: u32,
    src_channels: u16,
    dst_rate: u32,
    dst_channels: u16,
    out: &mut Vec<f32>,
) {
    out.clear();
    let src_ch = usize::from(src_channels.max(1));
    let dst_ch = usize::from(dst_channels.max(1));
    let src_frames = pcm_s16le.len() / (2 * src_ch);
    if src_frames == 0 {
        return;
    }

    let read_src = |frame_idx: usize, ch: usize| -> f32 {
        let clamped_frame = frame_idx.min(src_frames - 1);
        let mapped_ch = if src_ch == 1 {
            0
        } else if ch >= src_ch {
            ch % src_ch
        } else {
            ch
        };
        let off = (clamped_frame * src_ch + mapped_ch) * 2;
        let raw = i16::from_le_bytes([pcm_s16le[off], pcm_s16le[off + 1]]);
        f32::from(raw) / 32_768.0
    };

    if src_rate == dst_rate {
        out.reserve(src_frames * dst_ch);
        for f in 0..src_frames {
            for c in 0..dst_ch {
                let sample = if src_ch == 2 && dst_ch == 1 {
                    0.5 * (read_src(f, 0) + read_src(f, 1))
                } else {
                    read_src(f, c)
                };
                out.push(sample);
            }
        }
        return;
    }

    let dst_frames =
        ((src_frames as u64 * u64::from(dst_rate)) / u64::from(src_rate.max(1))) as usize;
    let dst_frames = dst_frames.max(1);
    out.reserve(dst_frames * dst_ch);
    let step = (src_rate as f64) / (dst_rate as f64);

    for df in 0..dst_frames {
        let pos = (df as f64) * step;
        let idx0 = pos.floor() as usize;
        let idx1 = (idx0 + 1).min(src_frames - 1);
        let frac = (pos - (idx0 as f64)) as f32;
        for c in 0..dst_ch {
            let (s0, s1) = if src_ch == 2 && dst_ch == 1 {
                (
                    0.5 * (read_src(idx0, 0) + read_src(idx0, 1)),
                    0.5 * (read_src(idx1, 0) + read_src(idx1, 1)),
                )
            } else {
                (read_src(idx0, c), read_src(idx1, c))
            };
            out.push(s0 + (s1 - s0) * frac);
        }
    }
}

/// Pure-Rust Opus decoder powered by `opus1` producing interleaved `S16LE` bytes
/// in a reusable scratch buffer (zero per-frame heap allocations in steady state).
pub struct OpusAudioDecoder {
    decoder: RawOpusDecoder,
    i16_scratch: Vec<i16>,
    pcm_scratch: Vec<u8>,
    channels: u16,
    max_frame_samples: usize,
}

impl OpusAudioDecoder {
    /// Initializes an `opus1` Opus decoder for `sample_rate` and `channels` (`1` or `2`).
    pub fn new(sample_rate: u32, channels: u16) -> Result<Self, VmicError> {
        validate_pcm_format(sample_rate, channels)?;
        let sr = match sample_rate {
            8_000 => OpusSampleRate::Hz8000,
            12_000 => OpusSampleRate::Hz12000,
            16_000 => OpusSampleRate::Hz16000,
            24_000 => OpusSampleRate::Hz24000,
            48_000 => OpusSampleRate::Hz48000,
            other => {
                return Err(VmicError::DecoderError(format!(
                    "Opus requires 8000/12000/16000/24000/48000 Hz, got {other} Hz"
                )));
            }
        };
        let ch = match channels {
            1 => OpusChannels::Mono,
            2 => OpusChannels::Stereo,
            other => {
                return Err(VmicError::DecoderError(format!(
                    "Opus supports 1 or 2 channels, got {other}"
                )));
            }
        };

        let decoder = RawOpusDecoder::new(sr, ch)
            .map_err(|e| VmicError::DecoderError(format!("opus1 init failed: {e:?}")))?;
        let max_frame_samples = ((sample_rate as usize) * 120) / 1000;
        let ch_count = usize::from(channels);
        debug!(
            sample_rate,
            channels, "Initialized pure-Rust opus1 audio decoder"
        );

        Ok(Self {
            decoder,
            i16_scratch: vec![0i16; max_frame_samples * ch_count],
            pcm_scratch: Vec::with_capacity(DEFAULT_FRAME_SAMPLES * 2 * ch_count),
            channels,
            max_frame_samples,
        })
    }

    /// Decodes one Opus packet into interleaved `S16LE` bytes inside the internal scratch buffer.
    pub fn decode(&mut self, opus_packet: &[u8]) -> Result<&[u8], VmicError> {
        self.pcm_scratch.clear();
        let samples_per_ch = self
            .decoder
            .decode_i16(opus_packet, self.max_frame_samples, &mut self.i16_scratch)
            .map_err(|e| VmicError::DecoderError(format!("opus1 decode failed: {e:?}")))?;
        let total_samples = samples_per_ch * usize::from(self.channels);
        self.pcm_scratch.reserve(total_samples * 2);
        for &sample in &self.i16_scratch[..total_samples] {
            self.pcm_scratch.extend_from_slice(&sample.to_le_bytes());
        }
        Ok(&self.pcm_scratch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_cable_name_matcher_recognizes_common_windows_cables() {
        assert!(is_virtual_cable_name(
            "CABLE Input (VB-Audio Virtual Cable)"
        ));
        assert!(is_virtual_cable_name(
            "VoiceMeeter Input (VB-Audio VoiceMeeter VAIO)"
        ));
        assert!(is_virtual_cable_name("Line 1 (Virtual Audio Cable)"));
        assert!(!is_virtual_cable_name("Speakers (Realtek(R) Audio)"));
    }

    #[test]
    fn opus1_decoder_decodes_valid_silence_frame() {
        use opus1::{Application, OpusEncoder};
        let mut enc = OpusEncoder::new(
            OpusSampleRate::Hz48000,
            OpusChannels::Stereo,
            Application::Audio,
        )
        .expect("encoder init");
        let silence = vec![0i16; 960 * 2];
        let mut pkt = [0u8; 256];
        let len = enc.encode_i16(&silence, 960, &mut pkt).expect("encode");

        let mut dec = OpusAudioDecoder::new(48_000, 2).expect("decoder init");
        let pcm = dec.decode(&pkt[..len]).expect("decode");
        assert_eq!(pcm.len(), 960 * 2 * 2);
    }

    #[test]
    fn resample_s16le_mono_to_stereo_44100_scales_length() {
        let src = vec![0u8; 960 * 2];
        let mut out = Vec::new();
        convert_and_resample_s16le(&src, 48_000, 1, 44_100, 2, &mut out);
        assert_eq!(out.len(), 882 * 2);
    }
}
