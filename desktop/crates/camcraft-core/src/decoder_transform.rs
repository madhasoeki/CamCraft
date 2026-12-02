//! Contiguous YUV420P / RGBA pixel packing and zero-alloc rotation/mirror transforms.

use camcraft_protocol::FrameFlags;
use ffmpeg_next::util::frame::video::Video as VideoFrame;

/// Geometric mirror and clockwise rotation transform applied to decoded YUV420P frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VideoTransform {
    /// Mirror pixels horizontally before applying rotation (matches GUI UV transform order).
    pub mirror_horizontal: bool,
    /// Clockwise rotation in degrees (`0`, `90`, `180`, or `270`).
    pub rotation_deg: u16,
}

impl VideoTransform {
    /// Returns `true` if neither horizontal mirroring nor non-zero rotation is requested.
    #[inline]
    #[must_use]
    pub const fn is_identity(self) -> bool {
        !self.mirror_horizontal && self.rotation_deg.is_multiple_of(360)
    }

    /// Extracts [`VideoTransform`] from CCFT [`FrameFlags`].
    #[inline]
    #[must_use]
    pub const fn from_flags(flags: FrameFlags) -> Self {
        Self {
            mirror_horizontal: flags.is_mirrored_h(),
            rotation_deg: flags.rotation_degrees(),
        }
    }
}

#[inline]
fn copy_plane_contiguous(src: &[u8], stride: usize, row_bytes: usize, rows: usize, dst: &mut [u8]) {
    if row_bytes == 0 || rows == 0 {
        return;
    }
    if stride == row_bytes {
        let total = row_bytes * rows;
        dst[..total].copy_from_slice(&src[..total]);
    } else {
        for (row, dst_row) in dst.chunks_exact_mut(row_bytes).take(rows).enumerate() {
            let start = row * stride;
            dst_row.copy_from_slice(&src[start..start + row_bytes]);
        }
    }
}

/// Copies plane data line-by-line into `dst` to ensure contiguous YUV420P memory layout
/// without alignment padding, reusing `dst`'s allocation across frames.
pub fn copy_contiguous_yuv420p(frame: &VideoFrame, width: u32, height: u32, dst: &mut Vec<u8>) {
    let w = width as usize;
    let h = height as usize;
    let half_w = w / 2;
    let half_h = h / 2;
    let y_len = w * h;
    let uv_len = half_w * half_h;
    let total_bytes = y_len + 2 * uv_len;

    dst.resize(total_bytes, 0);
    if total_bytes == 0 {
        return;
    }

    let (dst_y, dst_uv) = dst.split_at_mut(y_len);
    let (dst_u, dst_v) = dst_uv.split_at_mut(uv_len);

    copy_plane_contiguous(frame.data(0), frame.stride(0), w, h, dst_y);
    copy_plane_contiguous(frame.data(1), frame.stride(1), half_w, half_h, dst_u);
    copy_plane_contiguous(frame.data(2), frame.stride(2), half_w, half_h, dst_v);
}

#[inline]
fn transform_plane_bytes(
    src: &[u8],
    stride: usize,
    w: usize,
    h: usize,
    mirror_horizontal: bool,
    rotation_deg: u16,
    dst: &mut [u8],
) {
    if w == 0 || h == 0 {
        return;
    }

    match rotation_deg % 360 {
        90 => {
            for dy in 0..w {
                let sx = if mirror_horizontal { w - 1 - dy } else { dy };
                let dst_row = &mut dst[dy * h..(dy + 1) * h];
                for (dx, px) in dst_row.iter_mut().enumerate() {
                    let sy = h - 1 - dx;
                    *px = src[sy * stride + sx];
                }
            }
        }
        180 => {
            for row in 0..h {
                let src_row = &src[row * stride..row * stride + w];
                let dst_y = h - 1 - row;
                let dst_row = &mut dst[dst_y * w..(dst_y + 1) * w];
                dst_row.copy_from_slice(src_row);
                if !mirror_horizontal {
                    dst_row.reverse();
                }
            }
        }
        270 => {
            for dy in 0..w {
                let sx = if mirror_horizontal { dy } else { w - 1 - dy };
                let dst_row = &mut dst[dy * h..(dy + 1) * h];
                for (dx, px) in dst_row.iter_mut().enumerate() {
                    *px = src[dx * stride + sx];
                }
            }
        }
        _ => {
            // 0 deg (with mirror_horizontal == true; identity fast-paths before here)
            for row in 0..h {
                let src_row = &src[row * stride..row * stride + w];
                let dst_row = &mut dst[row * w..(row + 1) * w];
                dst_row.copy_from_slice(src_row);
                if mirror_horizontal {
                    dst_row.reverse();
                }
            }
        }
    }
}

