//! Shared-memory protocol and pure-Rust YUV420p -> NV12 / I420 / YUY2 conversion helpers
//! shared between `camcraft-core` (producer) and `camcraft_vcam_dshow.dll` (consumer).

use std::sync::atomic::{AtomicU32, AtomicU64};

/// COM CLSID string of the CamCraft DirectShow virtual camera filter.
pub const CAMCRAFT_VCAM_CLSID_STR: &str = "{7C4A2F91-8E3B-4D15-9A62-3F81E5C04B2D}";

/// Win32 GUID byte layout matching [`CAMCRAFT_VCAM_CLSID_STR`].
pub const CAMCRAFT_VCAM_CLSID_BYTES: [u8; 16] = [
    0x91, 0x2F, 0x4A, 0x7C, // Data1 LE
    0x3B, 0x8E, // Data2 LE
    0x15, 0x4D, // Data3 LE
    0x9A, 0x62, 0x3F, 0x81, 0xE5, 0xC0, 0x4B, 0x2D, // Data4 BE
];

/// Friendly device name displayed in Windows apps (Zoom, OBS, Discord, Teams, browsers).
pub const CAMCRAFT_VCAM_FRIENDLY_NAME: &str = "CamCraft Virtual Camera";

/// Named File Mapping identifier used by CamCraft desktop and DirectShow filter.
pub const CAMCRAFT_SHM_NAME: &str = "Local\\CamCraftVirtualCameraVideo";

/// COM CLSID string of OBS Virtual Camera (used for fallback detection).
pub const OBS_VCAM_CLSID_STR: &str = "{A3FCE0F5-3493-419F-958A-ABA1250EC20B}";

/// Named File Mapping identifier used by OBS Virtual Camera DirectShow filter.
pub const OBS_SHM_NAME: &str = "OBSVirtualCamVideo";

/// Magic bytes (`"CCVC"`) identifying a valid [`CamCraftShmHeader`].
pub const SHM_MAGIC: u32 = 0x4343_5643;

/// Version of the CamCraft shared-memory layout.
pub const SHM_VERSION: u32 = 1;

/// Producer inactive / disconnected.
pub const STATE_INACTIVE: u32 = 0;

/// Producer connected and emitting standby/reconnecting frames.
pub const STATE_STANDBY: u32 = 1;

/// Producer streaming live decoded camera frames.
pub const STATE_LIVE: u32 = 2;

/// Maximum supported virtual camera width (4K UHD).
pub const MAX_WIDTH: u32 = 3840;

/// Maximum supported virtual camera height (4K UHD).
pub const MAX_HEIGHT: u32 = 2160;

/// Maximum payload size per ring slot in bytes (`3840 * 2160 * 3 / 2` for YUV420p).
pub const MAX_SLOT_BYTES: usize = (MAX_WIDTH as usize) * (MAX_HEIGHT as usize) * 3 / 2;

/// Per-slot frame metadata in [`CamCraftShmHeader`].
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct SlotMeta {
    pub width: u32,
    pub height: u32,
    pub payload_len: u32,
    pub fps: u32,
    pub timestamp_us: u64,
}

/// Double-buffered shared-memory header placed at offset `0` of [`CAMCRAFT_SHM_NAME`].
#[repr(C, align(64))]
pub struct CamCraftShmHeader {
    pub magic: u32,
    pub version: u32,
    pub state: AtomicU32,
    pub active_slot: AtomicU32,
    pub frame_seq: AtomicU64,
    pub slots: [SlotMeta; 2],
}

/// Byte offset where double-buffered frame slot 0 starts.
pub const SLOT_0_OFFSET: usize = std::mem::size_of::<CamCraftShmHeader>();

/// Byte offset where double-buffered frame slot 1 starts.
pub const SLOT_1_OFFSET: usize = SLOT_0_OFFSET + MAX_SLOT_BYTES;

/// Total byte size of the CamCraft shared memory mapping.
pub const TOTAL_SHM_BYTES: usize = SLOT_0_OFFSET + (MAX_SLOT_BYTES * 2);

/// Returns the byte offset of slot `idx & 1`.
#[must_use]
pub const fn slot_offset(idx: u32) -> usize {
    if (idx & 1) == 0 {
        SLOT_0_OFFSET
    } else {
        SLOT_1_OFFSET
    }
}

