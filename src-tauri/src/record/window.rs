//! Window capture on B370: leave the video processor out of the resize path.
//! Only the shader's crop changes. The encoder always sees ordinary private
//! NV12 surfaces of the original output size, never a WGC allocation.
use super::*;
use windows::core::{s, PCSTR};
use windows::Win32::Graphics::Direct3D::{Fxc::D3DCompile, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM};

type Planes = [ID3D11RenderTargetView; 2];

// DWM can enlarge the window before its client has repainted the new strip.
// For a short, bounded interval keep sampling the part that already existed.
// Never extend the deadline during a continuous drag.
#[derive(Default)]
struct Repaint {
    visible: Option<RECT>,
    until: Option<Instant>,
}

impl Repaint {
    fn update(&mut self, crop: RECT, now: Instant) -> RECT {
        let old = self.visible.unwrap_or(crop);
        let growing = crop.right > old.right || crop.bottom > old.bottom;
        if !growing || self.until.is_some_and(|end| now >= end) {
            self.until = None;
            self.visible = Some(crop);
            return crop;
        }
        // Ignore subpixel rounding and small steps during a gradual resize.
        if self.until.is_none() && (crop.right - old.right).max(crop.bottom - old.bottom) >= 32 {
            self.until = Some(now + Duration::from_millis(50));
        }
        let mut visible = crop;
        if self.until.is_some() {
            visible.right = old.right.min(crop.right);
            visible.bottom = old.bottom.min(crop.bottom);
        }
        self.visible = Some(visible);
        visible
    }
}

unsafe fn planes(device: &ID3D11Device, nv12: &ID3D11Texture2D) -> Result<Planes, String> {
    let view = |format| {
        let mut out = None;
        let desc = D3D11_RENDER_TARGET_VIEW_DESC {
            Format: format, ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        device.CreateRenderTargetView(nv12, Some(&desc), Some(&mut out)).map_err(fail("录屏色彩转换"))?;
        out.ok_or_else(|| "无法创建录屏色彩缓冲。".to_string())
    };
    Ok([view(DXGI_FORMAT_R8_UNORM)?, view(DXGI_FORMAT_R8G8_UNORM)?])
}

unsafe fn compile(entry: PCSTR, target: PCSTR) -> Result<Vec<u8>, String> {
    const SOURCE: &[u8] = include_bytes!("window.hlsl");
    let mut blob = None;
    D3DCompile(SOURCE.as_ptr().cast(), SOURCE.len(), PCSTR::null(), None, None, entry,
        target, 0, 0, &mut blob, None).map_err(fail("录屏着色器"))?;
    let blob = blob.ok_or("无法编译录屏着色器。")?;
    Ok(std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize()).to_vec())
}

// Media Foundation shares the immediate context. Keep both plane draws
// together without holding this lock while waiting for WGC or the encoder.
struct DrawGuard<'a>(&'a ID3D11Multithread);

impl Drop for DrawGuard<'_> {
    fn drop(&mut self) { unsafe { self.0.Leave(); } }
}

pub(super) struct Renderer {
    lock: ID3D11Multithread,
    repaint: Repaint,
    pub(super) input: ID3D11Texture2D,
    view: ID3D11ShaderResourceView,
    texel: [f32; 2],
    size: (u32, u32),
    vertex: ID3D11VertexShader,
    shaders: [ID3D11PixelShader; 2],
    sampler: ID3D11SamplerState,
    geometry: ID3D11Buffer,
    output: SurfacePool<Planes>,
}

