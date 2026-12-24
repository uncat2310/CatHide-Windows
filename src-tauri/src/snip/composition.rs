//! Windows 11 command bars with retained vector visuals, no desktop-sized GPU surface.
use super::{inset_button, line_bar::Control, wide, Overlay, Tool, ToolShapes, P};
use std::cell::Cell;
use windows::{
    core::{implement, w, Interface, Ref, Result, BOOL, PCWSTR},
    Graphics::{IGeometrySource2D, IGeometrySource2D_Impl},
    System::DispatcherQueueController,
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Dwm::*,
        },
        System::{
            LibraryLoader::GetModuleHandleW,
            WinRT::{
                Composition::*, CreateDispatcherQueueController, DispatcherQueueOptions, Graphics::Direct2D::*, DQTAT_COM_STA,
                DQTYPE_THREAD_CURRENT,
            },
        },
        UI::{Controls::MARGINS, WindowsAndMessaging::*},
    },
    UI::Composition::{
        CompositionColorBrush, CompositionPath, CompositionRoundedRectangleGeometry, CompositionShapeCollection, CompositionSpriteShape,
        CompositionStrokeCap, CompositionStrokeLineJoin, Compositor, Desktop::DesktopWindowTarget, SpriteVisual,
    },
};
use windows_numerics::{Vector2, Vector3};

fn point(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

// Give Windows Composition the native path without allocating a Direct3D
// device or staging a texture. The system can ask for a path from its factory.
#[implement(IGeometrySource2D, IGeometrySource2DInterop)]
struct Outline(ID2D1PathGeometry);
impl IGeometrySource2D_Impl for Outline_Impl {}
impl IGeometrySource2DInterop_Impl for Outline_Impl {
    fn GetGeometry(&self) -> Result<ID2D1Geometry> {
        self.0.cast()
    }
    fn TryGetGeometryUsingFactory(&self, factory: Ref<ID2D1Factory>) -> Result<ID2D1Geometry> {
        let factory = factory.as_ref().ok_or(E_POINTER)?;
        unsafe {
            if *factory == self.0.GetFactory()? {
                return self.GetGeometry();
            }
            let path = factory.CreatePathGeometry()?;
            let sink = path.Open()?;
            self.0.Stream(&sink)?;
            sink.Close()?;
            path.cast()
        }
    }
}

#[derive(Clone)]
struct Device {
    comp: Compositor,
    factory: ID2D1Factory,
    icons: IDWriteFontFace,
    label: IDWriteFontFace,
    transparent: bool,
}
impl Device {
    unsafe fn new() -> Result<Self> {
        // One queue on the existing hotkey thread, never a second UI loop.
        thread_local! {
            static QUEUE: std::cell::OnceCell<Result<DispatcherQueueController>> = const { std::cell::OnceCell::new() };
        }
        QUEUE.with(|queue| {
            queue
                .get_or_init(|| {
                    CreateDispatcherQueueController(DispatcherQueueOptions {
                        dwSize: size_of::<DispatcherQueueOptions>() as u32,
                        threadType: DQTYPE_THREAD_CURRENT,
                        apartmentType: DQTAT_COM_STA,
                    })
                })
                .clone()
        })?;
        let comp = Compositor::new()?;
        let factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, None)?;
        let text: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let mut families = None;
        text.GetSystemFontCollection(&mut families, false)?;
        let families = families.ok_or(E_FAIL)?;
        let face = |name: PCWSTR, weight| -> Result<IDWriteFontFace> {
            let mut id = 0;
            let mut found = BOOL::default();
            families.FindFamilyName(name, &mut id, &mut found)?;
            if !found.as_bool() {
                return Err(E_FAIL.into());
            }
            families
                .GetFontFamily(id)?
                .GetFirstMatchingFont(weight, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL)?
                .CreateFontFace()
        };
        let icons = face(w!("Segoe Fluent Icons"), DWRITE_FONT_WEIGHT_NORMAL)?;
        let label = face(w!("Segoe UI"), DWRITE_FONT_WEIGHT_SEMI_BOLD)?;
        let transparent = windows::UI::ViewManagement::UISettings::new()
            .and_then(|s| s.AdvancedEffectsEnabled())
            .unwrap_or(false);
        Ok(Self {
            comp,
            factory,
            icons,
            label,
            transparent,
        })
    }
}