/// Computes an even-aligned `(offset_x, offset_y, render_w, render_h)` destination rectangle
/// that fits `(src_w, src_h)` inside `(dst_w, dst_h)` while preserving aspect ratio.
#[must_use]
pub fn compute_aspect_fit_rect(
    src_w: usize,
    src_h: usize,
    dst_w: usize,
    dst_h: usize,
) -> (usize, usize, usize, usize) {
    if src_w == 0 || src_h == 0 || dst_w < 2 || dst_h < 2 {
        return (0, 0, dst_w, dst_h);
    }

    let lhs = (src_w as u64) * (dst_h as u64);
    let rhs = (dst_w as u64) * (src_h as u64);
    if lhs == rhs {
        return (0, 0, dst_w, dst_h);
    }

    if lhs < rhs {
        // Source is narrower than destination: center horizontally (pillarbox).
        let raw_w = ((lhs + (src_h as u64) / 2) / (src_h as u64)) as usize;
        let rw = ((raw_w + 1) & !1).clamp(2, dst_w);
        let ox = ((dst_w - rw) / 2) & !1;
        (ox, 0, rw, dst_h)
    } else {
        // Source is wider than destination: center vertically (letterbox).
        let raw_h = ((rhs + (src_w as u64) / 2) / (src_w as u64)) as usize;
        let rh = ((raw_h + 1) & !1).clamp(2, dst_h);
        let oy = ((dst_h - rh) / 2) & !1;
        (0, oy, dst_w, rh)
    }
}

/// Converts planar `I420` (`YUV420p`) into semi-planar `NV12` (`Y` plane + interleaved `UV` plane),
/// scaling with aspect-ratio-preserving letterbox/pillarbox when `(src_w, src_h) != (dst_w, dst_h)`.
pub fn i420_to_nv12(
    src_i420: &[u8],
    src_w: u32,
    src_h: u32,
    dst_nv12: &mut [u8],
    dst_w: u32,
    dst_h: u32,
) -> bool {
    if !validate_i420_dims(src_i420, src_w, src_h) || !validate_even_dims(dst_w, dst_h) {
        return false;
    }

    let dw = dst_w as usize;
    let dh = dst_h as usize;
    let y_dst_len = dw * dh;
    let uv_dst_len = y_dst_len / 2;
    if dst_nv12.len() < y_dst_len + uv_dst_len {
        return false;
    }

    let sw = src_w as usize;
    let sh = src_h as usize;
    let src_y_len = sw * sh;
    let src_uv_w = sw / 2;
    let src_uv_h = sh / 2;
    let src_uv_len = src_uv_w * src_uv_h;
    let src_y = &src_i420[..src_y_len];
    let src_u = &src_i420[src_y_len..src_y_len + src_uv_len];
    let src_v = &src_i420[src_y_len + src_uv_len..src_y_len + 2 * src_uv_len];

    let (dst_y, dst_uv_full) = dst_nv12.split_at_mut(y_dst_len);
    let dst_uv = &mut dst_uv_full[..uv_dst_len];

    if sw == dw && sh == dh {
        dst_y.copy_from_slice(src_y);
        for (idx, (&u, &v)) in src_u.iter().zip(src_v.iter()).enumerate() {
            let off = idx * 2;
            dst_uv[off] = u;
            dst_uv[off + 1] = v;
        }
        return true;
    }

    let (ox, oy, rw, rh) = compute_aspect_fit_rect(sw, sh, dw, dh);
    if rw != dw || rh != dh {
        dst_y.fill(16);
        dst_uv.fill(128);
    }

    for ry in 0..rh {
        let sy = ry * sh / rh;
        let srow = &src_y[sy * sw..(sy + 1) * sw];
        let row_start = (oy + ry) * dw + ox;
        let drow = &mut dst_y[row_start..row_start + rw];
        if sw == rw {
            drow.copy_from_slice(srow);
        } else {
            for (rx, px) in drow.iter_mut().enumerate() {
                *px = srow[rx * sw / rw];
            }
        }
    }

    let uv_oy = oy / 2;
    let uv_rw = rw / 2;
    let uv_rh = rh / 2;
    for ry in 0..uv_rh {
        let sy = ry * src_uv_h / uv_rh;
        let u_row = &src_u[sy * src_uv_w..(sy + 1) * src_uv_w];
        let v_row = &src_v[sy * src_uv_w..(sy + 1) * src_uv_w];
        let row_start = (uv_oy + ry) * dw + ox;
        let d_row = &mut dst_uv[row_start..row_start + rw];
        for rx in 0..uv_rw {
            let sx = rx * src_uv_w / uv_rw;
            d_row[rx * 2] = u_row[sx];
            d_row[rx * 2 + 1] = v_row[sx];
        }
    }

    true
}

