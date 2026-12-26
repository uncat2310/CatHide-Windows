//! Window capture on Intel Arc B370. Keep Windows Graphics Capture for occluded
//! windows, but never pass changing window geometry through the driver's video
//! processor or hardware encoder. The system-memory output is always the same size.
use super::*;

pub(super) fn required(window: bool, vendor: u32, device: u32) -> bool {
    window && (vendor, device) == (0x8086, 0xb081)
}

pub(super) unsafe fn reserve(size: SizeInt32, monitor: Option<HMONITOR>) -> SizeInt32 {
    let Some(monitor) = monitor else { return size };
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    if !GetMonitorInfoW(monitor, &mut info).as_bool() { return size; }
    let r = info.rcMonitor;
    // A bounded reserve avoids both reallocations during a drag and a full
    // desktop worth of staging memory for a tiny window on an 8K display.
    let w = size.Width.max(r.right - r.left);
    let h = size.Height.max(r.bottom - r.top);
    if i64::from(w) * i64::from(h) <= 4096 * 2160 { SizeInt32 { Width: w, Height: h } } else { size }
}

pub(super) struct Readback {
    staging: ID3D11Texture2D,
    spare: Vec<Arc<Vec<u8>>>,
}

impl Readback {
    pub(super) unsafe fn new(device: &ID3D11Device, size: SizeInt32) -> Result<Self, String> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: size.Width as u32, Height: size.Height as u32,
            MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_STAGING, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..Default::default()
        };
        let mut staging = None;
        device.CreateTexture2D(&desc, None, Some(&mut staging)).map_err(fail("录屏缓冲"))?;
        Ok(Self { staging: staging.ok_or("无法创建录屏缓冲。")?, spare: Vec::new() })
    }

    pub(super) unsafe fn copy(&self, ctx: &ID3D11DeviceContext, tex: &ID3D11Texture2D, crop: RECT) {
        let region = D3D11_BOX {
            left: crop.left as u32, top: crop.top as u32, front: 0,
            right: crop.right as u32, bottom: crop.bottom as u32, back: 1,
        };
        ctx.CopySubresourceRegion(&self.staging, 0, 0, 0, 0, tex, 0, Some(&region));
    }

    pub(super) unsafe fn read(&mut self, ctx: &ID3D11DeviceContext, crop: RECT, out: (u32, u32)) -> Result<Arc<Vec<u8>>, String> {
        let w = (crop.right - crop.left) as usize;
        let h = (crop.bottom - crop.top) as usize;
        let len = (out.0 * out.1) as usize * 3 / 2;
        // Retain only a few reusable frames after a burst. A queued frame
        // remains immutable until both the clock and writer let go of it.
        let mut picture = self.spare.iter().position(|p| Arc::strong_count(p) == 1)
            .map(|i| self.spare.swap_remove(i)).unwrap_or_default();
        let bytes = Arc::make_mut(&mut picture);
        bytes.resize(len, 0);
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        ctx.Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut map)).map_err(fail("读取窗口画面"))?;
        let stride = map.RowPitch as usize;
        let valid = !map.pData.is_null() && stride >= w * 4;
        if valid {
            // Never sample padding, uncopied edges or pixels from a larger previous frame.
            convert(w, h, out, bytes, |y| {
                std::slice::from_raw_parts(map.pData.cast::<u8>().add(y * stride), w * 4)
            });
        }
        ctx.Unmap(&self.staging, 0);
        if !valid { return Err("无法读取窗口画面。".into()); }
        if self.spare.len() < 3 { self.spare.push(picture.clone()); }
        Ok(picture)
    }
}

// Pixel-centred bilinear coordinates, including fractional positions on odd edges.
fn axis(i: usize, src: usize, dst: usize) -> (usize, usize, i32) {
    let p = ((2 * i + 1) * src * 128 / dst).saturating_sub(128);
    let a = p >> 8;
    (a, (a + 1).min(src - 1), (p & 255) as i32)
}

