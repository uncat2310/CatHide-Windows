//! Window capture on Intel Arc B370 must avoid the video processor. Keep a
//! software fallback if the shader or encoder cannot be opened before capture.
use super::*;

pub(super) fn avoid_video_processor(window: bool, vendor: u32, device: u32) -> bool {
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
    fn bypass_only_for_window_capture_on_the_affected_adapter() {
        assert!(avoid_video_processor(true, 0x8086, 0xb081));
        assert!(!avoid_video_processor(false, 0x8086, 0xb081));
        assert!(!avoid_video_processor(true, 0x10de, 0xb081));
        assert!(!avoid_video_processor(true, 0x8086, 0x1234));
    }

    // No screen, window or display swap chain. WARP runs the shipping shaders
    // against the software reference, including padding beyond a shrunken source.
    #[test]
    fn window_shader_matches_cpu_across_resizes() {
        use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;
        unsafe {
            let (mut device, mut ctx) = (None, None);
            D3D11CreateDevice(None, D3D_DRIVER_TYPE_WARP, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None, D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut ctx)).unwrap();
            compare_planes(&device.unwrap(), &ctx.unwrap());
        }
    }

    unsafe fn compare_planes(device: &ID3D11Device, ctx: &ID3D11DeviceContext) {
        const W: usize = 128;
        const H: usize = 72;
        let cap = SizeInt32 { Width: 160, Height: 128 };
        let mut renderer = window::Renderer::new(device, ctx, cap, (W as u32, H as u32), 120).unwrap();
        let mut staging = None;
        let desc = D3D11_TEXTURE2D_DESC {
            Width: W as u32, Height: H as u32, Format: DXGI_FORMAT_NV12, MipLevels: 1, ArraySize: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, ..Default::default()
        };
        device.CreateTexture2D(&desc, None, Some(&mut staging)).unwrap();
        let staging = staging.unwrap();
        let mut expected = vec![0; W * H * 3 / 2];
        let mut actual = expected.clone();
        let mut retained = None;
        for (n, (w, h)) in [(160, 128), (128, 72), (49, 95), (153, 27), (17, 17), (211, 99), (128, 72)].into_iter().enumerate() {
            if w > cap.Width as usize {
                renderer.grow(device, SizeInt32 { Width: w as i32, Height: cap.Height }).unwrap();
            }
            let image: Vec<u8> = (0..w*h).flat_map(|i| {
                let (x, y) = (i % w, i / w);
                [(x + n) as u8, (y + n * 12) as u8, (223 - x / 2 - y / 2) as u8, 255]
            }).collect();
            let area = D3D11_BOX { right: w as u32, bottom: h as u32, back: 1, ..Default::default() };
            ctx.UpdateSubresource(&renderer.input, 0, Some(&area), image.as_ptr().cast(), 4 * w as u32, 0);
            let rect = RECT { right: w as i32, bottom: h as i32, ..Default::default() };
            let frame = renderer.draw(device, ctx, rect, 120).unwrap().unwrap();
            if let Some(last) = &retained { assert!(!Arc::ptr_eq(last, &frame)); }
            ctx.CopyResource(&staging, frame.as_ref());
            retained = Some(frame);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).unwrap();
            for (y, row) in actual.as_chunks_mut::<W>().0.iter_mut().enumerate() {
                let src = mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize);
                row.copy_from_slice(std::slice::from_raw_parts(src, W));
            }
            ctx.Unmap(&staging, 0);
            convert(w, h, (W as u32, H as u32), &mut expected, |y| &image[y*w*4..(y+1)*w*4]);
            for (i, (a, b)) in actual.iter().zip(&expected).enumerate() {
                assert!(a.abs_diff(*b) <= 2, "frame {n}, byte {i}: shader {a}, reference {b}");
            }
        }

        // At the first larger presentation the new strip may be incomplete.
        // The live picture must keep its bars, while a separate full-width
        // sample must still be available if no subsequent frame arrives.
        let full = RECT { right: W as i32, bottom: H as i32, ..Default::default() };
        let narrow = RECT { right: 64, ..full };
        let first = renderer.capture(device, ctx, narrow, 120, None).unwrap().unwrap();
        assert!(first.idle.is_none());
        let transition = renderer.capture(device, ctx, full, 120, None).unwrap().unwrap();
        let Picture::Gpu(live) = transition.picture else { panic!("missing window surface") };
        let idle = transition.idle.unwrap();
        assert!(!Arc::ptr_eq(&live, &idle));
        let left = |frame: &Surface| {
            ctx.CopyResource(&staging, frame.as_ref());
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map)).unwrap();
            let y = *map.pData.cast::<u8>().add((H / 2) * map.RowPitch as usize + 2);
            ctx.Unmap(&staging, 0);
            y
        };
        assert_eq!(left(&live), 16);
        assert!(left(&idle).abs_diff(expected[W * (H / 2) + 2]) <= 2);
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
            assert!(out[256..].as_chunks::<2>().0.iter().all(|v| v == &yuv[1..]));
        }
    }
}