/// Copies or aspect-fit scales planar `I420` (`YUV420p`) into `dst_i420`.
pub fn i420_to_i420_scaled(
    src_i420: &[u8],
    src_w: u32,
    src_h: u32,
    dst_i420: &mut [u8],
    dst_w: u32,
    dst_h: u32,
) -> bool {
    if !validate_i420_dims(src_i420, src_w, src_h) || !validate_even_dims(dst_w, dst_h) {
        return false;
    }

    let dw = dst_w as usize;
    let dh = dst_h as usize;
    let y_dst_len = dw * dh;
    let uv_dst_len = (dw / 2) * (dh / 2);
    let total_dst = y_dst_len + 2 * uv_dst_len;
    if dst_i420.len() < total_dst {
        return false;
    }

    if src_w == dst_w && src_h == dst_h {
        dst_i420[..total_dst].copy_from_slice(&src_i420[..total_dst]);
        return true;
    }

    let sw = src_w as usize;
    let sh = src_h as usize;
    let src_y_len = sw * sh;
    let src_uv_w = sw / 2;
    let src_uv_h = sh / 2;
    let src_uv_len = src_uv_w * src_uv_h;
    let src_y = &src_i420[..src_y_len];
    let src_u = &src_i420[src_y_len..src_y_len + src_uv_len];
    let src_v = &src_i420[src_y_len + src_uv_len..src_y_len + 2 * src_uv_len];

    let (dst_y, dst_uv) = dst_i420[..total_dst].split_at_mut(y_dst_len);
    let (dst_u, dst_v) = dst_uv.split_at_mut(uv_dst_len);

    let (ox, oy, rw, rh) = compute_aspect_fit_rect(sw, sh, dw, dh);
    if rw != dw || rh != dh {
        dst_y.fill(16);
        dst_u.fill(128);
        dst_v.fill(128);
    }

    for ry in 0..rh {
        let sy = ry * sh / rh;
        let srow = &src_y[sy * sw..(sy + 1) * sw];
        let row_start = (oy + ry) * dw + ox;
        let drow = &mut dst_y[row_start..row_start + rw];
        if sw == rw {
            drow.copy_from_slice(srow);
        } else {
            for (rx, px) in drow.iter_mut().enumerate() {
                *px = srow[rx * sw / rw];
            }
        }
    }

    let dst_uv_w = dw / 2;
    let uv_ox = ox / 2;
    let uv_oy = oy / 2;
    let uv_rw = rw / 2;
    let uv_rh = rh / 2;
    for ry in 0..uv_rh {
        let sy = ry * src_uv_h / uv_rh;
        let u_row = &src_u[sy * src_uv_w..(sy + 1) * src_uv_w];
        let v_row = &src_v[sy * src_uv_w..(sy + 1) * src_uv_w];
        let row_start = (uv_oy + ry) * dst_uv_w + uv_ox;
        let du_row = &mut dst_u[row_start..row_start + uv_rw];
        let dv_row = &mut dst_v[row_start..row_start + uv_rw];
        if src_uv_w == uv_rw {
            du_row.copy_from_slice(u_row);
            dv_row.copy_from_slice(v_row);
        } else {
            for rx in 0..uv_rw {
                let sx = rx * src_uv_w / uv_rw;
                du_row[rx] = u_row[sx];
                dv_row[rx] = v_row[sx];
            }
        }
    }

    true
}