fn convert<'a>(w: usize, h: usize, out: (u32, u32), bytes: &mut [u8], row: impl Fn(usize) -> &'a [u8]) {
    let dst = letterbox(w as u32, h as u32, out.0, out.1);
    let pitch = out.0 as usize;
    let (dw, dh) = ((dst.right - dst.left) as usize, (dst.bottom - dst.top) as usize);
    let (luma, uv) = bytes.split_at_mut(pitch * out.1 as usize);
    if (dw, dh) != (pitch, out.1 as usize) {
        luma.fill(16);
        uv.fill(128);
    }
    let xs: Vec<_> = (0..dw).map(|x| axis(x, w, dw)).collect();
    for y in (0..dh).step_by(2) {
        let rows = [y, y + 1].map(|v| {
            let (a, b, f) = axis(v, h, dh);
            (row(a), row(b), f)
        });
        let line = dst.top as usize + y;
        for x in (0..dw).step_by(2) {
            let col = dst.left as usize + x;
            let mut sums = [0; 3];
            for (dy, (top, bottom, fy)) in rows.into_iter().enumerate() {
                for dx in 0..2 {
                    let (a, b, fx) = xs[x + dx];
                    let [b, g, r] = [0, 1, 2].map(|c| {
                        let sample = |s: &[u8]| s[a * 4 + c] as i32 * (256 - fx) + s[b * 4 + c] as i32 * fx;
                        (sample(top) * (256 - fy) + sample(bottom) * fy + 32768) >> 16
                    });
                    // BT.709 limited range. Average chroma over each 2x2 block.
                    luma[(line + dy) * pitch + col + dx] = (16 + ((47*r + 157*g + 16*b + 128) >> 8)) as u8;
                    sums[0] += b;
                    sums[1] += g;
                    sums[2] += r;
                }
            }
            let [b, g, r] = sums;
            let i = line / 2 * pitch + col;
            uv[i] = (128 + ((112*b - 86*g - 26*r + 512) >> 10)) as u8;
            uv[i+1] = (128 + ((112*r - 102*g - 10*b + 512) >> 10)) as u8;
        }
    }
}

pub(super) unsafe fn memory_buffer(bytes: &[u8]) -> windows::core::Result<IMFMediaBuffer> {
    let len = bytes.len() as u32;
    let buffer = MFCreateMemoryBuffer(len)?;
    let mut data = std::ptr::null_mut();
    buffer.Lock(&mut data, None, None)?;
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), data, bytes.len());
    buffer.Unlock()?;
    buffer.SetCurrentLength(len)?;
    Ok(buffer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_apply_only_to_window_capture_on_the_affected_adapter() {
        assert!(required(true, 0x8086, 0xb081));
        assert!(!required(false, 0x8086, 0xb081));
        assert!(!required(true, 0x10de, 0xb081));
        assert!(!required(true, 0x8086, 0x1234));
        for p in 0..PRESETS.len() {
            let q = &PRESETS[effective_quality(p as u8, true) as usize];
            assert_eq!((q.short, q.fps), (PRESETS[p].short.min(1080), 30));
        }
    }

    #[test]
    fn odd_edges_and_letterboxes_never_sample_a_previous_window() {
        let mut out = vec![255; 64 * 36 * 3 / 2];
        for (w, h) in [(64, 36), (19, 63), (119, 17), (21, 21), (16, 91), (91, 16), (64, 36)] {
            let mut line = vec![255; w * 4 + 80];
            line[..w * 4].fill(0);
            convert(w, h, (64, 36), &mut out, |_| &line[..w*4]);
            assert!(out[..64*36].iter().all(|&v| v == 16));
            assert!(out[64*36..].iter().all(|&v| v == 128));
            out.fill(255);
        }
    }

    #[test]
    fn nv12_uses_limited_range_bt709_and_chroma_pairs() {
        let mut out = vec![0; 16 * 16 * 3 / 2];
        for (rgb, yuv) in [([255, 255, 255], [235, 128, 128]), ([255, 0, 0], [63, 102, 240]),
                           ([0, 255, 0], [172, 42, 26]), ([0, 0, 255], [32, 240, 118])] {
            let [r, g, b] = rgb;
            let row = [b, g, r, 255].repeat(16);
            convert(16, 16, (16, 16), &mut out, |_| &row);
            assert!(out[..256].iter().all(|&v| v == yuv[0]));
            assert!(out[256..].chunks_exact(2).all(|v| v == &yuv[1..]));
        }
    }
}