impl Renderer {
    pub(super) unsafe fn new(device: &ID3D11Device, ctx: &ID3D11DeviceContext, cap: SizeInt32, size: (u32, u32), fps: u32) -> Result<Self, String> {
        let lock: ID3D11Multithread = ctx.cast().map_err(fail("录屏上下文"))?;
        let _ = lock.SetMultithreadProtected(true);
        // Compile the included source once, never a file from the working directory.
        static CODE: std::sync::OnceLock<Result<[Vec<u8>; 3], String>> = std::sync::OnceLock::new();
        let [vs, y, uv] = CODE.get_or_init(|| Ok([
            compile(s!("vertex"), s!("vs_4_0"))?,
            compile(s!("luma"), s!("ps_4_0"))?,
            compile(s!("chroma"), s!("ps_4_0"))?,
        ])).as_ref().map_err(Clone::clone)?;
        let mut vertex = None;
        device.CreateVertexShader(vs, None, Some(&mut vertex)).map_err(fail("录屏着色器"))?;
        let pixel = |code: &[u8]| {
            let mut ps = None;
            device.CreatePixelShader(code, None, Some(&mut ps)).map_err(fail("录屏着色器"))?;
            ps.ok_or_else(|| "无法创建录屏着色器。".to_string())
        };
        let mut sampler = None;
        let desc = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT, AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressV: D3D11_TEXTURE_ADDRESS_CLAMP, AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
            ComparisonFunc: D3D11_COMPARISON_NEVER, MaxAnisotropy: 1, ..Default::default()
        };
        device.CreateSamplerState(&desc, Some(&mut sampler)).map_err(fail("录屏采样"))?;
        let mut geometry = None;
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: 32, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        device.CreateBuffer(&desc, None, Some(&mut geometry)).map_err(fail("录屏参数"))?;
        let (input, view, texel) = Self::source(device, cap)?;
        let mut output = SurfacePool::new();
        // Probe both views before starting WGC or the media clock.
        output.acquire(device, size, fps, |t| planes(device, t))?.ok_or("无法创建录屏缓冲。")?;
        Ok(Self {
            lock, repaint: Repaint::default(), input, view, texel, size, vertex: vertex.ok_or("无法创建录屏着色器。")?,
            shaders: [pixel(y)?, pixel(uv)?], sampler: sampler.ok_or("无法创建录屏采样器。")?,
            geometry: geometry.ok_or("无法创建录屏参数。")?, output,
        })
    }

    unsafe fn source(device: &ID3D11Device, cap: SizeInt32) -> Result<(ID3D11Texture2D, ID3D11ShaderResourceView, [f32; 2]), String> {
        let (w, h) = (cap.Width as u32, cap.Height as u32);
        let input = texture(device, w, h, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_BIND_SHADER_RESOURCE.0 as u32)?;
        let mut view = None;
        device.CreateShaderResourceView(&input, None, Some(&mut view)).map_err(fail("录屏采样"))?;
        Ok((input, view.ok_or("无法读取窗口画面。")?, [1.0 / w as f32, 1.0 / h as f32]))
    }

    pub(super) unsafe fn grow(&mut self, device: &ID3D11Device, cap: SizeInt32) -> Result<(), String> {
        (self.input, self.view, self.texel) = Self::source(device, cap)?;
        Ok(())
    }

    pub(super) unsafe fn capture(&mut self, device: &ID3D11Device, ctx: &ID3D11DeviceContext,
        crop: RECT, fps: u32, time: Option<i64>) -> Result<Option<Captured>, String>
    {
        let visible = self.repaint.update(crop, Instant::now());
        let Some(picture) = self.draw(device, ctx, visible, fps)? else { return Ok(None) };
        // A static client may never send another update. Keep its full picture
        // for the idle path only. The next arrival supersedes both views.
        let idle = if visible != crop { self.draw(device, ctx, crop, fps)? } else { None };
        Ok(Some(Captured { picture: Picture::Gpu(picture), time, revision: false, idle }))
    }

    pub(super) unsafe fn draw(&mut self, device: &ID3D11Device, ctx: &ID3D11DeviceContext, crop: RECT, fps: u32)
        -> Result<Option<Surface>, String>
    {
        let Some((out, targets)) = self.output.acquire(device, self.size, fps, |t| planes(device, t))? else {
            return Ok(None);
        };
        let (w, h) = ((crop.right - crop.left) as u32, (crop.bottom - crop.top) as u32);
        let (ow, oh) = self.size;
        let dst = letterbox(w, h, ow, oh);
        let params = [
            w as f32, h as f32, self.texel[0], self.texel[1], dst.left as f32, dst.top as f32,
            (dst.right - dst.left) as f32, (dst.bottom - dst.top) as f32,
        ];
        self.lock.Enter();
        let _guard = DrawGuard(&self.lock);
        ctx.UpdateSubresource(&self.geometry, 0, None, params.as_ptr().cast(), 0, 0);
        ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        ctx.VSSetShader(&self.vertex, None);
        ctx.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
        ctx.PSSetConstantBuffers(0, Some(&[Some(self.geometry.clone())]));
        ctx.PSSetShaderResources(0, Some(&[Some(self.view.clone())]));
        for (i, target) in targets.into_iter().enumerate() {
            let viewport = D3D11_VIEWPORT {
                Width: (ow >> i) as f32, Height: (oh >> i) as f32, MaxDepth: 1.0, ..Default::default()
            };
            ctx.RSSetViewports(Some(&[viewport]));
            ctx.OMSetRenderTargets(Some(&[Some(target)]), None);
            ctx.PSSetShader(&self.shaders[i], None);
            ctx.Draw(3, 0);
        }
        ctx.OMSetRenderTargets(None, None);
        ctx.PSSetShaderResources(0, Some(&[None]));
        Ok(Some(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(w: i32, h: i32) -> RECT {
        RECT { right: w, bottom: h, ..Default::default() }
    }

    #[test]
    fn keeps_the_live_overlap_during_a_restore_and_bounds_the_delay() {
        let mut repaint = Repaint::default();
        let now = Instant::now();
        let narrow = rect(1962, 1443);
        let full = rect(2566, 1443);
        assert_eq!(repaint.update(full, now), full);
        assert_eq!(repaint.update(narrow, now), narrow);
        assert_eq!(repaint.update(full, now), narrow);
        assert_eq!(repaint.update(full, now + Duration::from_millis(17)), narrow);
        let taller = rect(2566, 1600);
        assert_eq!(repaint.update(taller, now + Duration::from_millis(34)), narrow);
        assert_eq!(repaint.update(taller, now + Duration::from_millis(50)), taller);
        assert_eq!(repaint.update(rect(2567, 1601), now + Duration::from_millis(51)), rect(2567, 1601));
    }

    #[test]
    fn a_rotation_or_cancel_never_samples_beyond_the_new_content() {
        let mut repaint = Repaint::default();
        let now = Instant::now();
        repaint.update(rect(1080, 1920), now);
        assert_eq!(repaint.update(rect(1920, 1080), now), rect(1080, 1080));
        assert_eq!(repaint.update(rect(900, 600), now), rect(900, 600));
        assert!(repaint.until.is_none());
    }
}