/// Converts planar `I420` (`YUV420p`) into packed `YUY2` (`Y0 U0 Y1 V0` macro-pixels),
/// preserving aspect ratio with studio-black pillarbox/letterbox bars when needed.
pub fn i420_to_yuy2(
    src_i420: &[u8],
    src_w: u32,
    src_h: u32,
    dst_yuy2: &mut [u8],
    dst_w: u32,
    dst_h: u32,
) -> bool {
    if !validate_i420_dims(src_i420, src_w, src_h) || !validate_even_dims(dst_w, dst_h) {
        return false;
    }

    let dw = dst_w as usize;
    let dh = dst_h as usize;
    let needed = dw * dh * 2;
    if dst_yuy2.len() < needed {
        return false;
    }

    let sw = src_w as usize;
    let sh = src_h as usize;
    let src_y_len = sw * sh;
    let src_uv_w = sw / 2;
    let src_uv_len = src_uv_w * (sh / 2);
    let src_y = &src_i420[..src_y_len];
    let src_u = &src_i420[src_y_len..src_y_len + src_uv_len];
    let src_v = &src_i420[src_y_len + src_uv_len..src_y_len + 2 * src_uv_len];

    let (ox, oy, rw, rh) = compute_aspect_fit_rect(sw, sh, dw, dh);
    if rw != dw || rh != dh {
        for chunk in dst_yuy2[..needed].as_chunks_mut::<4>().0 {
            *chunk = [16, 128, 16, 128];
        }
    }

    for ry in 0..rh {
        let sy = ry * sh / rh;
        let suv_y = sy / 2;
        let y_row = &src_y[sy * sw..(sy + 1) * sw];
        let u_row = &src_u[suv_y * src_uv_w..(suv_y + 1) * src_uv_w];
        let v_row = &src_v[suv_y * src_uv_w..(suv_y + 1) * src_uv_w];
        let row_start = (oy + ry) * dw * 2 + ox * 2;
        let out_row = &mut dst_yuy2[row_start..row_start + rw * 2];

        for pair in 0..(rw / 2) {
            let rx0 = pair * 2;
            let sx0 = rx0 * sw / rw;
            let sx1 = (rx0 + 1) * sw / rw;
            let suv_x = sx0 / 2;
            let out_off = pair * 4;
            out_row[out_off] = y_row[sx0];
            out_row[out_off + 1] = u_row[suv_x];
            out_row[out_off + 2] = y_row[sx1];
            out_row[out_off + 3] = v_row[suv_x];
        }
    }

    true
}

/// Fills `buf` with a dark neutral `I420` standby frame (`Y = 24`, `U/V = 128`) with a centered
/// subtle ArtCraft accent dot so consumer apps always receive valid video before CamCraft connects.
pub fn generate_dshow_standby_i420(width: u32, height: u32, buf: &mut Vec<u8>) {
    if !validate_even_dims(width, height) {
        buf.clear();
        return;
    }

    let w = width as usize;
    let h = height as usize;
    let half_w = w / 2;
    let half_h = h / 2;
    let y_len = w * h;
    let uv_len = half_w * half_h;
    buf.resize(y_len + 2 * uv_len, 0);

    buf[..y_len].fill(28);
    buf[y_len..y_len + uv_len].fill(128);
    buf[y_len + uv_len..].fill(128);

    // Draw a subtle centered status dot
    let cx = w / 2;
    let cy = h / 2;
    let r = (h / 36).clamp(4, 16) as isize;
    for dy in -r..=r {
        for dx in -r..=r {
            if dx * dx + dy * dy <= r * r {
                let px = (cx as isize + dx) as usize;
                let py = (cy as isize + dy) as usize;
                if px < w && py < h {
                    buf[py * w + px] = 200;
                }
            }
        }
    }
}

fn validate_even_dims(w: u32, h: u32) -> bool {
    w > 0 && h > 0 && w.is_multiple_of(2) && h.is_multiple_of(2)
}