struct Host(HWND);

impl Drop for Host {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

unsafe extern "system" fn host_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => LRESULT(1),
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

impl Host {
    unsafe fn new(owner: HWND, area: RECT, dark: bool) -> Result<Self> {
        let instance = GetModuleHandleW(None)?.into();
        let class = w!("CatHideCompositionBar");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(host_proc),
            hInstance: instance,
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassW(&wc);
        let style = WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP;
        let host = Self(CreateWindowExW(
            style,
            class,
            w!(""),
            WS_POPUP,
            area.left,
            area.top,
            area.right - area.left,
            area.bottom - area.top,
            Some(owner),
            None,
            Some(instance),
            None,
        )?);
        let set = |key, value: i32| DwmSetWindowAttribute(host.0, key, std::ptr::from_ref(&value).cast(), size_of::<i32>() as u32);
        set(DWMWA_USE_IMMERSIVE_DARK_MODE, dark as i32)?;
        set(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND.0)?;
        set(DWMWA_USE_HOSTBACKDROPBRUSH, 1)?;
        let margins = MARGINS {
            cxLeftWidth: -1,
            ..Default::default()
        };
        DwmExtendFrameIntoClientArea(host.0, &margins)?;
        Ok(host)
    }
}

// Placement and hover are visual properties. Regenerate paths only when
// a displayed command changes or the selection moves to a new DPI.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Commands {
    Main {
        selected: u32,
        disabled: u32,
        pressed: Option<usize>,
        recording: bool,
    },
    Tools {
        tool: Tool,
        settings: crate::ink::Settings,
        pressed: Option<Control>,
    },
}

struct Panel {
    content: Option<Commands>,
    _target: DesktopWindowTarget,
    hover: SpriteVisual,
    corner: CompositionRoundedRectangleGeometry,
    shapes: CompositionShapeCollection,
    device: Device,
    host: Host,
    area: RECT,
    visible: bool,
    current: Option<RECT>,
    scale: f32,
}

impl Panel {
    unsafe fn new(device: &Device, owner: HWND, area: RECT, scale: f32, dark: bool) -> Result<Self> {
        let host = Host::new(owner, area, dark)?;
        let comp = &device.comp;
        let target = comp.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(host.0, true)?;
        let root = comp.CreateContainerVisual()?;
        let width = (area.right - area.left) as f32;
        let height = (area.bottom - area.top) as f32;
        root.SetSize(point(width, height))?;
        if device.transparent {
            let backdrop = comp.CreateSpriteVisual()?;
            backdrop.SetSize(point(width, height))?;
            backdrop.SetBrush(&comp.CreateHostBackdropBrush()?)?;
            root.Children()?.InsertAtTop(&backdrop)?;
        }
        let tint = comp.CreateSpriteVisual()?;
        tint.SetSize(point(width, height))?;
        let tone = if dark { 30 } else { 250 };
        tint.SetBrush(&comp.CreateColorBrushWithColor(windows::UI::Color {
            A: if device.transparent { 180 } else { 255 },
            R: tone,
            G: tone,
            B: tone,
        })?)?;
        root.Children()?.InsertAtTop(&tint)?;
        let hover = comp.CreateSpriteVisual()?;
        hover.SetIsVisible(false)?;
        let corner = comp.CreateRoundedRectangleGeometry()?;
        corner.SetCornerRadius(point(7. * scale, 7. * scale))?;
        hover.SetClip(&comp.CreateGeometricClipWithGeometry(&corner)?)?;
        let c = if dark { 255 } else { 0 };
        let brush = comp.CreateColorBrushWithColor(windows::UI::Color {
            A: if dark { 32 } else { 20 },
            R: c,
            G: c,
            B: c,
        })?;
        hover.SetBrush(&brush)?;
        root.Children()?.InsertAtTop(&hover)?;
        let commands = comp.CreateShapeVisual()?;
        commands.SetSize(point(width, height))?;
        let shapes = commands.Shapes()?;
        root.Children()?.InsertAtTop(&commands)?;
        target.SetRoot(&root)?;
        Ok(Self {
            content: None,
            host,
            _target: target,
            hover,
            corner,
            shapes,
            device: device.clone(),
            area,
            scale,
            visible: false,
            current: None,
        })
    }