/// Copies and transforms a planar YUV420P [`VideoFrame`] into contiguous `YU12` layout in `dst`,
/// applying `mirror_horizontal` before clockwise rotation (`0°`/`90°`/`180°`/`270°`) to match
/// the desktop GPU preview 1:1. Returns the transformed `(out_width, out_height)`.
pub fn copy_transformed_yuv420p(
    frame: &VideoFrame,
    width: u32,
    height: u32,
    transform: VideoTransform,
    dst: &mut Vec<u8>,
) -> (u32, u32) {
    if transform.is_identity() {
        copy_contiguous_yuv420p(frame, width, height, dst);
        return (width, height);
    }

    let rot = transform.rotation_deg % 360;
    let swapped = rot == 90 || rot == 270;
    let (out_w_u32, out_h_u32) = if swapped {
        (height, width)
    } else {
        (width, height)
    };

    let w = width as usize;
    let h = height as usize;
    let half_w = w / 2;
    let half_h = h / 2;

    let out_w = out_w_u32 as usize;
    let out_h = out_h_u32 as usize;
    let half_out_w = out_w / 2;
    let half_out_h = out_h / 2;

    let y_len = out_w * out_h;
    let uv_len = half_out_w * half_out_h;
    let total_bytes = y_len + 2 * uv_len;

    dst.resize(total_bytes, 0);
    if total_bytes == 0 {
        return (out_w_u32, out_h_u32);
    }

    let (dst_y, dst_uv) = dst.split_at_mut(y_len);
    let (dst_u, dst_v) = dst_uv.split_at_mut(uv_len);

    transform_plane_bytes(
        frame.data(0),
        frame.stride(0),
        w,
        h,
        transform.mirror_horizontal,
        rot,
        dst_y,
    );
    transform_plane_bytes(
        frame.data(1),
        frame.stride(1),
        half_w,
        half_h,
        transform.mirror_horizontal,
        rot,
        dst_u,
    );
    transform_plane_bytes(
        frame.data(2),
        frame.stride(2),
        half_w,
        half_h,
        transform.mirror_horizontal,
        rot,
        dst_v,
    );

    (out_w_u32, out_h_u32)
}

/// Copies plane data line-by-line to ensure contiguous YUV420P memory layout without alignment padding.
pub fn extract_contiguous_yuv420p(frame: &VideoFrame, width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::new();
    copy_contiguous_yuv420p(frame, width, height, &mut out);
    out
}

/// Copies RGBA data line-by-line into `dst` to ensure contiguous memory layout,
/// reusing `dst`'s allocation across frames.
pub fn copy_contiguous_rgba(frame: &VideoFrame, width: u32, height: u32, dst: &mut Vec<u8>) {
    let w = width as usize;
    let h = height as usize;
    let bytes_per_line = w * 4;
    let total_bytes = bytes_per_line * h;

    dst.resize(total_bytes, 0);
    if total_bytes == 0 {
        return;
    }

    copy_plane_contiguous(frame.data(0), frame.stride(0), bytes_per_line, h, dst);
}

/// Copies RGBA data line-by-line to ensure contiguous memory layout.
pub fn extract_contiguous_rgba(frame: &VideoFrame, width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::new();
    copy_contiguous_rgba(frame, width, height, &mut out);
    out
}