fn validate_i420_dims(src: &[u8], w: u32, h: u32) -> bool {
    if !validate_even_dims(w, h) {
        return false;
    }
    let expected = (w as usize).saturating_mul(h as usize) * 3 / 2;
    src.len() >= expected
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clsid_guid_bytes_match_canonical_string() {
        assert_eq!(CAMCRAFT_VCAM_CLSID_BYTES.len(), 16);
        assert_eq!(
            u32::from_le_bytes(CAMCRAFT_VCAM_CLSID_BYTES[0..4].try_into().unwrap()),
            0x7C4A_2F91
        );
        assert_eq!(
            u16::from_le_bytes(CAMCRAFT_VCAM_CLSID_BYTES[4..6].try_into().unwrap()),
            0x8E3B
        );
        assert_eq!(
            u16::from_le_bytes(CAMCRAFT_VCAM_CLSID_BYTES[6..8].try_into().unwrap()),
            0x4D15
        );
        assert_eq!(
            &CAMCRAFT_VCAM_CLSID_BYTES[8..16],
            &[0x9A, 0x62, 0x3F, 0x81, 0xE5, 0xC0, 0x4B, 0x2D]
        );
    }

    #[test]
    fn i420_to_nv12_same_size_and_scaled() {
        // 4x2 I420: Y=8 bytes (1..=8), U=2 bytes (10, 11), V=2 bytes (20, 21)
        let src = [1, 2, 3, 4, 5, 6, 7, 8, 10, 11, 20, 21];
        let mut nv12 = vec![0u8; 12];
        assert!(i420_to_nv12(&src, 4, 2, &mut nv12, 4, 2));
        assert_eq!(&nv12[..8], &[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(&nv12[8..12], &[10, 20, 11, 21]);

        let mut scaled = vec![0u8; 2 * 2 * 3 / 2];
        assert!(i420_to_nv12(&src, 4, 2, &mut scaled, 2, 2));
        assert_eq!(scaled.len(), 6);
    }

    #[test]
    fn i420_to_yuy2_packs_macro_pixels() {
        let src = [16, 32, 48, 64, 100, 200];
        let mut yuy2 = vec![0u8; 2 * 2 * 2];
        assert!(i420_to_yuy2(&src, 2, 2, &mut yuy2, 2, 2));
        assert_eq!(yuy2, [16, 100, 32, 200, 48, 100, 64, 200]);
    }

    #[test]
    fn compute_aspect_fit_rect_preserves_ratio_and_even_alignment() {
        assert_eq!(
            compute_aspect_fit_rect(1920, 1080, 1920, 1080),
            (0, 0, 1920, 1080)
        );
        assert_eq!(
            compute_aspect_fit_rect(1440, 1080, 1920, 1080),
            (240, 0, 1440, 1080)
        );
        assert_eq!(
            compute_aspect_fit_rect(1080, 1920, 1920, 1080),
            (656, 0, 608, 1080)
        );
        assert_eq!(
            compute_aspect_fit_rect(1920, 1080, 1440, 1080),
            (0, 134, 1440, 810)
        );
    }

    #[test]
    fn aspect_fit_pillarboxes_nv12_i420_and_yuy2_without_stretching() {
        // 4x4 bright I420 frame (1:1 aspect ratio) into 8x4 (2:1) -> pillarbox at x=[2..6)
        let mut src = Vec::with_capacity(24);
        src.extend_from_slice(&[200u8; 16]); // Y
        src.extend_from_slice(&[90u8; 4]); // U
        src.extend_from_slice(&[210u8; 4]); // V

        let mut nv12 = vec![0u8; 8 * 4 * 3 / 2];
        assert!(i420_to_nv12(&src, 4, 4, &mut nv12, 8, 4));
        for y in 0..4 {
            assert_eq!(
                &nv12[y * 8..(y + 1) * 8],
                &[16, 16, 200, 200, 200, 200, 16, 16]
            );
        }
        let uv_base = 8 * 4;
        for ry in 0..2 {
            assert_eq!(
                &nv12[uv_base + ry * 8..uv_base + (ry + 1) * 8],
                &[128, 128, 90, 210, 90, 210, 128, 128]
            );
        }

        let mut i420 = vec![0u8; 8 * 4 * 3 / 2];
        assert!(i420_to_i420_scaled(&src, 4, 4, &mut i420, 8, 4));
        for y in 0..4 {
            assert_eq!(
                &i420[y * 8..(y + 1) * 8],
                &[16, 16, 200, 200, 200, 200, 16, 16]
            );
        }
        assert_eq!(&i420[32..40], &[128, 90, 90, 128, 128, 90, 90, 128]);
        assert_eq!(&i420[40..48], &[128, 210, 210, 128, 128, 210, 210, 128]);

        let mut yuy2 = vec![0u8; 8 * 4 * 2];
        assert!(i420_to_yuy2(&src, 4, 4, &mut yuy2, 8, 4));
        for y in 0..4 {
            assert_eq!(
                &yuy2[y * 16..(y + 1) * 16],
                &[
                    16, 128, 16, 128, // left border [0..2)
                    200, 90, 200, 210, // active [2..4)
                    200, 90, 200, 210, // active [4..6)
                    16, 128, 16, 128, // right border [6..8)
                ]
            );
        }
    }
}