    fn fits(&self, r: RECT, scale: f32) -> bool {
        self.area.right - self.area.left == r.right - r.left && self.area.bottom - self.area.top == r.bottom - r.top && self.scale == scale
    }

    unsafe fn show(&mut self, area: RECT, item: Option<RECT>) -> Result<()> {
        if item != self.current || self.area != area {
            if let Some(r) = item {
                let (x, y) = ((r.left - area.left) as f32, (r.top - area.top) as f32);
                self.hover.SetOffset(Vector3 { X: x, Y: y, Z: 0. })?;
                let size = point((r.right - r.left) as f32, (r.bottom - r.top) as f32);
                self.hover.SetSize(size)?;
                self.corner.SetSize(size)?;
            }
            self.hover.SetIsVisible(item.is_some())?;
            self.current = item;
        }
        if !self.visible || area != self.area {
            SetWindowPos(
                self.host.0,
                Some(HWND_TOPMOST),
                area.left,
                area.top,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOSIZE | SWP_SHOWWINDOW,
            )?;
            self.area = area;
            self.visible = true;
        }
        Ok(())
    }

    unsafe fn hide(&mut self) {
        if self.visible {
            let _ = ShowWindow(self.host.0, SW_HIDE);
            self.visible = false;
        }
    }

    unsafe fn paint(&mut self, area: RECT, key: Commands, render: impl FnOnce(&Canvas)) -> Result<()> {
        if self.content == Some(key) {
            return Ok(());
        }
        self.shapes.Clear()?;
        let canvas = Canvas {
            area,
            panel: self,
            failed: Cell::new(false),
        };
        render(&canvas);
        if canvas.failed.get() {
            return Err(E_FAIL.into());
        }
        self.content = Some(key);
        Ok(())
    }
}

struct Canvas<'a> {
    area: RECT,
    panel: &'a Panel,
    failed: Cell<bool>,
}
impl Canvas<'_> {
    fn attempt(&self, op: impl FnOnce() -> Result<()>) {
        if !self.failed.get() && op().is_err() {
            self.failed.set(true)
        }
    }
    fn color(&self, argb: u32) -> Result<CompositionColorBrush> {
        self.panel.device.comp.CreateColorBrushWithColor(windows::UI::Color {
            A: (argb >> 24) as u8,
            R: (argb >> 16) as u8,
            G: (argb >> 8) as u8,
            B: argb as u8,
        })
    }
    fn add(&self, shape: CompositionSpriteShape, fill: u32, stroke: Option<(u32, f32)>) -> Result<()> {
        if fill != 0 {
            shape.SetFillBrush(&self.color(fill)?)?;
        }
        if let Some((argb, width)) = stroke {
            shape.SetStrokeBrush(&self.color(argb)?)?;
            shape.SetStrokeThickness(width)?;
            shape.SetStrokeStartCap(CompositionStrokeCap::Round)?;
            shape.SetStrokeEndCap(CompositionStrokeCap::Round)?;
            shape.SetStrokeLineJoin(CompositionStrokeLineJoin::Round)?;
        }
        self.panel.shapes.Append(&shape)
    }
    fn path(&self, geometry: ID2D1PathGeometry) -> Result<CompositionSpriteShape> {
        let comp = &self.panel.device.comp;
        let source: IGeometrySource2D = Outline(geometry).into();
        comp.CreateSpriteShapeWithGeometry(&comp.CreatePathGeometryWithPath(&CompositionPath::Create(&source)?)?)
    }
    unsafe fn caption(&self, r: RECT, icon: bool, text: &[u16], argb: u32) {
        self.attempt(|| {
            let device = &self.panel.device;
            let (font, em) = if icon { (&device.icons, 16.) } else { (&device.label, 12.) };
            let count = text.len() as u32;
            let chars: Vec<u32> = text.iter().map(|c| u32::from(*c)).collect();
            let mut glyphs = vec![0u16; text.len()];
            font.GetGlyphIndices(chars.as_ptr(), count, glyphs.as_mut_ptr())?;
            if glyphs.contains(&0) {
                return Err(E_FAIL.into());
            }
            let outline = device.factory.CreatePathGeometry()?;
            let sink = outline.Open()?;
            font.GetGlyphRunOutline(em * self.panel.scale, glyphs.as_ptr(), None, None, count, false, false, &sink)?;
            sink.Close()?;
            let b = outline.GetBounds(None)?;
            let x = ((r.left + r.right) as f32 - b.left - b.right) * 0.5 - self.area.left as f32;
            let y = ((r.top + r.bottom) as f32 - b.top - b.bottom) * 0.5 - self.area.top as f32;
            let shape = self.path(outline)?;
            shape.SetOffset(point(x, y))?;
            self.add(shape, argb, None)
        });
    }

    fn local(&self, p: P) -> Vector2 {
        point(p.x - self.area.left as f32, p.y - self.area.top as f32)
    }

    unsafe fn figure(&self, pts: &[P], argb: u32, width: Option<f32>) {
        if pts.len() < 2 {
            return;
        }
        self.attempt(|| {
            let geometry = self.panel.device.factory.CreatePathGeometry()?;
            let sink = geometry.Open()?;
            let line = width.is_some();
            sink.BeginFigure(
                self.local(pts[0]),
                if line { D2D1_FIGURE_BEGIN_HOLLOW } else { D2D1_FIGURE_BEGIN_FILLED },
            );
            for p in &pts[1..] {
                sink.AddLine(self.local(*p));
            }
            sink.EndFigure(if line { D2D1_FIGURE_END_OPEN } else { D2D1_FIGURE_END_CLOSED });
            sink.Close()?;
            self.add(self.path(geometry)?, if line { 0 } else { argb }, width.map(|w| (argb, w)))
        });
    }
}

impl ToolShapes for Canvas<'_> {
    const LAYERED_HOVER: bool = true;

    unsafe fn lines(&self, pts: &[P], argb: u32, width: f32) {
        self.figure(pts, argb, Some(width))
    }

    unsafe fn polygon(&self, pts: &[P], argb: u32) {
        self.figure(pts, argb, None)
    }

    unsafe fn ellipse(&self, center: P, radius: f32, fill: u32, stroke: Option<(u32, f32)>) {
        self.attempt(|| {
            let comp = &self.panel.device.comp;
            let circle = comp.CreateEllipseGeometry()?;
            circle.SetCenter(self.local(center))?;
            circle.SetRadius(point(radius, radius))?;
            self.add(comp.CreateSpriteShapeWithGeometry(&circle)?, fill, stroke)
        });
    }

    unsafe fn round_rect(&self, r: RECT, radius: f32, fill: u32, stroke: Option<(u32, f32)>) {
        self.attempt(|| {
            let comp = &self.panel.device.comp;
            let rect = comp.CreateRoundedRectangleGeometry()?;
            rect.SetSize(point((r.right - r.left) as f32, (r.bottom - r.top) as f32))?;
            rect.SetCornerRadius(point(radius, radius))?;
            rect.SetOffset(point((r.left - self.area.left) as f32, (r.top - self.area.top) as f32))?;
            self.add(comp.CreateSpriteShapeWithGeometry(&rect)?, fill, stroke)
        });
    }
}
// Scope all graphics allocations to a single capture. Opening the app or using
// the editor alone never starts a second graphics stack.
#[derive(Default)]
pub(super) struct Bars {
    main: Option<Panel>,
    tools: Option<Panel>,
    device: Option<Device>,
}

impl Bars {
    pub(super) unsafe fn prepare(&mut self, owner: HWND) {
        // Test the actual DWM capability. Older Windows versions stay on software.
        let mut corners = DWMWCP_DEFAULT;
        if DwmGetWindowAttribute(
            owner,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            std::ptr::from_mut(&mut corners).cast(),
            size_of_val(&corners) as u32,
        )
        .is_ok()
        {
            self.device = Device::new().ok();
        }
    }

    pub(super) fn visible(&self) -> bool {
        self.main.as_ref().is_some_and(|panel| panel.visible)
    }

    unsafe fn render(&mut self, owner: &Overlay) -> Result<bool> {
        let Some(bar) = owner.toolbar_rect else {
            for panel in [&mut self.main, &mut self.tools].into_iter().flatten() {
                panel.hide();
            }
            return Ok(false);
        };
        let Some(device) = self.device.as_ref() else { return Ok(false) };
        let update = |slot: &mut Option<Panel>, area: RECT, highlight: Option<RECT>, key: Commands| -> Result<()> {
            let screen = owner.bar_screen_rect(area);
            if slot.as_ref().is_none_or(|p| !p.fits(screen, owner.scale)) {
                *slot = Some(Panel::new(device, owner.hwnd, screen, owner.scale, owner.dark)?);
            }
            let panel = slot.as_mut().ok_or(E_FAIL)?;
            panel.paint(area, key, |g| {
                if matches!(key, Commands::Main { .. }) {
                    owner.paint_buttons(g);
                    owner.for_icons(|r, glyph, color| g.caption(r, true, &[glyph], color));
                } else {
                    let tools = &owner.line_bar;
                    tools.paint(g, owner.dark, owner.scale);
                    if let Some(r) = tools.value_rect() {
                        g.caption(
                            r,
                            false,
                            &wide(&format!("{} px", tools.width())),
                            if owner.dark { 0xFFE8E8E8 } else { 0xFF242428 },
                        );
                    }
                }
            })?;
            panel.show(screen, highlight.map(|r| owner.bar_screen_rect(r)))
        };
        let mut selected = 0;
        let mut disabled = 0;
        for &(_, item, index) in &owner.toolbar {
            if let Some(item) = item {
                if owner.selected(item) {
                    selected |= 1 << index;
                }
                if !owner.enabled(item) {
                    disabled |= 1 << index;
                }
            }
        }
        let key = Commands::Main {
            selected,
            disabled,
            pressed: owner.pressed,
            recording: crate::record::active(),
        };
        update(&mut self.main, bar, owner.main_highlight(), key)?;
        if let Some(area) = owner.line_bar.rect {
            let tools = &owner.line_bar;
            update(
                &mut self.tools,
                area,
                tools.highlight(),
                Commands::Tools {
                    tool: tools.tool,
                    settings: tools.style,
                    pressed: tools.pressed,
                },
            )?;
        } else if let Some(panel) = self.tools.as_mut() {
            panel.hide();
        }
        Ok(true)
    }
}

impl Overlay {
    fn bar_screen_rect(&self, r: RECT) -> RECT {
        let POINT { x, y } = self.origin;
        RECT {
            left: r.left + x,
            top: r.top + y,
            right: r.right + x,
            bottom: r.bottom + y,
        }
    }

    fn main_highlight(&self) -> Option<RECT> {
        let index = self.hovered?;
        let &(r, item, _) = self.toolbar.get(index)?;
        let item = item?;
        (self.enabled(item) && !self.selected(item) && self.pressed != Some(index)).then(|| inset_button(r))
    }

    pub(super) unsafe fn sync_bars(&mut self) -> bool {
        let mut bars = std::mem::take(&mut self.bars);
        // Drop both panels if a device, surface, or window fails. The very same
        // paint then draws both bars in software and all commands remain usable.
        if let Ok(visible) = bars.render(self) {
            self.bars = bars;
            visible
        } else {
            false
        }
    }

    pub(super) unsafe fn update_bar_hover(&mut self) -> bool {
        if !self.bars.visible() {
            return false;
        }
        let main = self.main_highlight().map(|r| self.bar_screen_rect(r));
        let tools = self.line_bar.highlight().map(|r| self.bar_screen_rect(r));
        let ok = [(&mut self.bars.main, main), (&mut self.bars.tools, tools)]
            .into_iter()
            .all(|(slot, item)| {
                slot.as_mut()
                    .filter(|p| p.visible)
                    .is_none_or(|panel| panel.show(panel.area, item).is_ok())
            });
        if !ok {
            self.bars = Bars::default();
        }
        ok
    }
}
