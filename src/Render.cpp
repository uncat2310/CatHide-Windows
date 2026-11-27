#include "App.h"
void App::notice(const std::wstring &s) {
    toast = s;
    toastUntil = now() + 2600;
    InvalidateRect(hwnd, nullptr, FALSE);
}
void App::error(const std::wstring &s) {
    if (headless)
        throw std::runtime_error("Headless operation failed");
    MessageBoxW(hwnd, s.c_str(), L"猫猫藏藏 · 无法完成操作", MB_OK | MB_ICONERROR);
}
void App::loadPrefs() {
    wchar_t path[MAX_PATH];
    SHGetFolderPathW(nullptr, CSIDL_LOCAL_APPDATA, nullptr, 0, path);
    config = std::wstring(path) + L"\\CatHide";
    fs::create_directories(config);
    config += L"\\settings.ini";
    theme = std::clamp(int(GetPrivateProfileIntW(L"appearance", L"theme", 0, config.c_str())), 0, 2);
    jpeg = GetPrivateProfileIntW(L"export", L"jpeg", 0, config.c_str()) != 0;
    keys.assign(std::begin(defaults), std::end(defaults));
    for (auto &k : keys) {
        std::wstring id = std::to_wstring(k.cmd);
        UINT v = GetPrivateProfileIntW(L"shortcuts", id.c_str(), k.key | (k.mods << 16), config.c_str());
        if ((v & 65535) > 0 && (v & 65535) < 256 && (v >> 16) < 8) {
            k.key = v & 65535;
            k.mods = v >> 16;
        }
    }
    DWORD light = 1, size = sizeof(light);
    RegGetValueW(HKEY_CURRENT_USER, L"Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
                 L"AppsUseLightTheme", RRF_RT_REG_DWORD, nullptr, &light, &size);
    dark = theme == 2 || (theme == 0 && !light);
}
void App::savePrefs() {
    auto set = [&](const wchar_t *sec, const wchar_t *key, int v) {
        WritePrivateProfileStringW(sec, key, std::to_wstring(v).c_str(), config.c_str());
    };
    set(L"appearance", L"theme", theme);
    set(L"export", L"jpeg", jpeg);
    for (auto &k : keys)
        set(L"shortcuts", std::to_wstring(k.cmd).c_str(), int(k.key | (k.mods << 16)));
}
void App::init(HWND window) {
    hwnd = window;
    dpi = headless ? 192.f : float(GetDpiForWindow(hwnd));
    if (!headless) {
        loadPrefs();
        ImmAssociateContextEx(hwnd, nullptr, 0);
    }
    graphics();
    if (headless)
        return;
    DragAcceptFiles(hwnd, TRUE);
    GESTURECONFIG gc[2] = {
        {GID_ZOOM, GC_ZOOM, 0},
        {GID_PAN, GC_PAN | GC_PAN_WITH_SINGLE_FINGER_HORIZONTALLY | GC_PAN_WITH_SINGLE_FINGER_VERTICALLY, 0}};
    SetGestureConfig(hwnd, 0, 2, gc, sizeof(GESTURECONFIG));
    SetTimer(hwnd, 1, 100, nullptr);
    BOOL mode = dark;
    DwmSetWindowAttribute(hwnd, 20, &mode, sizeof(mode));
    DWORD corner = 2;
    DwmSetWindowAttribute(hwnd, 33, &corner, sizeof(corner));
    MARGINS margins = {1, 1, 1, 1};
    DwmExtendFrameIntoClientArea(hwnd, &margins);
}
void App::graphics() {
    UINT flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
    D3D_FEATURE_LEVEL level;
    HRESULT hr = D3D11CreateDevice(nullptr, D3D_DRIVER_TYPE_HARDWARE, nullptr, flags, nullptr, 0,
                                   D3D11_SDK_VERSION, &d3d, &level, nullptr);
    if (FAILED(hr))
        check(D3D11CreateDevice(nullptr, D3D_DRIVER_TYPE_WARP, nullptr, flags, nullptr, 0, D3D11_SDK_VERSION,
                                &d3d, &level, nullptr),
              "Create graphics device");
    D2D1_FACTORY_OPTIONS options = {};
    check(D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, options, d2factory.GetAddressOf()),
          "Create Direct2D factory");
    ComPtr<IDXGIDevice> dxgi;
    check(d3d.As(&dxgi), "DXGI device");
    check(d2factory->CreateDevice(dxgi.Get(), &d2device), "Create Direct2D device");
    check(d2device->CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE, &dc), "Create Direct2D context");
    if (!headless) {
        ComPtr<IDXGIAdapter> adapter;
        dxgi->GetAdapter(&adapter);
        ComPtr<IDXGIFactory2> factory;
        adapter->GetParent(IID_PPV_ARGS(&factory));
        DXGI_SWAP_CHAIN_DESC1 desc = {};
        desc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
        desc.SampleDesc.Count = 1;
        desc.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
        desc.BufferCount = 2;
        desc.SwapEffect = DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL;
        desc.Flags = DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT;
        check(factory->CreateSwapChainForHwnd(d3d.Get(), hwnd, &desc, nullptr, nullptr, &swap),
              "Create swap chain");
        factory->MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER);
        ComPtr<IDXGISwapChain2> pacing;
        if (SUCCEEDED(swap.As(&pacing))) {
            pacing->SetMaximumFrameLatency(1);
            frameReady = pacing->GetFrameLatencyWaitableObject();
        }
    }
    check(DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED, __uuidof(IDWriteFactory),
                              reinterpret_cast<IUnknown **>(dw.GetAddressOf())),
          "Create text factory");
    dc->SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
    check(dc->CreateSolidColorBrush(C(0), &ink), "Create brush");
    check(dc->CreateEffect(CLSID_D2D1GaussianBlur, &blur), "Create glass effect");
    blur->SetValue(D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION, 16.f);
    blur->SetValue(D2D1_GAUSSIANBLUR_PROP_OPTIMIZATION, D2D1_GAUSSIANBLUR_OPTIMIZATION_SPEED);
    blur->SetValue(D2D1_GAUSSIANBLUR_PROP_BORDER_MODE, D2D1_BORDER_MODE_HARD);
    if (SUCCEEDED(dc->CreateEffect(CLSID_D2D1Saturation, &saturate)) && saturate)
        saturate->SetValue(D2D1_SATURATION_PROP_SATURATION, 1.28f);
    D2D1_STROKE_STYLE_PROPERTIES strokeProperties = D2D1::StrokeStyleProperties();
    strokeProperties.startCap = strokeProperties.endCap = strokeProperties.dashCap = D2D1_CAP_STYLE_ROUND;
    strokeProperties.lineJoin = D2D1_LINE_JOIN_ROUND;
    d2factory->CreateStrokeStyle(strokeProperties, nullptr, 0, &roundStroke);
    targets();
    imageBitmap = (preview ? bitmap(*preview) : nullptr);
    views.clear();
    tiles.clear();
    for (auto &d : docs) {
        views.push_back(d.displayPreview ? bitmap(*d.displayPreview) : nullptr);
        tiles.push_back(tileTexture(d.thumbnail));
    }
    try {
        HRSRC resource = FindResourceW(GetModuleHandleW(nullptr), MAKEINTRESOURCEW(2), RT_RCDATA);
        if (!resource)
            throw std::runtime_error("Missing embedded app icon");
        HGLOBAL data = LoadResource(GetModuleHandleW(nullptr), resource);
        ComPtr<IStream> stream;
        stream.Attach(SHCreateMemStream(static_cast<const BYTE *>(LockResource(data)),
                                        SizeofResource(GetModuleHandleW(nullptr), resource)));
        Image icon = decodeStream(stream.Get(), 128);
        iconBitmap = bitmap(icon);
    } catch (...) {
    }
}
void App::targets() {
    if (!dc)
        return;
    if (headless) {
        dc->SetTarget(nullptr);
        target.Reset();
        scene.Reset();
        blurredScene.Reset();
        blurInput.Reset();
        dockBuffer.Reset();
        blur->SetInput(0, nullptr);
        if (saturate)
            saturate->SetInputEffect(0, nullptr);
        auto properties = D2D1::BitmapProperties1(
            D2D1_BITMAP_OPTIONS_TARGET, D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_IGNORE),
            dpi, dpi);
        auto size = D2D1::SizeU(UINT(W * dpi / 96), UINT(H * dpi / 96));
        check(dc->CreateBitmap(size, nullptr, 0, &properties, &target), "Create offscreen target");
        check(dc->CreateBitmap(size, nullptr, 0, &properties, &scene), "Create offscreen scene");
        auto smallSize = D2D1::SizeU(std::max(1u, UINT(size.width * BlurScale)),
                                     std::max(1u, UINT(size.height * BlurScale)));
        auto smallProps = D2D1::BitmapProperties1(
            D2D1_BITMAP_OPTIONS_TARGET, D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_IGNORE),
            dpi, dpi);
        check(dc->CreateBitmap(smallSize, nullptr, 0, &smallProps, &blurInput), "Create blur source");
        check(dc->CreateBitmap(smallSize, nullptr, 0, &smallProps, &blurredScene), "Create blurred glass");
        dc->SetDpi(dpi, dpi);
        blur->SetInput(0, blurInput.Get());
        blur->SetValue(D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION, 16.f * dpi / 96 * BlurScale);
        if (saturate)
            saturate->SetInputEffect(0, blur.Get());
        dockBuffer.Reset();
        dockBufferKey = 0;
        dc->SetTarget(target.Get());
        sceneDirty = true;
        return;
    }
    dc->SetTarget(nullptr);
    target.Reset();
    scene.Reset();
    blurredScene.Reset();
    blurInput.Reset();
    dockBuffer.Reset();
    dockBufferKey = 0;
    blur->SetInput(0, nullptr);
    if (saturate)
        saturate->SetInputEffect(0, nullptr);
    RECT r;
    GetClientRect(hwnd, &r);
    UINT pw = std::max(1L, r.right), ph = std::max(1L, r.bottom);
    W = pw * 96.f / dpi;
    H = ph * 96.f / dpi;
    check(swap->ResizeBuffers(0, pw, ph, DXGI_FORMAT_UNKNOWN,
                              DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT),
          "Resize graphics buffers");
    ComPtr<IDXGISurface> s;
    check(swap->GetBuffer(0, IID_PPV_ARGS(&s)), "Get graphics buffer");
    auto props = D2D1::BitmapProperties1(
        D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
        D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_IGNORE), dpi, dpi);
    check(dc->CreateBitmapFromDxgiSurface(s.Get(), &props, &target), "Create window surface");
    props.bitmapOptions = D2D1_BITMAP_OPTIONS_TARGET;
    check(dc->CreateBitmap(D2D1::SizeU(pw, ph), nullptr, 0, &props, &scene), "Create backdrop surface");
    // The glass only needs a heavily blurred, low-frequency backdrop. Rendering the
    // blur at half resolution cuts its cost to a quarter and is visually identical.
    UINT sw = std::max(1u, UINT(pw * BlurScale)), sh = std::max(1u, UINT(ph * BlurScale));
    auto smallProps = D2D1::BitmapProperties1(
        D2D1_BITMAP_OPTIONS_TARGET, D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_IGNORE),
        dpi, dpi);
    check(dc->CreateBitmap(D2D1::SizeU(sw, sh), nullptr, 0, &smallProps, &blurInput),
          "Create blur source");
    check(dc->CreateBitmap(D2D1::SizeU(sw, sh), nullptr, 0, &smallProps, &blurredScene),
          "Create cached glass surface");
    sceneDirty = true;
    dc->SetDpi(dpi, dpi);
    blur->SetInput(0, blurInput.Get());
    blur->SetValue(D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION, 16.f * dpi / 96 * BlurScale);
    if (saturate)
        saturate->SetInputEffect(0, blur.Get());
    backBufferSync = 2;
    dc->SetTarget(target.Get());
}
void App::dropGraphics() {
    if (frameReady) {
        CloseHandle(frameReady);
        frameReady = nullptr;
    }
    if (dc)
        dc->SetTarget(nullptr);
    views.clear();
    tiles.clear();
    imageBitmap.Reset();
    iconBitmap.Reset();
    scene.Reset();
    target.Reset();
    saturate.Reset();
    blur.Reset();
    ink.Reset();
    dc.Reset();
    d2device.Reset();
    d2factory.Reset();
    swap.Reset();
    d3d.Reset();
    dw.Reset();
    textFormats.clear();
    iconPaths.clear();
    iconFillPaths.clear();
    roundStroke.Reset();
    checkerBrush.Reset();
    blurredScene.Reset();
    blurInput.Reset();
    dockBuffer.Reset();
    dockBufferKey = 0;
    panelShapes.clear();
    shineStops.Reset();
    edgeStops.Reset();
    pointerStops.Reset();
    shineBrush.Reset();
    edgeBrush.Reset();
    pointerBrush.Reset();
    glassTheme = -1;
    luma.clear();
}
ComPtr<ID2D1Bitmap1> App::bitmap(const Image &i) {
    ComPtr<ID2D1Bitmap1> b;
    bitmapUploads++;
    if (!dc || i.empty())
        return b;
    auto props =
        D2D1::BitmapProperties1(D2D1_BITMAP_OPTIONS_NONE,
                                D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED));
    check(dc->CreateBitmap(D2D1::SizeU(i.w, i.h), i.pixels.data(), i.w * 4, &props, &b), "Upload image");
    return b;
}
void App::fill(DRect r, unsigned color, float alpha, float radius) {
    ink->SetColor(C(color, alpha));
    if (radius)
        dc->FillRoundedRectangle(D2D1::RoundedRect(r, radius, radius), ink.Get());
    else
        dc->FillRectangle(r, ink.Get());
}
void App::outline(DRect r, unsigned color, float alpha, float stroke, float radius) {
    ink->SetColor(C(color, alpha));
    if (radius)
        dc->DrawRoundedRectangle(D2D1::RoundedRect(r, radius, radius), ink.Get(), stroke);
    else
        dc->DrawRectangle(r, ink.Get(), stroke);
}
void App::softShadow(DRect r, float radius, float alpha, float dy, float maxSpread, float peakAlpha,
                     int steps, unsigned color) {
    float a = std::clamp(alpha, 0.f, 1.f);
    if (a <= .004f || peakAlpha <= .001f || steps < 1 || width(r) < 1 || height(r) < 1)
        return;
    float p = std::clamp(peakAlpha * a, 0.f, .92f);
    auto curve = [](float u) {
        float m = std::clamp(1.f - u, 0.f, 1.f);
        return m * m * std::exp(-1.6f * u * u);
    };
    float prevCum = 0.f;
    for (int i = steps; i >= 1; i--) {
        float uOut = float(i) / float(steps);
        float uIn = float(i - 1) / float(steps);
        float targetCum = p * curve(uIn);
        if (targetCum <= prevCum + 1e-5f)
            continue;
        float stepA = (targetCum - prevCum) / std::max(.001f, 1.f - prevCum);
        prevCum = targetCum;
        float sp = maxSpread * uOut;
        DRect sr = R(r.left - sp, r.top + dy - sp, width(r) + sp * 2.f, height(r) + sp * 2.f);
        fill(sr, color, stepA, radius + sp);
    }
}
void App::line(float x, float y, float xx, float yy, unsigned color, float alpha, float stroke) {
    ink->SetColor(C(color, alpha));
    dc->DrawLine(D2D1::Point2F(x, y), D2D1::Point2F(xx, yy), ink.Get(), stroke);
}
void App::lineRound(float x, float y, float xx, float yy, unsigned color, float alpha, float stroke) {
    ink->SetColor(C(color, alpha));
    dc->DrawLine(D2D1::Point2F(x, y), D2D1::Point2F(xx, yy), ink.Get(), stroke, roundStroke.Get());
}
IDWriteTextFormat *App::ensureTextFormat(float size, bool bold, bool center, bool right) {
    int key = int(size * 10) * 16 + (bold ? 4 : 0) + (center ? 1 : right ? 2 : 0);
    auto &fmt = textFormats[key];
    if (!fmt) {
        check(dw->CreateTextFormat(L"Microsoft YaHei UI", nullptr,
                                   bold ? DWRITE_FONT_WEIGHT_MEDIUM : DWRITE_FONT_WEIGHT_NORMAL,
                                   DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, L"zh-CN",
                                   &fmt),
              "Create text format");
        fmt->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        fmt->SetTextAlignment(center  ? DWRITE_TEXT_ALIGNMENT_CENTER
                              : right ? DWRITE_TEXT_ALIGNMENT_TRAILING
                                      : DWRITE_TEXT_ALIGNMENT_LEADING);
        fmt->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        DWRITE_TRIMMING trim = {DWRITE_TRIMMING_GRANULARITY_CHARACTER, 0, 0};
        ComPtr<IDWriteInlineObject> ellipsis;
        dw->CreateEllipsisTrimmingSign(fmt.Get(), &ellipsis);
        fmt->SetTrimming(&trim, ellipsis.Get());
    }
    return fmt.Get();
}
float App::measureText(const std::wstring &s, float size, bool bold) {
    if (s.empty() || !dw)
        return 0.f;
    auto *fmt = ensureTextFormat(size, bold, false, false);
    if (!fmt)
        return float(s.size()) * size * 0.65f;
    ComPtr<IDWriteTextLayout> layout;
    if (FAILED(dw->CreateTextLayout(s.c_str(), UINT(s.size()), fmt, 2000.f, 64.f, &layout)))
        return float(s.size()) * size * 0.65f;
    DWRITE_TEXT_METRICS metrics = {};
    if (FAILED(layout->GetMetrics(&metrics)))
        return float(s.size()) * size * 0.65f;
    return metrics.widthIncludingTrailingWhitespace;
}
void App::text(const std::wstring &s, DRect r, float size, unsigned color, bool bold, bool center,
               bool right, float alpha) {
    auto *fmt = ensureTextFormat(size, bold, center, right);
    ink->SetColor(C(color ? color : fg(), alpha));
    dc->DrawText(s.c_str(), UINT(s.size()), fmt, r, ink.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
}
// One consistent, smooth anti-aliased Bezier/Arc vector icon family.
void App::glyph(wchar_t c, DRect r, float size, unsigned color, float alpha) {
    auto &path = iconPaths[c];
    auto &fillPath = iconFillPaths[c];
    if (!path) {
        check(d2factory->CreatePathGeometry(&path), "Create icon path");
        ComPtr<ID2D1GeometrySink> sink;
        path->Open(&sink);
        ComPtr<ID2D1GeometrySink> fillSink;
        auto ensureFill = [&]() {
            if (!fillPath) {
                check(d2factory->CreatePathGeometry(&fillPath), "Create icon fill path");
                fillPath->Open(&fillSink);
            }
        };
        auto poly = [&](std::initializer_list<Point> pts, bool closed = false) {
            auto it = pts.begin();
            sink->BeginFigure(D2D1::Point2F(it->x, it->y), D2D1_FIGURE_BEGIN_HOLLOW);
            for (++it; it != pts.end(); ++it)
                sink->AddLine(D2D1::Point2F(it->x, it->y));
            sink->EndFigure(closed ? D2D1_FIGURE_END_CLOSED : D2D1_FIGURE_END_OPEN);
        };
        auto circle = [&](ID2D1GeometrySink *targetSink, float x, float y, float radius, bool filled) {
            float k = radius * .55228475f;
            targetSink->BeginFigure(D2D1::Point2F(x + radius, y),
                                    filled ? D2D1_FIGURE_BEGIN_FILLED : D2D1_FIGURE_BEGIN_HOLLOW);
            targetSink->AddBezier(D2D1::BezierSegment({x + radius, y + k}, {x + k, y + radius}, {x, y + radius}));
            targetSink->AddBezier(D2D1::BezierSegment({x - k, y + radius}, {x - radius, y + k}, {x - radius, y}));
            targetSink->AddBezier(D2D1::BezierSegment({x - radius, y - k}, {x - k, y - radius}, {x, y - radius}));
            targetSink->AddBezier(D2D1::BezierSegment({x + k, y - radius}, {x + radius, y - k}, {x + radius, y}));
            targetSink->EndFigure(D2D1_FIGURE_END_CLOSED);
        };
        auto rrect = [&](float x, float y, float w, float h, float rad) {
            float rr = std::min({rad, w * .5f, h * .5f});
            sink->BeginFigure(D2D1::Point2F(x + rr, y), D2D1_FIGURE_BEGIN_HOLLOW);
            sink->AddLine(D2D1::Point2F(x + w - rr, y));
            sink->AddArc(D2D1::ArcSegment({x + w, y + rr}, {rr, rr}, 0, D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                          D2D1_ARC_SIZE_SMALL));
            sink->AddLine(D2D1::Point2F(x + w, y + h - rr));
            sink->AddArc(D2D1::ArcSegment({x + w - rr, y + h}, {rr, rr}, 0, D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                          D2D1_ARC_SIZE_SMALL));
            sink->AddLine(D2D1::Point2F(x + rr, y + h));
            sink->AddArc(D2D1::ArcSegment({x, y + h - rr}, {rr, rr}, 0, D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                          D2D1_ARC_SIZE_SMALL));
            sink->AddLine(D2D1::Point2F(x, y + rr));
            sink->AddArc(D2D1::ArcSegment({x + rr, y}, {rr, rr}, 0, D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                          D2D1_ARC_SIZE_SMALL));
            sink->EndFigure(D2D1_FIGURE_END_CLOSED);
        };
        switch (c) {
        case 0xe76b: // Left chevron
            poly({{14.5f, 5.5f}, {8.5f, 12.f}, {14.5f, 18.5f}});
            break;
        case 0xe76c: // Right chevron
            poly({{9.5f, 5.5f}, {15.5f, 12.f}, {9.5f, 18.5f}});
            break;
        case 0xe8b7: // Folder
            sink->BeginFigure({5.f, 5.5f}, D2D1_FIGURE_BEGIN_HOLLOW);
            sink->AddLine({9.4f, 5.5f});
            sink->AddLine({11.9f, 8.f});
            sink->AddLine({19.f, 8.f});
            sink->AddArc(D2D1::ArcSegment({21.f, 10.f}, {2.f, 2.f}, 0, D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                          D2D1_ARC_SIZE_SMALL));
            sink->AddLine({21.f, 17.f});
            sink->AddArc(D2D1::ArcSegment({19.f, 19.f}, {2.f, 2.f}, 0, D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                          D2D1_ARC_SIZE_SMALL));
            sink->AddLine({5.f, 19.f});
            sink->AddArc(D2D1::ArcSegment({3.f, 17.f}, {2.f, 2.f}, 0, D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                          D2D1_ARC_SIZE_SMALL));
            sink->AddLine({3.f, 7.5f});
            sink->AddArc(D2D1::ArcSegment({5.f, 5.5f}, {2.f, 2.f}, 0, D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                          D2D1_ARC_SIZE_SMALL));
            sink->EndFigure(D2D1_FIGURE_END_CLOSED);
            poly({{3.f, 10.4f}, {21.f, 10.4f}});
            break;
        case 0xe898: // Export / Share
            sink->BeginFigure({5.f, 13.5f}, D2D1_FIGURE_BEGIN_HOLLOW);
            sink->AddLine({5.f, 17.5f});
            sink->AddArc(D2D1::ArcSegment({7.f, 19.5f}, {2.f, 2.f}, 0,
                                          D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE, D2D1_ARC_SIZE_SMALL));
            sink->AddLine({17.f, 19.5f});
            sink->AddArc(D2D1::ArcSegment({19.f, 17.5f}, {2.f, 2.f}, 0,
                                          D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE, D2D1_ARC_SIZE_SMALL));
            sink->AddLine({19.f, 13.5f});
            sink->EndFigure(D2D1_FIGURE_END_OPEN);
            poly({{12.f, 14.8f}, {12.f, 4.5f}});
            poly({{8.f, 8.5f}, {12.f, 4.5f}, {16.f, 8.5f}});
            break;
        case 0xe7a7: // Undo (smooth U-turn)
            poly({{8.5f, 5.5f}, {4.5f, 9.5f}, {8.5f, 13.5f}});
            sink->BeginFigure({4.5f, 9.5f}, D2D1_FIGURE_BEGIN_HOLLOW);
            sink->AddLine({14.8f, 9.5f});
            sink->AddArc(D2D1::ArcSegment({14.8f, 17.9f}, {4.2f, 4.2f}, 0, D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                          D2D1_ARC_SIZE_SMALL));
            sink->AddLine({8.2f, 17.9f});
            sink->EndFigure(D2D1_FIGURE_END_OPEN);
            break;
        case 0xe7a6: // Redo (exact mirror)
            poly({{15.5f, 5.5f}, {19.5f, 9.5f}, {15.5f, 13.5f}});
            sink->BeginFigure({19.5f, 9.5f}, D2D1_FIGURE_BEGIN_HOLLOW);
            sink->AddLine({9.2f, 9.5f});
            sink->AddArc(D2D1::ArcSegment({9.2f, 17.9f}, {4.2f, 4.2f}, 0,
                                          D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE, D2D1_ARC_SIZE_SMALL));
            sink->AddLine({15.8f, 17.9f});
            sink->EndFigure(D2D1_FIGURE_END_OPEN);
            break;
        case 0xe777: // Clear (smooth circular counterclockwise arrow)
            poly({{4.8f, 4.6f}, {5.48f, 8.96f}, {9.8f, 8.6f}});
            sink->BeginFigure({5.48f, 8.96f}, D2D1_FIGURE_BEGIN_HOLLOW);
            sink->AddArc(D2D1::ArcSegment({7.47f, 17.59f}, {7.2f, 7.2f}, 0, D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                          D2D1_ARC_SIZE_LARGE));
            sink->EndFigure(D2D1_FIGURE_END_OPEN);
            break;
        case 0xe7ad: // Rotate 90° clockwise
            poly({{19.2f, 4.6f}, {18.52f, 8.96f}, {14.2f, 8.6f}});
            sink->BeginFigure({18.52f, 8.96f}, D2D1_FIGURE_BEGIN_HOLLOW);
            sink->AddArc(D2D1::ArcSegment({16.53f, 17.59f}, {7.2f, 7.2f}, 0,
                                          D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE, D2D1_ARC_SIZE_LARGE));
            sink->EndFigure(D2D1_FIGURE_END_OPEN);
            break;
        case 0xe7a8: // Crop
            poly({{7.f, 3.5f}, {7.f, 17.f}, {20.5f, 17.f}});
            poly({{3.5f, 7.f}, {17.f, 7.f}, {17.f, 20.5f}});
            break;
        case 0xe890: // Eye (smooth symmetric Bezier almond)
            sink->BeginFigure({2.5f, 12.f}, D2D1_FIGURE_BEGIN_HOLLOW);
            sink->AddBezier(D2D1::BezierSegment({6.8f, 5.2f}, {17.2f, 5.2f}, {21.5f, 12.f}));
            sink->AddBezier(D2D1::BezierSegment({17.2f, 18.8f}, {6.8f, 18.8f}, {2.5f, 12.f}));
            sink->EndFigure(D2D1_FIGURE_END_CLOSED);
            circle(sink.Get(), 12.f, 12.f, 3.1f, false);
            break;
        case 0xe706: // Sun (light theme)
            circle(sink.Get(), 12.f, 12.f, 4.1f, false);
            for (int i = 0; i < 8; i++) {
                float a = i * 3.14159265f / 4.f;
                poly({{12.f + 7.0f * std::cos(a), 12.f + 7.0f * std::sin(a)},
                      {12.f + 9.6f * std::cos(a), 12.f + 9.6f * std::sin(a)}});
            }
            break;
        case 0xe708: // Moon (dark theme: exact dual-circular-arc crescent)
            sink->BeginFigure({19.733f, 13.021f}, D2D1_FIGURE_BEGIN_HOLLOW);
            sink->AddArc(D2D1::ArcSegment({10.979f, 4.267f}, {7.8f, 7.8f}, 0, D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                          D2D1_ARC_SIZE_LARGE));
            sink->AddArc(D2D1::ArcSegment({19.733f, 13.021f}, {6.2f, 6.2f}, 0,
                                          D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE, D2D1_ARC_SIZE_SMALL));
            sink->EndFigure(D2D1_FIGURE_END_CLOSED);
            break;
        case 0xe709: // System appearance (circle.lefthalf.filled)
            circle(sink.Get(), 12.f, 12.f, 7.8f, false);
            ensureFill();
            fillSink->BeginFigure({12.f, 4.2f}, D2D1_FIGURE_BEGIN_FILLED);
            fillSink->AddArc(D2D1::ArcSegment({12.f, 19.8f}, {7.8f, 7.8f}, 0,
                                              D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE, D2D1_ARC_SIZE_SMALL));
            fillSink->EndFigure(D2D1_FIGURE_END_CLOSED);
            break;
        case 0xe712:
            ensureFill();
            circle(fillSink.Get(), 5.5f, 12.f, 1.35f, true);
            circle(fillSink.Get(), 12.f, 12.f, 1.35f, true);
            circle(fillSink.Get(), 18.5f, 12.f, 1.35f, true);
            break;
        case 0xe921: // Minimize
            poly({{6.f, 12.f}, {18.f, 12.f}});
            break;
        case 0xe922: // Maximize
            rrect(5.5f, 5.5f, 13.f, 13.f, 2.f);
            break;
        case 0xe923: // Restore
            rrect(5.f, 8.5f, 10.5f, 10.5f, 1.8f);
            sink->BeginFigure({8.5f, 8.5f}, D2D1_FIGURE_BEGIN_HOLLOW);
            sink->AddLine({8.5f, 7.f});
            sink->AddArc(D2D1::ArcSegment({10.3f, 5.2f}, {1.8f, 1.8f}, 0, D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                          D2D1_ARC_SIZE_SMALL));
            sink->AddLine({17.2f, 5.2f});
            sink->AddArc(D2D1::ArcSegment({19.f, 7.f}, {1.8f, 1.8f}, 0, D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                          D2D1_ARC_SIZE_SMALL));
            sink->AddLine({19.f, 13.7f});
            sink->AddArc(D2D1::ArcSegment({17.2f, 15.5f}, {1.8f, 1.8f}, 0, D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                          D2D1_ARC_SIZE_SMALL));
            sink->AddLine({15.5f, 15.5f});
            sink->EndFigure(D2D1_FIGURE_END_OPEN);
            break;
        case 0xe8bb: // Close
            poly({{6.2f, 6.2f}, {17.8f, 17.8f}});
            poly({{17.8f, 6.2f}, {6.2f, 17.8f}});
            break;
        case 0xe713: { // Gear
            circle(sink.Get(), 12.f, 12.f, 3.2f, false);
            for (int i = 0; i < 8; i++) {
                float a0 = i * 3.14159265f / 4.f;
                float a1 = a0 - .19f, a2 = a0 + .19f;
                float aNext = a0 + 3.14159265f / 4.f - .24f;
                Point t1 = {12.f + 9.2f * std::cos(a1), 12.f + 9.2f * std::sin(a1)};
                Point t2 = {12.f + 9.2f * std::cos(a2), 12.f + 9.2f * std::sin(a2)};
                Point b1 = {12.f + 7.1f * std::cos(a2 + .08f), 12.f + 7.1f * std::sin(a2 + .08f)};
                Point b2 = {12.f + 7.1f * std::cos(aNext), 12.f + 7.1f * std::sin(aNext)};
                if (i == 0)
                    sink->BeginFigure({t1.x, t1.y}, D2D1_FIGURE_BEGIN_HOLLOW);
                else
                    sink->AddLine({t1.x, t1.y});
                sink->AddArc(D2D1::ArcSegment({t2.x, t2.y}, {9.2f, 9.2f}, 0, D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                              D2D1_ARC_SIZE_SMALL));
                sink->AddLine({b1.x, b1.y});
                sink->AddArc(D2D1::ArcSegment({b2.x, b2.y}, {7.1f, 7.1f}, 0, D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                              D2D1_ARC_SIZE_SMALL));
            }
            sink->EndFigure(D2D1_FIGURE_END_CLOSED);
            break;
        }
        case 0xe897: // Help
            circle(sink.Get(), 12.f, 12.f, 8.5f, false);
            sink->BeginFigure({9.2f, 9.3f}, D2D1_FIGURE_BEGIN_HOLLOW);
            sink->AddBezier(D2D1::BezierSegment({9.2f, 6.4f}, {14.8f, 6.4f}, {14.8f, 9.2f}));
            sink->AddBezier(D2D1::BezierSegment({14.8f, 11.4f}, {12.f, 11.6f}, {12.f, 13.8f}));
            sink->EndFigure(D2D1_FIGURE_END_OPEN);
            ensureFill();
            circle(fillSink.Get(), 12.f, 16.9f, 1.0f, true);
            break;
        case 0xe790: // Brush / Pencil
            sink->BeginFigure({9.2f, 13.2f}, D2D1_FIGURE_BEGIN_HOLLOW);
            sink->AddLine({17.6f, 4.8f});
            sink->AddArc(D2D1::ArcSegment({19.8f, 7.f}, {1.55f, 1.55f}, 0, D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                          D2D1_ARC_SIZE_SMALL));
            sink->AddLine({11.4f, 15.4f});
            sink->EndFigure(D2D1_FIGURE_END_CLOSED);
            sink->BeginFigure({9.2f, 13.2f}, D2D1_FIGURE_BEGIN_HOLLOW);
            sink->AddBezier(D2D1::BezierSegment({6.2f, 13.4f}, {5.2f, 16.2f}, {4.2f, 19.8f}));
            sink->AddBezier(D2D1::BezierSegment({7.8f, 18.8f}, {10.6f, 17.8f}, {11.4f, 15.4f}));
            sink->EndFigure(D2D1_FIGURE_END_OPEN);
            break;
        case 0xe7c1: // Photo
            rrect(4.f, 5.f, 16.f, 14.f, 2.4f);
            poly({{5.2f, 16.8f}, {9.4f, 12.4f}, {12.6f, 15.4f}, {15.6f, 12.6f}, {18.8f, 16.6f}});
            circle(sink.Get(), 15.4f, 9.2f, 1.15f, false);
            break;
        case 0xe7c2: // Photo Stack (photo.stack)
            rrect(4.5f, 7.5f, 12.5f, 12.5f, 2.2f);
            sink->BeginFigure({7.5f, 7.5f}, D2D1_FIGURE_BEGIN_HOLLOW);
            sink->AddLine({7.5f, 6.2f});
            sink->AddArc(D2D1::ArcSegment({9.7f, 4.f}, {2.2f, 2.2f}, 0, D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                          D2D1_ARC_SIZE_SMALL));
            sink->AddLine({17.8f, 4.f});
            sink->AddArc(D2D1::ArcSegment({20.f, 6.2f}, {2.2f, 2.2f}, 0, D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                          D2D1_ARC_SIZE_SMALL));
            sink->AddLine({20.f, 14.3f});
            sink->AddArc(D2D1::ArcSegment({17.8f, 16.5f}, {2.2f, 2.2f}, 0, D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                          D2D1_ARC_SIZE_SMALL));
            sink->AddLine({17.f, 16.5f});
            sink->EndFigure(D2D1_FIGURE_END_OPEN);
            break;
        case 0xe91b: // Box select (rectangle.dashed)
            poly({{3.8f, 8.2f}, {3.8f, 6.f}});
            sink->BeginFigure({3.8f, 6.f}, D2D1_FIGURE_BEGIN_HOLLOW);
            sink->AddArc(D2D1::ArcSegment({6.f, 3.8f}, {2.2f, 2.2f}, 0, D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                          D2D1_ARC_SIZE_SMALL));
            sink->AddLine({8.2f, 3.8f});
            sink->EndFigure(D2D1_FIGURE_END_OPEN);
            sink->BeginFigure({15.8f, 3.8f}, D2D1_FIGURE_BEGIN_HOLLOW);
            sink->AddLine({18.f, 3.8f});
            sink->AddArc(D2D1::ArcSegment({20.2f, 6.f}, {2.2f, 2.2f}, 0, D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                          D2D1_ARC_SIZE_SMALL));
            sink->AddLine({20.2f, 8.2f});
            sink->EndFigure(D2D1_FIGURE_END_OPEN);
            sink->BeginFigure({20.2f, 15.8f}, D2D1_FIGURE_BEGIN_HOLLOW);
            sink->AddLine({20.2f, 18.f});
            sink->AddArc(D2D1::ArcSegment({18.f, 20.2f}, {2.2f, 2.2f}, 0, D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                          D2D1_ARC_SIZE_SMALL));
            sink->AddLine({15.8f, 20.2f});
            sink->EndFigure(D2D1_FIGURE_END_OPEN);
            sink->BeginFigure({8.2f, 20.2f}, D2D1_FIGURE_BEGIN_HOLLOW);
            sink->AddLine({6.f, 20.2f});
            sink->AddArc(D2D1::ArcSegment({3.8f, 18.f}, {2.2f, 2.2f}, 0, D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                          D2D1_ARC_SIZE_SMALL));
            sink->AddLine({3.8f, 15.8f});
            sink->EndFigure(D2D1_FIGURE_END_OPEN);
            poly({{10.6f, 3.8f}, {13.4f, 3.8f}});
            poly({{20.2f, 10.6f}, {20.2f, 13.4f}});
            poly({{10.6f, 20.2f}, {13.4f, 20.2f}});
            poly({{3.8f, 10.6f}, {3.8f, 13.4f}});
            break;
        case 0xe75c: // Eraser
            sink->BeginFigure({4.6f, 13.4f}, D2D1_FIGURE_BEGIN_HOLLOW);
            sink->AddLine({12.6f, 5.4f});
            sink->AddArc(D2D1::ArcSegment({15.2f, 5.4f}, {1.8f, 1.8f}, 0, D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                          D2D1_ARC_SIZE_SMALL));
            sink->AddLine({19.2f, 9.4f});
            sink->AddArc(D2D1::ArcSegment({19.2f, 12.f}, {1.8f, 1.8f}, 0, D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                          D2D1_ARC_SIZE_SMALL));
            sink->AddLine({11.8f, 19.4f});
            sink->AddLine({8.2f, 19.4f});
            sink->AddLine({4.6f, 15.8f});
            sink->AddArc(D2D1::ArcSegment({4.6f, 13.4f}, {1.7f, 1.7f}, 0, D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                          D2D1_ARC_SIZE_SMALL));
            sink->EndFigure(D2D1_FIGURE_END_CLOSED);
            poly({{8.4f, 9.6f}, {14.6f, 15.8f}});
            poly({{11.6f, 19.4f}, {20.4f, 19.4f}});
            break;
        case 0xe738:
            poly({{5.5f, 12.f}, {18.5f, 12.f}});
            break;
        case 0xe710:
            poly({{5.5f, 12.f}, {18.5f, 12.f}});
            poly({{12.f, 5.5f}, {12.f, 18.5f}});
            break;
        case 0xe77f: // Clipboard
            sink->BeginFigure({8.8f, 5.5f}, D2D1_FIGURE_BEGIN_HOLLOW);
            sink->AddLine({7.f, 5.5f});
            sink->AddArc(D2D1::ArcSegment({5.f, 7.5f}, {2.f, 2.f}, 0,
                                          D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE, D2D1_ARC_SIZE_SMALL));
            sink->AddLine({5.f, 18.5f});
            sink->AddArc(D2D1::ArcSegment({7.f, 20.5f}, {2.f, 2.f}, 0,
                                          D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE, D2D1_ARC_SIZE_SMALL));
            sink->AddLine({17.f, 20.5f});
            sink->AddArc(D2D1::ArcSegment({19.f, 18.5f}, {2.f, 2.f}, 0,
                                          D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE, D2D1_ARC_SIZE_SMALL));
            sink->AddLine({19.f, 7.5f});
            sink->AddArc(D2D1::ArcSegment({17.f, 5.5f}, {2.f, 2.f}, 0,
                                          D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE, D2D1_ARC_SIZE_SMALL));
            sink->AddLine({15.2f, 5.5f});
            sink->EndFigure(D2D1_FIGURE_END_OPEN);
            rrect(8.6f, 3.3f, 6.8f, 4.f, 1.4f);
            poly({{8.8f, 11.6f}, {15.2f, 11.6f}});
            poly({{8.8f, 15.f}, {13.4f, 15.f}});
            break;
        case 0xe74d: // Trash
            poly({{4.8f, 7.f}, {19.2f, 7.f}});
            sink->BeginFigure({9.2f, 7.f}, D2D1_FIGURE_BEGIN_HOLLOW);
            sink->AddLine({9.2f, 5.4f});
            sink->AddArc(D2D1::ArcSegment({10.6f, 4.f}, {1.4f, 1.4f}, 0, D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                          D2D1_ARC_SIZE_SMALL));
            sink->AddLine({13.4f, 4.f});
            sink->AddArc(D2D1::ArcSegment({14.8f, 5.4f}, {1.4f, 1.4f}, 0, D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                          D2D1_ARC_SIZE_SMALL));
            sink->AddLine({14.8f, 7.f});
            sink->EndFigure(D2D1_FIGURE_END_OPEN);
            sink->BeginFigure({6.8f, 7.f}, D2D1_FIGURE_BEGIN_HOLLOW);
            sink->AddLine({7.6f, 18.4f});
            sink->AddArc(D2D1::ArcSegment({9.6f, 20.2f}, {2.f, 2.f}, 0,
                                          D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE, D2D1_ARC_SIZE_SMALL));
            sink->AddLine({14.4f, 20.2f});
            sink->AddArc(D2D1::ArcSegment({16.4f, 18.4f}, {2.f, 2.f}, 0,
                                          D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE, D2D1_ARC_SIZE_SMALL));
            sink->AddLine({17.2f, 7.f});
            sink->EndFigure(D2D1_FIGURE_END_OPEN);
            poly({{10.4f, 10.6f}, {10.6f, 16.6f}});
            poly({{13.6f, 10.6f}, {13.4f, 16.6f}});
            break;
        default:
            circle(sink.Get(), 12.f, 12.f, 7.f, false);
            break;
        }
        sink->Close();
        if (fillSink)
            fillSink->Close();
    }
    float tx = snapPx((r.left + r.right - size) * .5f);
    float ty = snapPx((r.top + r.bottom - size) * .5f);
    auto m = D2D1::Matrix3x2F::Scale(size / 24.f, size / 24.f) * D2D1::Matrix3x2F::Translation(tx, ty);
    D2D1_MATRIX_3X2_F old;
    dc->GetTransform(&old);
    dc->SetTransform(m * old);
    ink->SetColor(C(color ? color : fg(), alpha));
    float strokeW = std::clamp(1.18f + size * .028f, 1.45f, 1.80f) * (24.f / std::max(1.f, size));
    if (fillPath)
        dc->FillGeometry(fillPath.Get(), ink.Get());
    dc->DrawGeometry(path.Get(), ink.Get(), strokeW, roundStroke.Get());
    dc->SetTransform(old);
}
void App::drawImage(ID2D1Bitmap1 *b, DRect r, float opacity, bool fast) {
    if (b)
        dc->DrawBitmap(b, r, opacity,
                       fast ? D2D1_INTERPOLATION_MODE_LINEAR : D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC);
}
ComPtr<ID2D1RoundedRectangleGeometry> App::panelShape(DRect r, float radius) {
    uint64_t key = 1469598103934665603ull;
    auto mix = [&](int64_t v) {
        key ^= uint64_t(v);
        key *= 1099511628211ull;
    };
    mix(int64_t(std::lround(r.left * 16.f)));
    mix(int64_t(std::lround(r.top * 16.f)));
    mix(int64_t(std::lround(width(r) * 16.f)));
    mix(int64_t(std::lround(height(r) * 16.f)));
    mix(int64_t(std::lround(radius * 16.f)));
    auto found = panelShapes.find(key);
    if (found != panelShapes.end())
        return found->second;
    // Bounded cache: this only churns while the dock is morphing, which is a few dozen frames.
    if (panelShapes.size() > 1024)
        panelShapes.clear();
    ComPtr<ID2D1RoundedRectangleGeometry> shape;
    check(d2factory->CreateRoundedRectangleGeometry(D2D1::RoundedRect(r, radius, radius),
                                                    shape.GetAddressOf()),
          "Create glass shape");
    panelShapes.emplace(key, shape);
    return shape;
}
// Coarse luminance map of the canvas built when the scene changes. The glass uses it to
// decide how much veil it needs, so panels stay legible without becoming opaque bars.
void App::buildLuma() {
    lumaCols = 24;
    lumaRows = 18;
    float bg = dark ? .07f : .91f;
    luma.assign(size_t(lumaCols) * lumaRows, bg);
    if (!preview || preview->empty())
        return;
    for (int row = 0; row < lumaRows; row++)
        for (int col = 0; col < lumaCols; col++) {
            float sum = 0;
            for (int sy = 0; sy < 3; sy++)
                for (int sx = 0; sx < 3; sx++) {
                    float x = (col + (sx + .5f) / 3.f) / lumaCols * W;
                    float y = (row + (sy + .5f) / 3.f) / lumaRows * H;
                    float u = (x - imageRect.left) / std::max(1.f, width(imageRect));
                    float v = (y - imageRect.top) / std::max(1.f, height(imageRect));
                    float value = bg;
                    if (u >= 0 && u < 1 && v >= 0 && v < 1) {
                        int px = std::clamp(int(u * preview->w), 0, preview->w - 1);
                        int py = std::clamp(int(v * preview->h), 0, preview->h - 1);
                        uint32_t p = preview->pixels[size_t(py) * preview->w + px];
                        float alpha = ((p >> 24) & 255) / 255.f;
                        if (alpha > .002f) {
                            float b = ((p & 255) / 255.f) / alpha, g = (((p >> 8) & 255) / 255.f) / alpha,
                                  r = (((p >> 16) & 255) / 255.f) / alpha;
                            value = .2126f * std::min(1.f, r) + .7152f * std::min(1.f, g) +
                                    .0722f * std::min(1.f, b);
                        }
                        value = value * alpha + bg * (1 - alpha);
                    }
                    sum += value;
                }
            luma[size_t(row) * lumaCols + col] = sum / 9.f;
        }
}
float App::backdropLuma(DRect r) {
    if (luma.empty() || lumaCols <= 0 || lumaRows <= 0)
        return dark ? .1f : .9f;
    float fx0 = std::clamp(r.left / std::max(1.f, W), 0.f, .999f) * lumaCols;
    float fx1 = std::clamp(r.right / std::max(1.f, W), 0.f, .999f) * lumaCols;
    float fy0 = std::clamp(r.top / std::max(1.f, H), 0.f, .999f) * lumaRows;
    float fy1 = std::clamp(r.bottom / std::max(1.f, H), 0.f, .999f) * lumaRows;
    int x0 = int(fx0), x1 = std::max(x0, int(fx1)), y0 = int(fy0), y1 = std::max(y0, int(fy1));
    float sum = 0, weight = 0;
    for (int y = y0; y <= std::min(y1, lumaRows - 1); y++)
        for (int x = x0; x <= std::min(x1, lumaCols - 1); x++) {
            float overlapX = std::min(fx1, float(x + 1)) - std::max(fx0, float(x));
            float overlapY = std::min(fy1, float(y + 1)) - std::max(fy0, float(y));
            float wgt = std::max(0.f, overlapX) * std::max(0.f, overlapY);
            sum += luma[size_t(y) * lumaCols + x] * wgt;
            weight += wgt;
        }
    return weight > .0001f ? sum / weight : (dark ? .1f : .9f);
}
// Floating glass: a slightly magnified sample of the blurred backdrop, an adaptive veil that
// keeps glyph contrast, a top sheen, a soft bottom shade and a hairline lit edge. This keeps
// the material transparent enough to read the photo through it without losing the text.
// Floating glass: optically refracted vibrant blurred backdrop, adaptive translucent tint,
// convex top specular sheen, and luminous hairline rim cleanly separated from the canvas.
void App::glassMaterial(DRect r, float radius, float alpha, D2D1_POINT_2F offset) {
    float a = std::clamp(alpha, 0.f, 1.f);
    if (a <= .004f || width(r) < 2 || height(r) < 2)
        return;
    DRect s = R(r.left + offset.x, r.top + offset.y, width(r), height(r));
    if (offset.x == 0.f && offset.y == 0.f && dockSettled)
        s = snapRect(s);
    int themeTag = dark ? 1 : 0;
    if (glassTheme != themeTag) {
        glassTheme = themeTag;
        shineStops.Reset();
        shineBrush.Reset();
        edgeStops.Reset();
        edgeBrush.Reset();
        pointerStops.Reset();
        pointerBrush.Reset();
    }
    if (!edgeBrush) {
        if (dark) {
            D2D1_GRADIENT_STOP stops[3] = {
                {0.f, C(0xffffff, .34f)},
                {.48f, C(0xffffff, .13f)},
                {1.f, C(0xffffff, .08f)}};
            check(dc->CreateGradientStopCollection(stops, 3, &edgeStops), "Create glass edge stops");
        } else {
            // Keep RGB constant white (0xffffff) across all stops so Direct2D straight-alpha
            // gradient interpolation never creates dark-grey side arcs on circles or pill endcaps.
            D2D1_GRADIENT_STOP stops[4] = {
                {0.f, C(0xffffff, .92f)},
                {.38f, C(0xffffff, .20f)},
                {.72f, C(0xffffff, 0.f)},
                {1.f, C(0xffffff, .28f)}};
            check(dc->CreateGradientStopCollection(stops, 4, &edgeStops), "Create glass edge stops");
        }
        check(dc->CreateLinearGradientBrush(D2D1::LinearGradientBrushProperties({0, 0}, {0, 1}),
                                            edgeStops.Get(), &edgeBrush),
              "Create glass edge brush");
    }
    if (!shineBrush) {
        D2D1_GRADIENT_STOP stops[4] = {
            {0.f, dark ? C(0xffffff, .18f) : C(0xffffff, .50f)},
            {.38f, dark ? C(0xffffff, .04f) : C(0xffffff, .14f)},
            {.65f, C(0xffffff, 0.f)},
            {1.f, dark ? C(0xffffff, .07f) : C(0xffffff, .16f)}};
        check(dc->CreateGradientStopCollection(stops, 4, &shineStops), "Create glass shine stops");
        check(dc->CreateLinearGradientBrush(D2D1::LinearGradientBrushProperties({0, 0}, {0, 1}),
                                            shineStops.Get(), &shineBrush),
              "Create glass shine brush");
    }
    // Dark mode keeps crisp grounded separation; Light mode uses a wide, airy, slightly centered
    // 22-step macOS slate halo so circles stay evenly cushioned on all sides.
    if (dark) {
        softShadow(s, radius, a * a, 2.2f, 5.2f, .30f, 14, 0x060913);
        softShadow(s, radius, a * a, .8f, 1.8f, .18f, 6, 0x060913);
    } else {
        softShadow(s, radius, a * a, 2.6f, 10.5f, .058f, 22, 0x162038);
        softShadow(s, radius, a * a, .6f, 2.0f, .024f, 6, 0x162038);
    }
    auto shape = panelShape(s, radius);
    dc->PushLayer(D2D1::LayerParameters(D2D1::InfiniteRect(), shape.Get(),
                                        D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1::Matrix3x2F::Identity(), a),
                  nullptr);
    if (blurredScene) {
        float cx = r.left + width(r) * .5f;
        float cy = r.top + height(r) * .5f;
        float z = 1.035f;
        DRect refracted = R(offset.x + cx * (1.f - z), offset.y + cy * (1.f - z), W * z, H * z);
        dc->DrawBitmap(blurredScene.Get(), refracted, 1.f, D2D1_INTERPOLATION_MODE_LINEAR);
    }
    float bg = backdropLuma(r);
    float veil = dark ? std::clamp(.48f + .24f * bg, .46f, .74f)
                      : std::clamp(.52f + .22f * (1.f - bg), .50f, .74f);
    fill(s, dark ? 0x323642 : 0xffffff, veil * a, radius);
    shineBrush->SetStartPoint({s.left, s.top});
    shineBrush->SetEndPoint({s.left, s.bottom});
    shineBrush->SetOpacity(a);
    dc->FillRoundedRectangle(D2D1::RoundedRect(s, radius, radius), shineBrush.Get());
    dc->PopLayer();
    // Draw the luminous hairline border outside the clip layer with a symmetric 0.5px inset
    // so rounded corners stay crisp without uneven half-stroke clipping burrs.
    DRect rim = R(s.left + .5f, s.top + .5f, width(s) - 1.f, height(s) - 1.f);
    float rimR = std::max(1.f, radius - .5f);
    if (dark) {
        edgeBrush->SetStartPoint({s.left, s.top});
        edgeBrush->SetEndPoint({s.left, s.bottom});
        edgeBrush->SetOpacity(a);
        dc->DrawRoundedRectangle(D2D1::RoundedRect(rim, rimR, rimR), edgeBrush.Get(), 1.0f);
    } else {
        // Complete 360-degree uniform hairline so circles and pills stay unmistakably round
        // and crisp on all sides, paired with a pure-white inner specular glass catchlight.
        outline(rim, 0x0f172a, .085f * a, 1.0f, rimR);
        if (width(s) > 4.f && height(s) > 4.f) {
            DRect innerRim = R(s.left + 1.5f, s.top + 1.5f, width(s) - 3.f, height(s) - 3.f);
            float innerRimR = std::max(1.f, radius - 1.5f);
            edgeBrush->SetStartPoint({innerRim.left, innerRim.top});
            edgeBrush->SetEndPoint({innerRim.left, innerRim.bottom});
            edgeBrush->SetOpacity(a);
            dc->DrawRoundedRectangle(D2D1::RoundedRect(innerRim, innerRimR, innerRimR),
                                     edgeBrush.Get(), 1.0f);
        }
    }
}
void App::glassPanel(DRect r, float radius, bool sheen) {
    glassMaterial(r, radius, 1.f, {0, 0});
    if (sheen && !headless)
        pointerSheen(r, radius);
}
// Interactive specular highlight under the pointer inside hovered glass surfaces.
void App::pointerSheen(DRect r, float radius) {
    if (!has(r, mouseX, mouseY))
        return;
    int themeTag = dark ? 1 : 0;
    if (!pointerStops || glassTheme != themeTag) {
        pointerStops.Reset();
        pointerBrush.Reset();
        D2D1_GRADIENT_STOP stops[3] = {
            {0, C(0xffffff, dark ? .11f : .18f)}, {.55f, C(0xffffff, .04f)}, {1, C(0xffffff, 0)}};
        check(dc->CreateGradientStopCollection(stops, 3, &pointerStops), "Create pointer stops");
        check(dc->CreateRadialGradientBrush(
                  D2D1::RadialGradientBrushProperties({mouseX, mouseY}, {0, 0}, 120, 120),
                  pointerStops.Get(), &pointerBrush),
              "Create pointer brush");
    }
    pointerBrush->SetCenter({mouseX, mouseY});
    float span = std::max(70.f, width(r) * .22f + 40.f);
    pointerBrush->SetRadiusX(span);
    pointerBrush->SetRadiusY(span);
    auto shape = panelShape(r, radius);
    dc->PushLayer(D2D1::LayerParameters(D2D1::InfiniteRect(), shape.Get()), nullptr);
    dc->FillRectangle(r, pointerBrush.Get());
    dc->PopLayer();
}
ComPtr<ID2D1Bitmap1> App::tileTexture(const Image &thumbnail) {
    ComPtr<ID2D1Bitmap1> result;
    if (!dc || thumbnail.empty())
        return result;
    float side = float(std::min(thumbnail.w, thumbnail.h));
    Rect crop{(thumbnail.w - side) * .5f / thumbnail.w, (thumbnail.h - side) * .5f / thumbnail.h,
              side / thumbnail.w, side / thumbnail.h};
    Image square = cat::transform(thumbnail, crop, 0);
    int edge = std::min(168, std::max(8, std::max(square.w, square.h)));
    square = cat::resize(square, edge);
    if (square.empty())
        return result;
    // Corners are baked into the texture once, so a magnified dock frame only blits bitmaps.
    float radius = std::max(2.f, float(std::min(square.w, square.h)) * (8.5f / 58.f));
    float half = float(square.w) * .5f;
    for (int y = 0; y < square.h; y++)
        for (int x = 0; x < square.w; x++) {
            float dx = std::abs(x + .5f - half) - (half - radius);
            float dy = std::abs(y + .5f - half) - (half - radius);
            float distance =
                std::min(std::max(dx, dy), 0.f) + std::hypot(std::max(dx, 0.f), std::max(dy, 0.f)) - radius;
            float coverage = std::clamp(.5f - distance, 0.f, 1.f);
            if (coverage >= .999f)
                continue;
            uint32_t &p = square.pixels[size_t(y) * square.w + x];
            auto channel = [&](int shift) {
                return uint32_t(std::lround(((p >> shift) & 255) * coverage));
            };
            p = channel(0) | (channel(8) << 8) | (channel(16) << 16) | (channel(24) << 24);
        }
    result = bitmap(square);
    tileUploads++;
    return result;
}
void App::buildTiles() {
    tiles.resize(docs.size());
    for (size_t i = 0; i < docs.size(); i++)
        if (!tiles[i] && !docs[i].thumbnail.empty())
            tiles[i] = tileTexture(docs[i].thumbnail);
}
void App::registerHit(int id, DRect r, const std::wstring &tip, bool enabled) {
    if (hitsLocked)
        return;
    hits.push_back({id, r, enabled, tip});
}
void App::drawSelectionPill(DRect r) {
    fill(r, dark ? 0x51596b : 0xffffff, 1, 10);
    outline(r, dark ? 0xffffff : 0x647088, dark ? .14f : .10f, .6f, 10);
}
void App::button(int id, DRect r, const std::wstring &label, const std::wstring &tip, bool enabled,
                 bool selected) {
    float hAmt = enabled ? hoverAmount(id) : 0.f;
    float pAmt = enabled ? pressAmount(id) : 0.f;
    DRect dr = r;
    if (pAmt > .005f) {
        float s = 1.f - .03f * pAmt;
        float cx = (r.left + r.right) * .5f, cy = (r.top + r.bottom) * .5f;
        float nw = width(r) * s, nh = height(r) * s;
        dr = R(cx - nw * .5f, cy - nh * .5f, nw, nh);
    }
    if (selected)
        drawSelectionPill(dr);
    else if (hAmt > .005f || pAmt > .005f)
        fill(dr, dark ? 0xffffff : 0x333e5a, (dark ? .08f : .045f) * hAmt + .04f * pAmt, height(dr) * .5f);
    if (editing != id)
        text(label, dr, 13, enabled ? fg() : muted(), selected, true);
    registerHit(id, r, tip, enabled);
}
void App::iconButton(int id, DRect r, wchar_t icon, const std::wstring &tip, bool enabled, bool selected,
                     float iconSize) {
    float hAmt = enabled ? hoverAmount(id) : 0.f;
    float pAmt = enabled ? pressAmount(id) : 0.f;
    if (selected)
        fill(r, 0x5a8eff, .17f + .05f * hAmt, height(r) * .5f);
    else if (hAmt > .005f || pAmt > .005f)
        fill(r, dark ? 0xffffff : 0x444b60, .08f * hAmt + .06f * pAmt, height(r) * .5f);
    DRect gr = r;
    if (pAmt > .005f) {
        float s = 1.f - .05f * pAmt;
        float cx = (r.left + r.right) * .5f, cy = (r.top + r.bottom) * .5f;
        gr = R(cx - width(r) * s * .5f, cy - height(r) * s * .5f, width(r) * s, height(r) * s);
    }
    glyph(icon, gr, iconSize * (1.f - .05f * pAmt), enabled ? (selected ? 0x0A84FF : fg()) : fg(),
          enabled ? 1.f : (dark ? .28f : .26f));
    registerHit(id, r, tip, enabled);
}
bool App::dockWantsExpanded() {
    if (docs.size() < 2 || cropping)
        return false;
    if (dockMode == DockMode::Collapsed)
        return false;
    if (dockMode == DockMode::Expanded)
        return true;
    if (!doc() || zoom <= 0 || !preview || preview->empty())
        return true;
    float fw = doc()->pixelW > 0 ? float(doc()->pixelW) : float(preview->w);
    float fh = doc()->pixelH > 0 ? float(doc()->pixelH) : float(preview->h);
    fw *= doc()->state.crop.w;
    fh *= doc()->state.crop.h;
    if (doc()->state.turns % 2)
        std::swap(fw, fh);
    float fitScale = std::min((W - 88) / fw, (H - 74 - 182) / fh);
    return zoom <= fitScale * 1.04f;
}
// Mac filmstrip state machine + one shared bottom-stack layout. Expanded: no container at
// fit zoom, tiles float over the canvas. Zoomed: glass dock, or a small glass pill once collapsed.
void App::computeLayout() {
    bool multi = docs.size() > 1 && !cropping;
    dock.shown = multi;
    std::wstring positionText =
        std::to_wstring(std::max(0, index) + 1) + L"/" + std::to_wstring(docs.size());
    int count = std::max(1, int(docs.size()));
    float fitScale = 1000.f;
    if (doc() && preview && !preview->empty()) {
        float fw = doc()->pixelW > 0 ? float(doc()->pixelW) : float(preview->w);
        float fh = doc()->pixelH > 0 ? float(doc()->pixelH) : float(preview->h);
        fw *= doc()->state.crop.w;
        fh *= doc()->state.crop.h;
        if (doc()->state.turns % 2)
            std::swap(fw, fh);
        fitScale = std::min((W - 88) / std::max(1.f, fw), (H - 74 - 182) / std::max(1.f, fh));
    }
    dock.zoomed = multi && zoom > 0 && zoom > std::min(1.f, fitScale) * 1.04f;
    if (!dock.zoomed && dockMode == DockMode::Expanded)
        dockMode = DockMode::Auto;
    if (!multi)
        dock.mode = DockLayout::Hidden;
    else if (!dock.zoomed)
        dock.mode = DockLayout::Expanded;
    else
        dock.mode = dockMode == DockMode::Expanded ? DockLayout::Dock : DockLayout::Pill;

    float p = std::clamp(dockProgress, 0.f, 1.f);
    float targetBlockH = (dock.mode == DockLayout::Expanded) ? ExpandedH : DockStripH;
    dock.blockH = PillBlockH + (targetBlockH - PillBlockH) * p;
    dock.blockBottom = H - (dock.mode == DockLayout::Expanded ? ExpandedBottomPad : OtherBottomPad);

    float controlsW = std::min(792.f, W - 32.f);
    float controlsBottom = dock.shown ? dock.blockBottom - dock.blockH - StackGap : H - OtherBottomPad;
    dock.controls = R((W - controlsW) * .5f, controlsBottom - ControlsH, controlsW, ControlsH);

    // Fixed canvas insets: the image does not resize while the strip grows or shrinks.
    float insetsBottom = dock.shown ? 182.f : 92.f;
    dock.viewport = R(44, 74, std::max(160.f, W - 88), std::max(120.f, H - 74 - insetsBottom));

    float posW = measureText(positionText, 13, true);
    float collapseW = std::max(72.f, 22.f + 15.f + 6.f + posW);
    float dockOverhead = 12.f + ArrowW + 8.f + StripPad * 2 + 8.f + ArrowW + 10.f + collapseW + 12.f;

    float avail = W - 32.f;
    int maxVisible = 1;
    if (dock.mode == DockLayout::Expanded)
        maxVisible = std::max(1, int((avail - 180.f + TileGap) / (Tile + TileGap)));
    else
        maxVisible = std::max(1, int((W - 24.f - dockOverhead + TileGap) / (Tile + TileGap)));
    dock.visible = std::clamp(maxVisible, 1, count);
    float tilesW = dock.visible * (Tile + TileGap) - TileGap;
    float contentW = count * (Tile + TileGap) - TileGap;
    float maxScroll = std::max(0.f, contentW - tilesW);
    if (!stripDrag && !stripManualScroll && docs.size() > 1) {
        stripScrollTarget =
            std::clamp(std::max(0, index) * (Tile + TileGap) + Tile * .5f - tilesW * .5f, 0.f, maxScroll);
    } else if (stripScrollTarget > maxScroll) {
        stripScrollTarget = maxScroll;
    }
    stripScroll = std::clamp(stripScroll, 0.f, maxScroll);
    dock.scroll = stripScroll;
    dock.start = std::clamp(int(std::floor((stripScroll + TileGap * .5f) / (Tile + TileGap))), 0,
                            std::max(0, count - dock.visible));
    dock.tile = Tile;
    dock.spacing = TileGap;
    if (dock.mode == DockLayout::Expanded) {
        float rowW = CounterW + ArrowW + (tilesW + StripPad * 2) + ArrowW + CounterW;
        dock.row = R((W - rowW) * .5f, dock.blockBottom - ExpandedH, rowW, ExpandedH);
        dock.tilesBottom = dock.blockBottom - 16;
        dock.prev = R(dock.row.left + CounterW, dock.tilesBottom - Tile * .5f - ArrowH * .5f, ArrowW, ArrowH);
        dock.stripX = dock.row.left + CounterW + ArrowW + StripPad;
        dock.next = R(dock.stripX + tilesW + StripPad, dock.tilesBottom - Tile * .5f - ArrowH * .5f, ArrowW, ArrowH);
        dock.panel = dock.row;
    } else {
        // The dock geometry exists in both Dock and Pill modes so the two cross-fade.
        float panelW = std::min(W - 24.f, dockOverhead + tilesW);
        dock.panel = R((W - panelW) * .5f, dock.blockBottom - DockStripH, panelW, DockStripH);
        dock.radius = 22;
        dock.tilesBottom = dock.panel.bottom - 14;
        float midY = dock.tilesBottom - Tile * .5f;
        dock.prev = R(dock.panel.left + 12, midY - ArrowH * .5f, ArrowW, ArrowH);
        dock.stripX = dock.panel.left + 12 + ArrowW + 8 + StripPad;
        dock.next = R(dock.stripX + tilesW + StripPad + 8, midY - ArrowH * .5f, ArrowW, ArrowH);
        dock.collapse = R(dock.panel.right - 12 - collapseW, midY - 16, collapseW, 32);
        float pillW = std::max(80.f, 30.f + 16.f + 6.f + posW);
        dock.pill = R((W - pillW) * .5f, dock.blockBottom - PillH, pillW, PillH);
    }
    auto smooth = [](float t) { return t * t * (3.f - 2.f * t); };
    dock.alphaStrip = dock.mode == DockLayout::Expanded ? 1.f : 0.f;
    dock.alphaDock = smooth(std::clamp((p - .12f) / .68f, 0.f, 1.f));
    dock.alphaPill = smooth(1.f - std::clamp(p / .48f, 0.f, 1.f));
}
DRect App::currentImageRect() {
    if ((!preview || preview->empty()))
        return {};
    float fw = float(preview->w), fh = float(preview->h);
    if (doc() && doc()->pixelW > 0) {
        fw = std::round(doc()->pixelW * doc()->state.crop.w);
        fh = std::round(doc()->pixelH * doc()->state.crop.h);
        if (doc()->state.turns % 2)
            std::swap(fw, fh);
    } else if (doc() && (source && !source->empty())) {
        fw = std::round(source->w * doc()->state.crop.w);
        fh = std::round(source->h * doc()->state.crop.h);
        if (doc()->state.turns % 2)
            std::swap(fw, fh);
    }
    DRect v = dock.viewport;
    if (width(v) < 8 || height(v) < 8)
        v = R(44, 74, W - 88, H - 74 - 182);
    float fitScale = std::min(width(v) / fw, height(v) / fh);
    float scale = zoom > 0 ? zoom : std::min(1.f, fitScale);
    float w = fw * scale, h = fh * scale;
    return R(v.left + (width(v) - w) * .5f + panX, v.top + (height(v) - h) * .5f + panY, w, h);
}
Point App::sourcePoint(float x, float y) {
    Point uv = {(x - imageRect.left) / width(imageRect), (y - imageRect.top) / height(imageRect)};
    Point s = viewToSource(uv, doc()->state);
    return {s.x * doc()->pixelW, s.y * doc()->pixelH};
}
void App::sceneDraw() {
    dc->Clear(C(dark ? 0x121318 : 0xf2f4f8));
    if (!doc())
        return;
    imageRect = currentImageRect();
    DRect r = imageRect;
    if (dark)
        softShadow(r, 3.f, 1.f, 4.f, 12.f, .34f, 12, 0x060913);
    else
        softShadow(r, 3.f, 1.f, 5.f, 16.f, .085f, 20, 0x162038);
    dc->PushAxisAlignedClip(R(0, 0, W, H), D2D1_ANTIALIAS_MODE_ALIASED);
    if (sourceAlpha) {
        if (!checkerBrush) {
            Image tile(24, 24);
            for (int yy = 0; yy < 24; yy++)
                for (int xx = 0; xx < 24; xx++)
                    tile.pixels[yy * 24 + xx] = ((xx / 12 + yy / 12) % 2) ? 0xffdddddd : 0xfff4f4f4;
            auto b = bitmap(tile);
            dc->CreateBitmapBrush(b.Get(),
                                  D2D1::BitmapBrushProperties1(D2D1_EXTEND_MODE_WRAP, D2D1_EXTEND_MODE_WRAP),
                                  &checkerBrush);
        }
        dc->FillRectangle(r, checkerBrush.Get());
    }
    drawImage(imageBitmap.Get(), r, 1, fastScene);
    dc->PopAxisAlignedClip();
    if (cropping) {
        DRect s = R(r.left + selection.x * width(r), r.top + selection.y * height(r),
                    selection.w * width(r), selection.h * height(r));
        fill(R(r.left, r.top, width(r), s.top - r.top), 0x000000, .52f);
        fill(R(r.left, s.bottom, width(r), r.bottom - s.bottom), 0x000000, .52f);
        fill(R(r.left, s.top, s.left - r.left, height(s)), 0x000000, .52f);
        fill(R(s.right, s.top, r.right - s.right, height(s)), 0x000000, .52f);
        outline(s, 0xffffff, .94f, 1.4f);
        for (int i = 1; i < 3; i++) {
            line(s.left + width(s) * i / 3, s.top, s.left + width(s) * i / 3, s.bottom, 0xffffff,
                 .32f, .8f);
            line(s.left, s.top + height(s) * i / 3, s.right, s.top + height(s) * i / 3, 0xffffff,
                 .32f, .8f);
        }
        float cl = std::min(18.f, std::min(width(s), height(s)) * .28f);
        float el = std::min(14.f, std::min(width(s), height(s)) * .22f);
        auto bracket = [&](float x, float y, float dx, float dy) {
            lineRound(x, y, x + dx * cl, y, 0x000000, .34f, 4.6f);
            lineRound(x, y, x, y + dy * cl, 0x000000, .34f, 4.6f);
            lineRound(x, y, x + dx * cl, y, 0xffffff, 1.f, 3.0f);
            lineRound(x, y, x, y + dy * cl, 0xffffff, 1.f, 3.0f);
        };
        bracket(s.left, s.top, 1.f, 1.f);
        bracket(s.right, s.top, -1.f, 1.f);
        bracket(s.left, s.bottom, 1.f, -1.f);
        bracket(s.right, s.bottom, -1.f, -1.f);
        float mx = (s.left + s.right) * .5f, my = (s.top + s.bottom) * .5f;
        lineRound(mx - el * .5f, s.top, mx + el * .5f, s.top, 0xffffff, 1.f, 3.0f);
        lineRound(mx - el * .5f, s.bottom, mx + el * .5f, s.bottom, 0xffffff, 1.f, 3.0f);
        lineRound(s.left, my - el * .5f, s.left, my + el * .5f, 0xffffff, 1.f, 3.0f);
        lineRound(s.right, my - el * .5f, s.right, my + el * .5f, 0xffffff, 1.f, 3.0f);
        float fullW = doc()->pixelW * doc()->state.crop.w;
        float fullH = doc()->pixelH * doc()->state.crop.h;
        if (doc()->state.turns % 2)
            std::swap(fullW, fullH);
        std::wstring dims = std::to_wstring(int(std::lround(fullW * selection.w))) + L" × " +
                            std::to_wstring(int(std::lround(fullH * selection.h)));
        float tw = std::max(64.f, measureText(dims, 11, false) + 20.f);
        DRect tag = R(s.left + 10, s.top + 10, tw, 24);
        fill(tag, 0x0b1020, .66f, 12);
        text(dims, tag, 11, 0xffffff, false, true);
    }
}
// Mac unified toolbar: back/open/export/theme on the left, position + title + size in the
// centre, undo/redo/clear/crop/compare on the right, and pure window controls at top-right.
void App::topbar() {
    const float y = TopY, h = TopH;
    DRect windows = R(W - 20 - 134, y, 134, h);
    wchar_t themeIcon = theme == 0 ? 0xe709 : theme == 1 ? 0xe706 : 0xe708;
    const wchar_t *themeTip = theme == 0 ? L"当前：跟随系统（点击切换为浅色模式）"
                            : theme == 1 ? L"当前：浅色模式（点击切换为深色模式）"
                                         : L"当前：深色模式（点击切换为跟随系统）";
    auto drawWindowPod = [&]() {
        glassPanel(windows, 22, true);
        iconButton(Minimize, R(windows.left + 4, y + 4, 40, 36), 0xe921, L"最小化", true, false,
                   17.5f);
        iconButton(Maximize, R(windows.left + 47, y + 4, 40, 36), IsZoomed(hwnd) ? 0xe923 : 0xe922,
                   L"最大化 / 还原", true, false, 17.5f);
        DRect close = R(windows.left + 90, y + 4, 40, 36);
        float cHover = hoverAmount(Close), cPress = pressAmount(Close);
        if (cHover > .005f || cPress > .005f)
            fill(close, cPress > .2f ? 0xc03943 : 0xd64852, std::max(cHover, cPress), 18);
        unsigned closeFg = (cHover > .35f || cPress > .2f) ? 0xffffff : fg();
        glyph(0xe8bb, close, 17.5f * (1.f - .04f * cPress), closeFg);
        registerHit(Close, close, L"关闭");
    };
    if (!doc()) {
        DRect appearance = R(20, y, h, h);
        glassPanel(appearance, 22, true);
        float hAmt = hoverAmount(Theme), pAmt = pressAmount(Theme);
        if (hAmt > .005f || pAmt > .005f)
            fill(appearance, fg(), .06f * hAmt + .05f * pAmt, 22);
        glyph(themeIcon, appearance, 19.f * (1.f - .04f * pAmt), fg());
        registerHit(Theme, appearance, themeTip, !busy);
        drawWindowPod();
        return;
    }
    DRect files = R(20, y, 160, h);
    DRect actions = R(windows.left - 12 - 198, y, 198, h);
    float center = W * .5f;
    float minLeft = files.right + 12.f, maxRight = actions.left - 12.f;
    float maxTitleW = std::clamp(maxRight - minLeft, 96.f, 500.f);
    std::wstring pos = std::to_wstring(index + 1) + L"/" + std::to_wstring(docs.size());
    float pw = docs.size() > 1 ? measureText(pos, 11.5f, true) + 16.f : 0.f;
    std::wstring dims;
    if (doc()->pixelW > 0) {
        int dimW = int(std::lround(doc()->pixelW * doc()->state.crop.w));
        int dimH = int(std::lround(doc()->pixelH * doc()->state.crop.h));
        if (doc()->state.turns % 2)
            std::swap(dimW, dimH);
        dims = std::to_wstring(dimW) + L" × " + std::to_wstring(dimH);
    }
    float dimsW = !dims.empty() ? measureText(dims, 12.5f, false) + 15.f : 0.f;
    float rawNameW = measureText(doc()->name, 13.5f, false);
    bool showPosition = docs.size() > 1 && maxTitleW >= 180.f;
    bool showDims = !dims.empty() && maxTitleW >= 240.f &&
                    (maxTitleW - 26.f - 18.f - (showPosition ? pw + 8.f : 0.f) - dimsW) >= 92.f;
    float titleW = editing == Rename
                       ? std::clamp(std::max(240.f, rawNameW + 58.f), 140.f, maxTitleW)
                       : std::clamp(26.f + (showPosition ? pw + 8.f : 0.f) + rawNameW +
                                        (showDims ? dimsW : 0.f) + 18.f,
                                    96.f, maxTitleW);
    float titleX = std::clamp(center - titleW * .5f, minLeft, std::max(minLeft, maxRight - titleW));
    DRect title = R(titleX, y, titleW, h);
    glassPanel(files, 22, true);
    iconButton(Home, R(files.left + 5, y + 4, 36, 36), 0xe76b, L"返回首页", !busy && !cropping, false,
               18.f);
    iconButton(Open, R(files.left + 43, y + 4, 36, 36), 0xe8b7, L"打开图片", !busy && !cropping, false,
               18.f);
    iconButton(Export, R(files.left + 81, y + 4, 36, 36), 0xe898,
               docs.size() > 1 ? L"导出当前图 / 批量导出" : L"导出图片", !busy && !cropping, false,
               18.f);
    iconButton(Theme, R(files.left + 119, y + 4, 36, 36), themeIcon, themeTip, !busy, false, 18.5f);
    glassPanel(actions, 22, true);
    float ax = actions.left + 5;
    iconButton(Undo, R(ax, y + 4, 36, 36), 0xe7a7, L"撤销", !busy && !cropping && !doc()->undo.empty(),
               false, 18.f);
    ax += 38;
    iconButton(Redo, R(ax, y + 4, 36, 36), 0xe7a6, L"重做", !busy && !cropping && !doc()->redo.empty(),
               false, 18.f);
    ax += 38;
    iconButton(Clear, R(ax, y + 4, 36, 36), 0xe777, L"清空所有打码",
               !busy && !cropping && !doc()->state.strokes.empty(), false, 18.f);
    ax += 38;
    bool cropped = cropping || doc()->state.turns != 0 || doc()->state.crop.x != 0 ||
                   doc()->state.crop.y != 0 || doc()->state.crop.w != 1 || doc()->state.crop.h != 1;
    DRect cropRectBtn = R(ax, y + 4, 36, 36);
    float cropHover = hoverAmount(Crop), cropPress = pressAmount(Crop);
    if (cropping)
        fill(cropRectBtn, 0x5a8eff, .17f + .05f * cropHover, 18);
    else if (cropHover > .005f || cropPress > .005f)
        fill(cropRectBtn, dark ? 0xffffff : 0x444b60, .08f * cropHover + .06f * cropPress, 18);
    glyph(0xe7a8, cropRectBtn, 18.f * (1.f - .05f * cropPress), cropped ? 0x0A84FF : fg());
    registerHit(Crop, cropRectBtn, L"裁剪与旋转", !busy);
    ax += 38;
    iconButton(Compare, R(ax, y + 4, 36, 36), 0xe890, L"按住对比原图 (\\)", !busy && !cropping,
               comparing, 18.f);
    glassPanel(title, 22, true);
    if (editing != Rename && doc()) {
        float tx = title.left + 13;
        if (showPosition) {
            fill(R(tx, y + 11, pw, 22), dark ? 0xffffff : 0x000000, .08f, 11);
            text(pos, R(tx, y + 11, pw, 22), 11.5f, fg(), true, true);
            tx += pw + 8;
        }
        float pencilReserve = 18.f;
        float availNameW =
            std::max(24.f, title.right - 13 - pencilReserve - (showDims ? dimsW : 0.f) - tx);
        float usedNameW = std::min(availNameW, rawNameW);
        text(doc()->name, R(tx, y, availNameW, h), 13.5f, fg(), false, false, false);
        float dx = tx + usedNameW;
        if (showDims) {
            text(L"·", R(dx + 2, y, 11, h), 12.5f, muted(), false, true);
            text(dims, R(dx + 13, y, dimsW - 13, h), 12.5f, muted(), false, false, false);
            dx += dimsW;
        }
        if (titleHover > .01f)
            glyph(0xe790, R(dx + 3, y + 4, 15, 36), 13.f, muted(), titleHover);
    }
    registerHit(Rename, R(title.left + 8, title.top, titleW - 16, h), L"点击重命名文件");
    if (exportMenu)
        drawExportMenu();
    drawWindowPod();
}
void App::drawExportMenu() {
    DRect anchor = {};
    for (const auto &hit : hits)
        if (hit.id == Export) {
            anchor = hit.r;
            break;
        }
    int modified = 0;
    for (auto &d : docs)
        if (d.edited())
            modified++;
    float panelW = 248.f, rowH = 34.f;
    DRect panel = R(std::clamp(anchor.left - 8.f, 12.f, W - panelW - 12.f), anchor.bottom + 8.f,
                    panelW, rowH * 2.f + 12.f);
    glassPanel(panel, 14, true);
    std::wstring batch = L"批量导出（" + std::to_wstring(modified) + L" 张）";
    const std::wstring labels[2] = {L"导出当前图", batch};
    const wchar_t icons[2] = {0xe7c1, 0xe7c2};
    const wchar_t *shortcuts[2] = {L"Ctrl+S", L"Ctrl+Shift+S"};
    unsigned disabledColor = dark ? 0x6b707c : 0x9ca3af;
    for (int i = 0; i < 2; i++) {
        bool rowEnabled = i == 0 || modified > 0;
        DRect row = R(panel.left + 6.f, panel.top + 6.f + i * rowH, panelW - 12.f, rowH);
        float rowHover = rowEnabled ? hoverAmount(710 + i) : 0.f;
        if (rowHover > .005f)
            fill(row, dark ? 0xffffff : 0x0A84FF, (dark ? .08f : .07f) * rowHover, 8);
        glyph(icons[i], R(row.left + 8.f, row.top + (rowH - 15.f) * .5f, 15.f, 15.f), 14.5f,
              rowEnabled ? fg() : disabledColor, rowEnabled ? 1.f : .65f);
        text(labels[i], R(row.left + 30.f, row.top, 124.f, rowH), 13.f,
             rowEnabled ? fg() : disabledColor);
        text(shortcuts[i], R(row.left + 140.f, row.top, width(row) - 148.f, rowH), 11.5f,
             rowEnabled ? muted() : disabledColor, false, false, true);
        registerHit(710 + i, row, labels[i], rowEnabled);
    }
}
void App::segmented(DRect track, const wchar_t *const *labels, const wchar_t *icons, int count,
                    int selected, float thumb, int idBase, bool enabled, bool strong) {
    float radius = height(track) * .5f;
    fill(track, dark ? 0xffffff : 0x000000, dark ? .09f : .075f, radius);
    outline(R(track.left + .5f, track.top + .5f, width(track) - 1.f, height(track) - 1.f),
            dark ? 0xffffff : 0x000000, dark ? .14f : .09f, .6f, std::max(1.f, radius - .5f));
    float inner = width(track) - 4.f, segW = inner / std::max(1, count);
    bool drag = pressed >= idBase && pressed < idBase + count && std::abs(mouseX - downX) >= 3.f &&
                mouseX >= track.left - 8 && mouseX <= track.right + 8;
    float pos = drag ? std::clamp((mouseX - track.left - 2.f) / segW - .5f, 0.f, float(count - 1))
                     : std::clamp(thumb, 0.f, float(count - 1));
    int active = drag ? int(std::lround(pos)) : selected;
    DRect th = R(track.left + 2.f + pos * segW, track.top + 2.f, segW, height(track) - 4.f);
    float thR = height(th) * .5f;
    if (!drag) {
        softShadow(th, thR, 1.f, 1.0f, 2.4f, dark ? .24f : .075f, 6, 0x060913);
        fill(th, 0xffffff, dark ? .23f : .98f, thR);
        if (shineBrush) {
            shineBrush->SetStartPoint({th.left, th.top});
            shineBrush->SetEndPoint({th.left, th.bottom});
            shineBrush->SetOpacity(dark ? .40f : .28f);
            dc->FillRoundedRectangle(D2D1::RoundedRect(th, thR, thR), shineBrush.Get());
        }
        outline(R(th.left + .5f, th.top + .5f, width(th) - 1.f, height(th) - 1.f),
                dark ? 0xffffff : 0x000000, dark ? .22f : .08f, .75f, std::max(1.f, thR - .5f));
    }
    for (int i = 0; i < count; i++) {
        DRect seg = R(track.left + 2.f + i * segW, track.top, segW, height(track));
        float hAmt = enabled ? hoverAmount(idBase + i) : 0.f;
        float labelAlpha = (i == active || strong) ? 1.f : (.78f + .20f * hAmt);
        unsigned color = (i == active || strong || hAmt > .5f) ? fg() : muted();
        if (icons) {
            float textW = measureText(labels[i], 13.f, i == active);
            float groupW = 14.f + 5.f + textW;
            float gx = seg.left + (segW - groupW) * .5f;
            glyph(icons[i], R(gx, seg.top + (height(seg) - 14.f) * .5f, 14.f, 14.f), 14.f, color,
                  labelAlpha);
            text(labels[i], R(gx + 19.f, seg.top, textW + 4.f, height(seg)), 13.f, color, i == active);
        } else
            text(labels[i], seg, 13.f, color, i == active, true);
        registerHit(idBase + i, seg, labels[i], enabled);
    }
    if (drag) {
        // Drag preview: an elevated translucent liquid-glass lens floating smoothly over the labels.
        float lensW = width(th) + 4.f, lensH = height(th) + 3.f;
        float lensX = std::clamp(th.left - 2.f, track.left - 1.f, track.right + 1.f - lensW);
        DRect lens = R(lensX, th.top - 1.5f, lensW, lensH);
        float lensR = lensH * .5f;
        softShadow(lens, lensR, 1.f, 1.6f, 4.0f, dark ? .22f : .08f, 8, 0x060913);
        fill(lens, dark ? 0xdbe6ff : 0xffffff, dark ? .15f : .32f, lensR);
        if (shineBrush) {
            shineBrush->SetStartPoint({lens.left, lens.top});
            shineBrush->SetEndPoint({lens.left, lens.bottom});
            shineBrush->SetOpacity(dark ? .58f : .65f);
            dc->FillRoundedRectangle(D2D1::RoundedRect(lens, lensR, lensR), shineBrush.Get());
        }
        DRect lensRim = R(lens.left + .5f, lens.top + .5f, lensW - 1.f, lensH - 1.f);
        float lensRimR = std::max(1.f, lensR - .5f);
        if (!dark)
            outline(lensRim, 0x0f172a, .09f, .8f, lensRimR);
        if (edgeBrush) {
            edgeBrush->SetStartPoint({lens.left, lens.top});
            edgeBrush->SetEndPoint({lens.left, lens.bottom});
            edgeBrush->SetOpacity(dark ? .72f : .85f);
            dc->DrawRoundedRectangle(D2D1::RoundedRect(lensRim, lensRimR, lensRimR), edgeBrush.Get(),
                                     1.0f);
        } else
            outline(lensRim, 0xffffff, dark ? .28f : .55f, 1.f, lensRimR);
    }
}
void App::zoomControl(DRect r) {
    float radius = height(r) * .5f;
    fill(r, dark ? 0xffffff : 0x000000, dark ? .085f : .065f, radius);
    outline(R(r.left + .5f, r.top + .5f, width(r) - 1.f, height(r) - 1.f),
            dark ? 0xffffff : 0x000000, dark ? .14f : .10f, .6f, std::max(1.f, radius - .5f));
    float zones[3] = {31.f, 48.f, 31.f};
    float zx = r.left + 2.f;
    float zoneR = (height(r) - 4.f) * .5f;
    for (int i = 0; i < 3; i++) {
        DRect z = R(zx, r.top + 2.f, zones[i], height(r) - 4.f);
        float zHot = zoomDrag ? 0.f : zoomZoneHover[i];
        if (zHot > .005f)
            fill(z, dark ? 0xffffff : 0x0b1020, .08f * zHot, zoneR);
        zx += zones[i];
    }
    auto magnifier = [&](DRect box, bool plus, float hot) {
        float cx = box.left + width(box) * .5f - 1.f;
        float cy = box.top + height(box) * .5f - 1.f;
        float alpha = .78f + .22f * hot;
        ink->SetColor(C(fg(), alpha));
        dc->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), 5.2f, 5.2f), ink.Get(), 1.45f);
        lineRound(cx + 3.7f, cy + 3.7f, cx + 6.6f, cy + 6.6f, fg(), alpha, 1.55f);
        lineRound(cx - 2.4f, cy, cx + 2.4f, cy, fg(), alpha, 1.35f);
        if (plus)
            lineRound(cx, cy - 2.4f, cx, cy + 2.4f, fg(), alpha, 1.35f);
    };
    std::wstring label = L"适应";
    if (zoom > 0)
        label = std::to_wstring(int(zoom * 100.f + .5f)) + L"%";
    text(label, R(r.left + 33.f, r.top, 48.f, height(r)), 13.f, fg(), false, true);
    magnifier(R(r.left + 2.f, r.top + 2.f, 31.f, height(r) - 4.f), false, zoomZoneHover[0]);
    magnifier(R(r.left + 81.f, r.top + 2.f, 31.f, height(r) - 4.f), true, zoomZoneHover[2]);
    if (zoomDrag) {
        DRect lens = R(std::clamp(mouseX - 22.f, r.left - 1.f, r.right + 1.f - 44.f), r.top - .5f,
                       44.f, height(r) + 1.f);
        float lensR = height(lens) * .5f;
        fill(lens, dark ? 0xdbe6ff : 0xffffff, dark ? .14f : .30f, lensR);
        if (shineBrush) {
            shineBrush->SetStartPoint({lens.left, lens.top});
            shineBrush->SetEndPoint({lens.left, lens.bottom});
            shineBrush->SetOpacity(dark ? .55f : .62f);
            dc->FillRoundedRectangle(D2D1::RoundedRect(lens, lensR, lensR), shineBrush.Get());
        }
        DRect lensRim = R(lens.left + .5f, lens.top + .5f, width(lens) - 1.f, height(lens) - 1.f);
        float lensRimR = std::max(1.f, lensR - .5f);
        if (!dark)
            outline(lensRim, 0x0f172a, .09f, .8f, lensRimR);
        if (edgeBrush) {
            edgeBrush->SetStartPoint({lens.left, lens.top});
            edgeBrush->SetEndPoint({lens.left, lens.bottom});
            edgeBrush->SetOpacity(dark ? .72f : .85f);
            dc->DrawRoundedRectangle(D2D1::RoundedRect(lensRim, lensRimR, lensRimR), edgeBrush.Get(),
                                     1.0f);
        } else
            outline(lensRim, 0xffffff, dark ? .28f : .55f, 1.f, lensRimR);
    }
    registerHit(ZoomOut, R(r.left + 2.f, r.top + 2.f, 31.f, height(r) - 4.f), L"缩小", !busy);
    registerHit(ZoomIn, R(r.left + 81.f, r.top + 2.f, 31.f, height(r) - 4.f), L"放大", !busy);
    registerHit(Fit, R(r.left + 33.f, r.top + 2.f, 48.f, height(r) - 4.f), L"适应窗口", !busy);
    registerHit(ScrubZoom, r, L"拖动缩放", !busy);
}
void App::controls() {
    if (!doc())
        return;
    if (cropping) {
        float pillW = std::min(602.f, W - 40.f), h = ControlsH;
        DRect pill = R((W - pillW) * .5f, dock.blockBottom - h, pillW, h);
        glassPanel(pill, h * .5f, true);
        float x = pill.left + 14.f, cy = pill.top + h * .5f;
        const wchar_t *aspects[5] = {L"自由", L"原比例", L"1:1", L"4:3", L"16:9"};
        segmented(R(x, cy - 16.f, 274.f, 32.f), aspects, nullptr, 5, aspect, aspectPos, Aspect0, true,
                  true);
        x += 274.f + 10.f;
        line(x, cy - 9.f, x, cy + 9.f, muted(), .16f);
        x += 9.f;
        DRect rotBtn = R(x, cy - 15.f, 94.f, 30.f);
        float rotH = hoverAmount(Rotate), rotP = pressAmount(Rotate);
        if (rotH > .005f || rotP > .005f)
            fill(rotBtn, dark ? 0xffffff : 0x000000,
                 (dark ? .08f : .055f) * rotH + .04f * rotP, 15);
        glyph(0xe7ad, R(rotBtn.left + 9.f, cy - 7.5f, 15.f, 15.f), 15.f * (1.f - .04f * rotP), fg());
        text(L"旋转 90°", R(rotBtn.left + 28.f, rotBtn.top, 60.f, 30.f), 13.f, fg(), true, false);
        registerHit(Rotate, rotBtn, L"顺时针旋转 90°");
        x += 94.f + 4.f;
        bool hasDraftChange = std::abs(selection.x) > 1e-4f || std::abs(selection.y) > 1e-4f ||
                              std::abs(selection.w - 1.f) > 1e-4f || std::abs(selection.h - 1.f) > 1e-4f;
        bool hasCropChange = hasDraftChange || doc()->state.turns != 0 || doc()->state.crop.x != 0 ||
                             doc()->state.crop.y != 0 || doc()->state.crop.w != 1 ||
                             doc()->state.crop.h != 1;
        DRect resetBtn = R(x, cy - 15.f, 48.f, 30.f);
        float rstH = hasCropChange ? hoverAmount(CropReset) : 0.f;
        if (rstH > .005f)
            fill(resetBtn, dark ? 0xffffff : 0x000000, (dark ? .08f : .055f) * rstH, 15);
        text(L"还原", resetBtn, 13.f, hasCropChange ? fg() : muted(), false, true);
        registerHit(CropReset, resetBtn, L"还原裁剪与旋转", hasCropChange);
        x += 48.f + 6.f;
        line(x, cy - 9.f, x, cy + 9.f, muted(), .16f);
        x += 9.f;
        DRect cancelBtn = R(x, cy - 15.f, 50.f, 30.f);
        float cnlH = hoverAmount(CropCancel);
        if (cnlH > .005f)
            fill(cancelBtn, dark ? 0xffffff : 0x000000, (dark ? .08f : .055f) * cnlH, 15);
        text(L"取消", cancelBtn, 13.f, cnlH > .3f ? fg() : muted(), false, true);
        registerHit(CropCancel, cancelBtn, L"取消 · Esc");
        x += 50.f + 6.f;
        DRect done = R(x, cy - 15.f, 64.f, 30.f);
        float dnH = hoverAmount(CropApply), dnP = pressAmount(CropApply);
        fill(done, 0x0A84FF, 1.f - .12f * dnH - .16f * dnP, 15);
        text(L"完成", done, 13.f, 0xffffff, true, true);
        registerHit(CropApply, done, L"完成 · Enter");
        return;
    }
    DRect pill = dock.controls;
    glassPanel(pill, ControlsH * .5f, true);
    float x = pill.left + 14.f, cy = pill.top + ControlsH * .5f;
    const wchar_t *toolLabels[3] = {L"涂抹", L"框选", L"橡皮"};
    const wchar_t toolIcons[3] = {0xe790, 0xe91b, 0xe75c};
    segmented(R(x, cy - 16.f, 194.f, 32.f), toolLabels, toolIcons, 3, int(tool), toolPos, Brush,
              !busy);
    x += 194.f + 10.f;
    line(x, cy - 9.f, x, cy + 9.f, muted(), .16f);
    x += 11.f;
    bool brushEnabled = tool != Tool::Rectangle && !busy;
    float brushAlpha = tool == Tool::Rectangle ? .42f : 1.f;
    unsigned brushColor = tool == Tool::Rectangle ? muted() : fg();
    text(L"笔刷", R(x, cy - 15.f, 30.f, 30.f), 13.f, brushColor, true, false);
    x += 30.f + 7.f;
    {
        DRect dot = R(x, cy - 10.f, 20.f, 20.f);
        float ratio = std::clamp((brushSize - MinBrush) / (MaxBrush - MinBrush), 0.f, 1.f),
              d = 7.f + ratio * 12.f;
        unsigned dotColor = tool == Tool::Eraser ? 0x6f7484 : (dark ? 0xf0f1f5 : 0x2a3140);
        D2D1_ELLIPSE dotEllipse =
            D2D1::Ellipse(D2D1::Point2F(dot.left + 10.f, dot.top + 10.f), d * .5f, d * .5f);
        ink->SetColor(C(dotColor, (tool == Tool::Eraser ? .35f : .92f) * brushAlpha));
        dc->FillEllipse(dotEllipse, ink.Get());
        if (tool == Tool::Eraser) {
            ink->SetColor(C(0xffffff, .55f * brushAlpha));
            float er = std::max(1.f, d * .5f - .5f);
            dc->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(dot.left + 10.f, dot.top + 10.f), er, er),
                            ink.Get(), 1.f);
        }
    }
    x += 20.f + 7.f;
    {
        DRect slider = R(x, cy - 9.f, 90.f, 18.f);
        lineRound(slider.left, cy, slider.right, cy, dark ? 0xffffff : 0x000000,
                  (dark ? .20f : .16f) * brushAlpha, 4.5f);
        float t = std::clamp((brushSize - MinBrush) / (MaxBrush - MinBrush), 0.f, 1.f);
        if (t > .001f)
            lineRound(slider.left, cy, slider.left + 90.f * t, cy, 0x0A84FF, brushAlpha, 4.5f);
        float kx = slider.left + 90.f * t;
        ink->SetColor(C(0x060913, (dark ? .20f : .08f) * brushAlpha));
        dc->FillEllipse(D2D1::Ellipse(D2D1::Point2F(kx, cy + 1.4f), 9.0f, 9.0f), ink.Get());
        ink->SetColor(C(0x060913, (dark ? .24f : .10f) * brushAlpha));
        dc->FillEllipse(D2D1::Ellipse(D2D1::Point2F(kx, cy + .8f), 8.5f, 8.5f), ink.Get());
        ink->SetColor(C(0xffffff, brushAlpha));
        dc->FillEllipse(D2D1::Ellipse(D2D1::Point2F(kx, cy), 8.5f, 8.5f), ink.Get());
        ink->SetColor(C(0x000000, .14f * brushAlpha));
        dc->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(kx, cy), 8.0f, 8.0f), ink.Get(), .75f);
        registerHit(500, R(slider.left - 4.f, cy - 13.f, 98.f, 26.f), L"调整笔刷大小", brushEnabled);
        x += 90.f + 7.f;
    }
    {
        DRect input = R(x, cy - 12.f, 36.f, 24.f);
        float inpH = brushEnabled ? hoverAmount(Size) : 0.f;
        if (inpH > .005f || editing == Size)
            fill(input, dark ? 0xffffff : 0x000000,
                 (dark ? .08f : .06f) * (editing == Size ? 1.f : inpH), 6);
        if (editing != Size)
            text(std::to_wstring(int(brushSize)), input, 13.f, brushColor, false, true);
        registerHit(Size, input, L"点击输入笔刷大小（8–120）", brushEnabled);
        x += 36.f + 10.f;
    }
    line(x, cy - 9.f, x, cy + 9.f, muted(), .16f);
    x += 11.f;
    {
        DRect menu = R(x, cy - 15.f, 86.f, 30.f);
        float effH = hoverAmount(EffectMenu);
        if (effH > .005f || effectPicker)
            fill(menu, dark ? 0xffffff : 0x000000,
                 (dark ? .08f : .055f) * (effectPicker ? 1.f : effH), 15);
        const wchar_t *shortNames[3] = {L"马赛克", L"模糊", L"纯色"};
        int effect = int(doc()->state.effect);
        float textW = measureText(shortNames[effect], 13.f, true);
        float groupW = 12.f + 5.f + textW + 5.f + 7.5f;
        float ix = menu.left + (width(menu) - groupW) * .5f;
        if (effect == 0) {
            for (int gy = 0; gy < 3; gy++)
                for (int gx = 0; gx < 3; gx++)
                    if ((gx + gy) % 2 == 0)
                        fill(R(ix + gx * 3.8f, cy - 5.2f + gy * 3.8f, 2.8f, 2.8f), fg(), .86f, .7f);
        } else if (effect == 1) {
            fill(R(ix + 1, cy - 5.5f, 10, 10), fg(), .18f, 5.f);
            fill(R(ix + 2, cy - 4.5f, 8, 8), fg(), .30f, 4.f);
            fill(R(ix + 3, cy - 3.5f, 6, 6), fg(), .55f, 3.f);
        } else
            fill(R(ix, cy - 5.5f, 11, 11), fg(), .86f, 2.4f);
        float tx = ix + 17.f;
        text(shortNames[effect], R(tx, menu.top, textW + 4.f, height(menu)), 13.f, fg(), true);
        float chevX = tx + textW + 5.f;
        lineRound(chevX, cy - 1.6f, chevX + 3.4f, cy + 2.0f, muted(), .78f, 1.45f);
        lineRound(chevX + 3.4f, cy + 2.0f, chevX + 6.8f, cy - 1.6f, muted(), .78f, 1.45f);
        registerHit(EffectMenu, menu, L"切换打码样式", !busy);
        x += 86.f + 6.f;
    }
    {
        const wchar_t *names[3] = {L"小", L"中", L"大"};
        const wchar_t *colors[3] = {L"黑", L"灰", L"白"};
        segmented(R(x, cy - 16.f, 104.f, 32.f), doc()->state.effect == Effect::Solid ? colors : names,
                  nullptr, 3, doc()->state.strength, strengthPos, Strength0, !busy);
        x += 104.f + 10.f;
    }
    line(x, cy - 9.f, x, cy + 9.f, muted(), .16f);
    x += 11.f;
    zoomControl(R(x, cy - 16.f, 114.f, 32.f));
}
// Glass dock backdrop cache (same trick as the command bar, only used in dock mode).
void App::buildDockBuffer() {
    // Build even at zero opacity: the pill->dock morph then reuses a warm backdrop
    // instead of rebuilding it on the first visible (and most expensive) frame.
    if (!dc || dock.mode == DockLayout::Expanded || !dock.shown)
        return;
    DRect panel = dock.panel;
    DRect region = R(0, panel.top - 26, W, height(panel) + 54);
    uint64_t key = 1469598103934665603ull;
    auto mix = [&](int64_t v) {
        key ^= uint64_t(v);
        key *= 1099511628211ull;
    };
    mix(int64_t(std::lround(panel.left)));
    mix(int64_t(std::lround(panel.top)));
    mix(int64_t(std::lround(panel.right)));
    mix(int64_t(std::lround(panel.bottom)));
    mix(dark ? 1 : 0);
    mix(int(sceneBuildCount));
    if (dockBuffer && key == dockBufferKey)
        return;
    UINT pw = UINT(std::ceil(W * dpi / 96));
    UINT ph = std::max(1u, UINT(std::ceil(height(region) * dpi / 96)));
    if (!dockBuffer || dockBuffer->GetPixelSize().width != pw ||
        dockBuffer->GetPixelSize().height != ph) {
        dockBuffer.Reset();
        auto props = D2D1::BitmapProperties1(
            D2D1_BITMAP_OPTIONS_TARGET,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED), dpi, dpi);
        check(dc->CreateBitmap(D2D1::SizeU(pw, ph), nullptr, 0, &props, &dockBuffer),
              "Create dock backdrop");
    }
    dockBufferKey = key;
    dockBufferRect = region;
    dc->SetTarget(dockBuffer.Get());
    dc->BeginDraw();
    dc->Clear(D2D1::ColorF(0, 0));
    glassMaterial(panel, 22, 1.f, {-region.left, -region.top});
    check(dc->EndDraw(), "Draw dock backdrop");
    dc->SetTarget(target.Get());
}
void App::dockTile(int n, DRect base, float wave, bool selected, float alpha, float maxScale,
                   float maxLift) {
    float growth = std::max(1.f + (maxScale - 1.f) * wave, selected ? 1.05f : 1.f);
    float lift = maxLift * wave + (selected ? .5f : 0.f);
    float size = Tile * growth;
    float cx = (base.left + base.right) * .5f;
    DRect tile = R(cx - size * .5f, base.bottom - lift - size, size, size);
    float tileR = std::max(2.f, size * (8.5f / 58.f));
    bool active = selected || wave > .01f;
    softShadow(tile, tileR, alpha, 1.5f, 3.0f, active ? .18f : .085f, 5, 0x060913);
    fill(R(tile.left + .4f, tile.top + .4f, size - .8f, size - .8f),
         dark ? 0x1e1f26 : 0xffffff, alpha, std::max(1.f, tileR - .4f));
    if (n < int(tiles.size()) && tiles[n])
        dc->DrawBitmap(tiles[n].Get(), tile, (active ? 1.f : .82f) * alpha,
                       dockAnimating ? D2D1_INTERPOLATION_MODE_LINEAR
                                     : D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC);
    else
        fill(tile, dark ? 0x343b49 : 0xffffff, .9f * alpha, tileR);
    if (selected)
        outline(R(tile.left + 1.f, tile.top + 1.f, size - 2.f, size - 2.f), 0x0A84FF, .95f * alpha,
                2.f, std::max(1.f, tileR - 1.f));
    else
        outline(R(tile.left + .4f, tile.top + .4f, size - .8f, size - .8f), fg(),
                (dark ? .12f : .08f) * alpha, .7f, std::max(1.f, tileR - .4f));
    if (docs[n].hasExport) {
        DRect badge = R(tile.right - 11.f, tile.top - 2.f, 13.f, 13.f);
        fill(badge, 0x3f9e63, alpha, 6.5f);
        outline(badge, dark ? 0x1c1c1e : 0xffffff, alpha * .9f, 1.f, 6.5f);
        lineRound(badge.left + 3.4f, badge.top + 6.6f, badge.left + 5.5f, badge.top + 8.8f, 0xffffff,
                  alpha, 1.5f);
        lineRound(badge.left + 5.5f, badge.top + 8.8f, badge.left + 9.6f, badge.top + 4.3f, 0xffffff,
                  alpha, 1.5f);
    } else if (docs[n].dirty()) {
        DRect badge = R(tile.right - 9.f, tile.top + 1.f, 8.f, 8.f);
        fill(badge, 0x0A84FF, alpha, 4.f);
        outline(badge, dark ? 0x1c1c1e : 0xffffff, alpha, 1.2f, 4.f);
    }
}
void App::drawDockCollapse(float alpha) {
    DRect b = dock.collapse;
    float hAmt = hoverAmount(PillCollapse), pAmt = pressAmount(PillCollapse);
    float bR = height(b) * .5f;
    fill(b, dark ? 0xffffff : 0x000000, (.065f + .065f * hAmt + .04f * pAmt) * alpha, bR);
    outline(R(b.left + .5f, b.top + .5f, width(b) - 1.f, height(b) - 1.f),
            dark ? 0xffffff : 0x000000, (dark ? .14f : .09f) * alpha, .7f, std::max(1.f, bR - .5f));
    std::wstring position =
        std::to_wstring(std::max(0, index) + 1) + L"/" + std::to_wstring(docs.size());
    float posW = measureText(position, 13.f, true);
    float groupW = 15.f + 6.f + posW;
    float ix = b.left + (width(b) - groupW) * .5f;
    glyph(0xe7c2, R(ix, b.top + (height(b) - 15.f) * .5f, 15.f, 15.f), 14.5f, fg(), .88f * alpha);
    text(position, R(ix + 21.f, b.top, posW + 6.f, height(b)), 13.f, fg(), true, false, false, alpha);
}
void App::dockLayer(bool) {
    if (!dock.shown)
        return;
    float stripViewW = std::max(Tile, dock.visible * (Tile + TileGap) - TileGap);
    auto drawTiles = [&](float alpha, float maxScale, float maxLift, float yOffset, bool registerTiles) {
        if (alpha <= .01f || docs.empty())
            return;
        int first = std::max(0, int(std::floor(dock.scroll / (Tile + TileGap))) - 1);
        int last = std::min(int(docs.size()) - 1,
                            int(std::ceil((dock.scroll + stripViewW) / (Tile + TileGap))) + 1);
        std::vector<int> order;
        order.reserve(size_t(last - first + 1));
        for (int n = first; n <= last; n++)
            order.push_back(n);
        std::sort(order.begin(), order.end(), [&](int a, int b) {
            float pa = (a < int(waves.size()) ? waves[a] : 0.f) * 10.f + (a == index ? 1.f : 0.f);
            float pb = (b < int(waves.size()) ? waves[b] : 0.f) * 10.f + (b == index ? 1.f : 0.f);
            return pa < pb;
        });
        float clipTop = dock.tilesBottom - Tile * maxScale - maxLift - 6.f + yOffset;
        if (dock.mode == DockLayout::Expanded)
            clipTop = std::max(dock.tilesBottom - Tile * maxScale - maxLift - 3.f + yOffset,
                               dock.row.top);
        DRect stripClip = R(dock.stripX - 10.f, clipTop, stripViewW + 20.f,
                            (dock.tilesBottom + 8.f + yOffset) - clipTop);
        dc->PushAxisAlignedClip(stripClip, D2D1_ANTIALIAS_MODE_ALIASED);
        for (int n : order) {
            float wave = n < int(waves.size()) ? waves[n] : 0.f;
            float tileX = dock.stripX + n * (Tile + TileGap) - dock.scroll;
            DRect base = R(tileX, dock.tilesBottom - Tile + yOffset, Tile, Tile);
            dockTile(n, base, wave, n == index, alpha, maxScale, maxLift);
        }
        dc->PopAxisAlignedClip();
        if (registerTiles) {
            for (int n = first; n <= last; n++) {
                float tileX = dock.stripX + n * (Tile + TileGap) - dock.scroll;
                float hitLeft = std::max(tileX - 7.f, dock.stripX - 8.f);
                float hitRight = std::min(tileX + Tile + 7.f, dock.stripX + stripViewW + 8.f);
                if (hitRight > hitLeft)
                    registerHit(ThumbBase + n,
                                R(hitLeft, dock.tilesBottom - Tile - 12.f + yOffset,
                                  hitRight - hitLeft, Tile + 16.f),
                                docs[n].name, !busy);
            }
        }
    };
    if (dock.mode == DockLayout::Expanded) {
        float t = std::clamp(dockProgress, 0.f, 1.f);
        float sa = t * t * (3.f - 2.f * t);
        float sy = (1.f - sa) * 14.f;
        drawTiles(sa, 1.22f, 8.f, sy, true);
        auto sideBtn = [&](int id, DRect r, wchar_t icon, const wchar_t *tip, bool en) {
            float hAmt = en ? hoverAmount(id) : 0.f;
            float pAmt = en ? pressAmount(id) : 0.f;
            DRect br = R(r.left, r.top + sy, width(r), height(r));
            if (hAmt > .005f || pAmt > .005f)
                fill(br, dark ? 0xffffff : 0x444b60, (.08f * hAmt + .06f * pAmt) * sa,
                     height(br) * .5f);
            glyph(icon, br, 17.f * (1.f - .05f * pAmt), fg(), (en ? 1.f : (dark ? .28f : .26f)) * sa);
            registerHit(id, br, tip, en);
        };
        sideBtn(Prev, R(dock.prev.left, dock.tilesBottom - Tile * .5f - 18.f, ArrowW, 36.f), 0xe76b,
                L"上一张", index > 0 && !busy);
        sideBtn(Next, R(dock.next.left, dock.tilesBottom - Tile * .5f - 18.f, ArrowW, 36.f), 0xe76c,
                L"下一张", index + 1 < int(docs.size()) && !busy);
        std::wstring position =
            std::to_wstring(std::max(0, index) + 1) + L"/" + std::to_wstring(docs.size());
        text(position,
             R(dock.row.right - CounterW + 6, dock.tilesBottom - Tile + sy, CounterW - 6, Tile), 13.f,
             muted(), false, false, false, sa);
        return;
    }
    if (dock.alphaDock > .01f) {
        float da = dock.alphaDock;
        float dockScale = .94f + .06f * da;
        float dy = (1.f - da) * 10.f;
        D2D1_MATRIX_3X2_F oldT;
        dc->GetTransform(&oldT);
        auto m = D2D1::Matrix3x2F::Scale(dockScale, dockScale, D2D1::Point2F(W * .5f, dock.panel.bottom)) *
                 D2D1::Matrix3x2F::Translation(0.f, dy);
        dc->SetTransform(m * oldT);
        if (dockBuffer)
            dc->DrawBitmap(dockBuffer.Get(), dockBufferRect, da, D2D1_INTERPOLATION_MODE_LINEAR);
        else
            glassMaterial(dock.panel, dock.radius, da, {0, 0});
        drawTiles(da, 1.12f, 2.f, 0.f, dock.mode == DockLayout::Dock);
        auto sideBtn = [&](int id, DRect r, wchar_t icon, const wchar_t *tip, bool en) {
            float hAmt = en ? hoverAmount(id) : 0.f;
            float pAmt = en ? pressAmount(id) : 0.f;
            if (hAmt > .005f || pAmt > .005f)
                fill(r, dark ? 0xffffff : 0x444b60, (.08f * hAmt + .06f * pAmt) * da,
                     height(r) * .5f);
            glyph(icon, r, 17.f * (1.f - .05f * pAmt), fg(), (en ? 1.f : (dark ? .28f : .26f)) * da);
            if (dock.mode == DockLayout::Dock)
                registerHit(id, r, tip, en);
        };
        sideBtn(Prev, R(dock.prev.left, dock.tilesBottom - Tile * .5f - 18.f, ArrowW, 36.f), 0xe76b,
                L"上一张", index > 0 && !busy);
        sideBtn(Next, R(dock.next.left, dock.tilesBottom - Tile * .5f - 18.f, ArrowW, 36.f), 0xe76c,
                L"下一张", index + 1 < int(docs.size()) && !busy);
        drawDockCollapse(da);
        if (dock.mode == DockLayout::Dock)
            registerHit(PillCollapse, dock.collapse, L"收起预览");
        dc->SetTransform(oldT);
    }
    if (dock.alphaPill > .01f)
        drawPill(dock.alphaPill);
}
// Collapsed filmstrip pill, identical affordance to the Mac's CollapsedFilmstripPill.
void App::drawPill(float alpha) {
    if (alpha <= .01f)
        return;
    float hot = pillHover;
    float scale = (1.f + .04f * hot) * (.92f + .08f * std::min(1.f, alpha));
    DRect base = dock.pill;
    float w = width(base) * scale, h = height(base) * scale;
    DRect r = R(base.left + (width(base) - w) * .5f, base.top + (height(base) - h) * .5f - 1.5f * hot,
                w, h);
    glassMaterial(r, h * .5f, alpha, {0, 0});
    if (hot > .01f)
        fill(r, dark ? 0xffffff : 0x000000, .07f * hot * alpha, h * .5f);
    std::wstring position =
        std::to_wstring(std::max(0, index) + 1) + L"/" + std::to_wstring(docs.size());
    float posW = measureText(position, 13.f, true);
    float groupW = 16.f + 6.f + posW;
    float ix = r.left + (w - groupW) * .5f;
    glyph(0xe7c2, R(ix, r.top + (h - 16.f) * .5f, 16.f, 16.f), 15.5f, fg(), .88f * alpha);
    text(position, R(ix + 22.f, r.top, posW + 6.f, h), 13.f, fg(), true, false, false, alpha);
    if (dock.mode == DockLayout::Pill || alpha > .9f)
        registerHit(CapsuleExpand, base, L"展开图片预览");
}
uint64_t App::stateHash() {
    uint64_t h = 1469598103934665603ull;
    auto mix = [&](uint64_t v) {
        h ^= v;
        h *= 1099511628211ull;
    };
    auto mixf = [&](float f) {
        uint32_t bits;
        memcpy(&bits, &f, 4);
        mix(bits);
    };
    mix(dark ? 1 : 0);
    mix(int(theme));
    mix(int(W * 4));
    mix(int(H * 4));
    mix(docs.size());
    mix(index + 1);
    if (auto *d = doc()) {
        mix(d->state.revision);
        mix(d->dirty() ? 1 : 0);
        mix(d->hasExport ? 1 : 0);
        for (wchar_t c : d->name)
            mix(uint64_t(c));
    }
    mixf(zoom);
    mixf(panX);
    mixf(panY);
    mix(int(tool));
    mix(int(brushSize * 4));
    mix(doc() ? int(doc()->state.effect) : -1);
    mix(doc() ? doc()->state.strength : -1);
    mix(int(std::lround(toolPos * 128.f)));
    mix(int(std::lround(strengthPos * 128.f)));
    mix(int(std::lround(aspectPos * 128.f)));
    mix(int(std::lround(titleHover * 64.f)));
    for (int i = 0; i < 3; i++)
        mix(int(std::lround(zoomZoneHover[i] * 64.f)));
    uint64_t hoverHash = 0, pressHash = 0;
    for (const auto &kv : hoverAlpha)
        if (!isDockHitId(kv.first))
            hoverHash += uint64_t(kv.first) * 1315423911ull + uint64_t(std::lround(kv.second * 64.f));
    for (const auto &kv : pressAlpha)
        if (!isDockHitId(kv.first))
            pressHash += uint64_t(kv.first) * 2654435761ull + uint64_t(std::lround(kv.second * 64.f));
    mix(hoverHash);
    mix(pressHash);
    mix(int(dock.mode));
    mix(int(dockProgress * 2000));
    mix(int(dock.blockH * 4));
    mix(editing);
    if (editing) {
        mix(editor.value.size());
        for (wchar_t c : editor.value)
            mix(uint64_t(c));
        mix(editor.composition.size());
        for (wchar_t c : editor.composition)
            mix(uint64_t(c));
        mix(editor.caret);
        mix(editor.anchor);
        mix(editor.error ? 1 : 0);
    }
    mix(dialog);
    mix(thumbMenu);
    mix(effectPicker ? 1 : 0);
    mix(exportMenu ? 1 : 0);
    mix(settings ? 1 : 0);
    mix(settingScroll);
    mix(captureKey);
    mix(cropping ? 1 : 0);
    mix(comparing ? 1 : 0);
    mix(tooltipVisible ? 1 : 0);
    mix(busy ? 1 : 0);
    mix(jobKind);
    mix(progress);
    mix(total);
    mix(toast.empty() ? 0 : 1);
    if (!toast.empty())
        for (wchar_t c : toast)
            mix(uint64_t(c));
    mixf(selection.x);
    mixf(selection.y);
    mixf(selection.w);
    mixf(selection.h);
    mix(aspect);
    mix(isDockHitId(hover) ? 0 : hover);
    mix(isDockHitId(pressed) ? 0 : pressed);
    mix(drawing ? 1 : 0);
    mix(panning ? 1 : 0);
    mix(selecting ? 1 : 0);
    mix(sourceAlpha ? 1 : 0);
    mix(views.size());
    bool ring = doc() && !cropping && !busy && !settings && has(imageRect, mouseX, mouseY) &&
                hover == 0 && !panning && !space && !drawing;
    mix(ring ? int(mouseX * 4) : 0);
    mix(ring ? int(mouseY * 4) : 0);
    return h;
}
void App::settingsDraw() {
    fill(R(0, 0, W, H), 0x000000, .28f);
    float w = 600, h = std::min(660.f, H - 80), x = (W - w) / 2, y = (H - h) / 2;
    glassPanel(R(x, y, w, h), 24);
    text(L"设置", R(x + 26, y + 20, w - 70, 32), 22, fg(), true);
    iconButton(SettingsClose, R(x + w - 54, y + 18, 32, 32), 0xe8bb, L"关闭 · Esc");
    text(L"外观与导出", R(x + 26, y + 66, 220, 26), 12, muted(), true);
    button(Theme, R(x + 24, y + 100, 268, 32),
           theme == 0   ? L"外观 · 跟随系统"
           : theme == 1 ? L"外观 · 浅色模式"
                        : L"外观 · 深色模式",
           L"切换外观");
    button(Format, R(x + 308, y + 100, 268, 32), jpeg ? L"默认导出 · JPEG" : L"默认导出 · PNG",
           L"切换默认导出格式");
    text(L"导出始终清理原图的 EXIF / GPS 等元数据", R(x + 26, y + 140, w - 52, 26), 11, muted());
    line(x + 26, y + 182, x + w - 26, y + 182, muted(), .18f);
    text(L"应用内快捷键", R(x + 26, y + 194, 240, 28), 14, fg(), true);
    text(L"点击右侧按键即可修改；Esc 取消录入", R(x + 26, y + 222, w - 52, 25), 11, muted());
    float listTop = y + 258, listBottom = y + h - 68;
    int count = std::max(1, int((listBottom - listTop) / 33));
    settingScroll = std::clamp(settingScroll, 0, std::max(0, int(keys.size()) - count));
    for (int j = 0; j < count && j + settingScroll < int(keys.size()); j++) {
        int i = j + settingScroll;
        float yy = listTop + j * 33;
        if (j % 2 == 0)
            fill(R(x + 20, yy, w - 40, 32), dark ? 0xffffff : 0x334477, .025f, 7);
        text(keys[i].label, R(x + 32, yy, 280, 32), 12);
        button(KeyBase + i, R(x + 338, yy + 2, 224, 28),
               captureKey == i ? L"请按下新的组合键…" : keyLabel(keys[i]), L"更改快捷键", true,
               captureKey == i);
    }
    iconButton(Help, R(x + 240, y + h - 52, 32, 30), 0xe897, L"使用指南 · F1");
    text(L"滚轮查看更多快捷键", R(x + 26, y + h - 52, 230, 30), 11, muted());
    button(ResetKeys, R(x + w - 174, y + h - 52, 148, 30), L"恢复默认快捷键", L"恢复全部快捷键");
}
void App::drawThumbMenu() {
    if (thumbMenu < 0 || thumbMenu >= int(docs.size()))
        return;
    float w = 180.f, rowH = 34.f, h = rowH * 2.f + 12.f;
    float x = std::clamp(thumbMenuX - w * .5f, 12.f, W - w - 12.f);
    float y = thumbMenuY - h - 10.f;
    if (y < TopY + TopH + 8.f)
        y = std::min(H - h - 12.f, thumbMenuY + 12.f);
    DRect panel = R(x, y, w, h);
    glassPanel(panel, 13, true);
    const wchar_t *labels[2] = {L"导出这张图片", L"从列表移除"};
    const wchar_t icons[2] = {0xe898, 0xe74d};
    for (int i = 0; i < 2; i++) {
        DRect row = R(panel.left + 6.f, panel.top + 6.f + i * rowH, w - 12.f, rowH);
        float rowHov = hoverAmount(720 + i);
        unsigned fgCol = i == 1 ? (dark ? 0xff7b85 : 0xc93b47) : fg();
        if (rowHov > .005f)
            fill(row, i == 1 ? (dark ? 0xff5a66 : 0xd64852) : (dark ? 0xffffff : 0x0A84FF),
                 (i == 1 ? .14f : (dark ? .08f : .10f)) * rowHov, 8);
        glyph(icons[i], R(row.left + 9.f, row.top + (rowH - 15.f) * .5f, 15.f, 15.f), 14.5f, fgCol);
        text(labels[i], R(row.left + 31.f, row.top, width(row) - 38.f, rowH), 13.f, fgCol, false,
             false, false);
        registerHit(720 + i, row, labels[i], true);
    }
}
void App::drawDialogs() {
    if (!dialog)
        return;
    hits.clear();
    fill(R(0, 0, W, H), 0x000000, .30f);
    bool importKind = dialog == 1;
    bool confirmKind = dialog == 2;
    float pw = dialog == 3 ? 520.f : 452.f;
    // Wrap the message first so the panel grows with the content instead of clipping it.
    float textWidth = pw - 48.f;
    std::vector<std::wstring> lines;
    size_t start = 0;
    while (start <= dialogText.size()) {
        size_t nl = dialogText.find(L'\n', start);
        if (nl == std::wstring::npos)
            nl = dialogText.size();
        std::wstring paragraph = dialogText.substr(start, nl - start);
        std::wstring line;
        float width = 0;
        for (wchar_t c : paragraph) {
            float cw = c >= 0x2E80 ? 12.6f : 6.9f;
            if (width + cw > textWidth && !line.empty()) {
                lines.push_back(line);
                line.clear();
                width = 0;
            }
            line.push_back(c);
            width += cw;
        }
        if (!line.empty())
            lines.push_back(line);
        if (nl == dialogText.size())
            break;
        start = nl + 1;
    }
    if (lines.empty())
        lines.push_back(L"");
    float ph = 50.f + lines.size() * 22.f + 76.f;
    if (!dialogError.empty())
        ph += 24.f;
    ph = std::min(ph, H - 80.f);
    DRect p = R((W - pw) * .5f, (H - ph) * .5f - 10, pw, ph);
    glassPanel(p, 22, true);
    fill(p, dark ? 0x1a1d24 : 0xffffff, dark ? .12f : .22f, 22);
    text(dialogTitle, R(p.left + 24, p.top + 16, pw - 48, 28), 15, fg(), true, false, false);
    float y = p.top + 50;
    for (auto &line : lines) {
        text(line, R(p.left + 24, y, textWidth, 22), 12.5f, muted(), false, false, false);
        y += 22;
    }
    if (!dialogError.empty()) {
        text(dialogError, R(p.left + 24, y + 2, textWidth, 22), 12,
             dark ? 0xf09aa2 : 0xb04350);
    }
    float bh = 32, by = p.bottom - 18 - bh;
    auto button = [&](DRect r, const wchar_t *label, bool primary, int id) {
        if (primary) {
            fill(r, 0x0A84FF, 1, 9);
            text(label, r, 12, 0xffffff, true, true);
        } else {
            fill(r, dark ? 0xffffff : 0x000000, dark ? .08f : .055f, 9);
            outline(r, dark ? 0xffffff : 0x000000, dark ? .14f : .10f, .7f, 9);
            text(label, r, 12, fg(), false, true);
        }
        registerHit(id, r, L"", true);
    };
    if (importKind) {
        DRect append = R(p.right - 24 - 84, by, 84, bh);
        DRect replace = R(append.left - 8 - 78, by, 78, bh);
        DRect cancel = R(replace.left - 8 - 76, by, 76, bh);
        button(cancel, L"取消", false, 802);
        button(replace, L"替换", false, 801);
        button(append, L"追加", true, 800);
    } else if (confirmKind) {
        float primaryW = std::max(84.f, 30.f + 13.f * float(dialogPrimary.size()));
        DRect go = R(p.right - 24 - primaryW, by, primaryW, bh);
        DRect cancel = R(go.left - 8 - 76, by, 76, bh);
        button(cancel, L"取消", false, 802);
        button(go, dialogPrimary.c_str(), true, 800);
    } else {
        DRect ok = R(p.right - 24 - 78, by, 78, bh);
        button(ok, L"确定", true, 800);
    }
}
void App::overlay() {
    hits.clear();
    if (!doc()) {
        fill(R(0, 0, W, H), dark ? 0x121318 : 0xf2f4f8, 1);
        float cx = W * .5f, cy = H * .5f - 6;
        DRect ir = R(cx - 46, cy - 114, 92, 92);
        if (dark)
            softShadow(ir, 20.f, 1.f, 4.f, 10.f, .32f, 12, 0x060913);
        else {
            softShadow(ir, 20.f, 1.f, 5.f, 14.f, .075f, 22, 0x162038);
            softShadow(ir, 20.f, 1.f, 1.2f, 3.f, .030f, 6, 0x162038);
        }
        if (iconBitmap) {
            ComPtr<ID2D1RoundedRectangleGeometry> g;
            d2factory->CreateRoundedRectangleGeometry(D2D1::RoundedRect(ir, 20, 20), &g);
            dc->PushLayer(D2D1::LayerParameters(D2D1::InfiniteRect(), g.Get()), nullptr);
            drawImage(iconBitmap.Get(), ir);
            dc->PopLayer();
        }
        outline(R(ir.left + .5f, ir.top + .5f, width(ir) - 1.f, height(ir) - 1.f), fg(),
                dark ? .14f : .07f, .75f, 19.5f);
        text(L"拖放图片或文件夹到此处开始打码", R(cx - 320, cy - 4, 640, 34), 21.f, fg(), true, true);
        text(L"支持拖入单张、多张图片或整个文件夹", R(cx - 300, cy + 34, 600, 26), 13.5f, muted(), false,
             true);
        DRect open = R(cx - 160, cy + 80, 152, 40), paste = R(cx + 8, cy + 80, 152, 40);
        auto homeBtn = [&](int id, DRect b, wchar_t icon, unsigned iconColor, const std::wstring &label,
                           const std::wstring &tip) {
            float hAmt = !busy ? hoverAmount(id) : 0.f;
            float pAmt = !busy ? pressAmount(id) : 0.f;
            DRect db = b;
            if (pAmt > .005f) {
                float s = 1.f - .03f * pAmt;
                float cxB = (b.left + b.right) * .5f, cyB = (b.top + b.bottom) * .5f;
                db = R(cxB - width(b) * s * .5f, cyB - height(b) * s * .5f, width(b) * s,
                       height(b) * s);
            }
            glassPanel(db, height(db) * .5f, true);
            if (hAmt > .005f || pAmt > .005f)
                fill(db, dark ? 0xffffff : 0x000000,
                     (dark ? .07f : .045f) * hAmt + .04f * pAmt, height(db) * .5f);
            float lw = measureText(label, 13.5f, true);
            float gw = 17.f + 7.f + lw;
            float gx = db.left + (width(db) - gw) * .5f;
            glyph(icon, R(gx, db.top + (height(db) - 17.f) * .5f, 17.f, 17.f), 17.f, iconColor);
            text(label, R(gx + 24.f, db.top, lw + 6.f, height(db)), 13.5f, fg(), true);
            registerHit(id, b, tip, !busy);
        };
        homeBtn(Open, open, 0xe8b7, 0x0A84FF, L"打开图片…", L"打开图片 · Ctrl+O");
        homeBtn(Paste, paste, 0xe77f, muted(), L"粘贴剪贴板", L"粘贴图片 · Ctrl+V");
        topbar();
        if (exportMenu)
            drawExportMenu();
        if (dialog)
            drawDialogs();
        if (busy) {
            hits.clear();
            DRect r = R(W / 2 - 200, H / 2 - 65, 400, 130);
            glassPanel(r, 22);
            text(L"正在读取图片…", R(r.left + 20, r.top + 18, 360, 32), 15, fg(), true, true);
            text(std::to_wstring(progress) + L" / " + std::to_wstring(total),
                 R(r.left + 20, r.top + 55, 360, 25), 12, muted(), false, true);
            fill(R(r.left + 35, r.top + 99, 330, 3), muted(), .15f, 2);
            fill(R(r.left + 35, r.top + 99, total ? 330.f * progress / total : 20.f, 3), 0x0A84FF, 1,
                 2);
        }
        return;
    }
    topbar();
    controls();
    if (dock.shown)
        dockLayer(false);
    if (!cropping && !busy && !settings && !dialog && thumbMenu < 0 && has(imageRect, mouseX, mouseY) &&
        hover == 0 && !panning && !space) {
        float sourceVisibleW = doc()->state.crop.w * doc()->pixelW;
        if (doc()->state.turns % 2)
            sourceVisibleW = doc()->state.crop.h * doc()->pixelH;
        float radius = brushDiameterPx() * width(imageRect) / sourceVisibleW / 2;
        if (tool != Tool::Rectangle) {
            ink->SetColor(C(0x000000, .7f));
            dc->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(mouseX, mouseY), radius + 1, radius + 1),
                            ink.Get(), 1);
            ink->SetColor(C(0xffffff, .95f));
            dc->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(mouseX, mouseY), radius, radius), ink.Get(), 1);
        }
    }
    if (drawing && tool == Tool::Rectangle) {
        outline(R(std::min(mouseX, downX), std::min(mouseY, downY), std::abs(mouseX - downX),
                  std::abs(mouseY - downY)),
                0xffffff, .95f, 1);
    }
    if (!toast.empty() && now() < toastUntil) {
        float tw = std::min(560.f, measureText(toast, 12, true) + 32.f);
        DRect r = R((W - tw) * .5f, dock.controls.top - 10 - 32, tw, 32);
        glassPanel(r, 16, true);
        text(toast, r, 12, fg(), true, true);
    }
    bool usefulTip = hover == Undo || hover == Redo || hover == Clear || hover == Compare ||
                     hover == Theme || hover == Crop || hover == Export || hover == Open ||
                     hover == Home || hover == Settings;
    if (usefulTip && !effectPicker && !exportMenu && thumbMenu < 0 && !tooltip.empty() &&
        !drawing && !panning && !pressed && now() > hoverAt + 650 && !settings && !editing &&
        !dialog) {
        float tw = std::min(420.f, measureText(tooltip, 11, false) + 22.f);
        float x = std::clamp(mouseX - tw / 2, 8.f, W - tw - 8);
        float y = mouseY > H / 2 ? std::max(6.f, mouseY - 42) : mouseY + 26;
        glassPanel(R(x, y, tw, 29), 9);
        text(tooltip, R(x + 9, y, tw - 18, 29), 11, fg(), false, true);
    }
    if (effectPicker && !settings && !busy) {
        DRect anchor = {};
        for (const auto &hit : hits)
            if (hit.id == EffectMenu) {
                anchor = hit.r;
                break;
            }
        float pw = 158.f, rowH = 36.f;
        DRect panel = R(anchor.left - 8, anchor.top - (rowH * 3.f + 12.f + 10.f), pw, rowH * 3.f + 12.f);
        glassPanel(panel, 14, true);
        const wchar_t *labels[] = {L"马赛克", L"高斯模糊", L"纯色遮挡"};
        for (int i = 0; i < 3; i++) {
            DRect row = R(panel.left + 6, panel.top + 6 + i * rowH, pw - 12.f, rowH);
            bool active = int(doc()->state.effect) == i;
            float rowHov = hoverAmount(600 + i);
            if (active)
                fill(row, 0x0A84FF, dark ? .24f : .10f, 8);
            else if (rowHov > .005f)
                fill(row, dark ? 0xffffff : 0x2a3346, .06f * rowHov, 8);
            float ix = row.left + 10.f, rcy = (row.top + row.bottom) * .5f;
            if (i == 0) {
                for (int gy = 0; gy < 3; gy++)
                    for (int gx = 0; gx < 3; gx++)
                        if ((gx + gy) % 2 == 0)
                            fill(R(ix + gx * 3.8f, rcy - 5.2f + gy * 3.8f, 2.8f, 2.8f), fg(), .85f,
                                 .7f);
            } else if (i == 1) {
                fill(R(ix + 1, rcy - 5.5f, 10, 10), fg(), .18f, 5.f);
                fill(R(ix + 2, rcy - 4.5f, 8, 8), fg(), .30f, 4.f);
                fill(R(ix + 3, rcy - 3.5f, 6, 6), fg(), .55f, 3.f);
            } else
                fill(R(ix, rcy - 5.5f, 11, 11), fg(), .85f, 2.4f);
            text(labels[i], R(ix + 18.f, row.top, width(row) - 46.f, rowH), 13.f, fg(), active);
            if (active) {
                lineRound(row.right - 20.f, rcy, row.right - 16.5f, rcy + 3.5f, 0x0A84FF, 1.f, 1.8f);
                lineRound(row.right - 16.5f, rcy + 3.5f, row.right - 11.f, rcy - 3.5f, 0x0A84FF, 1.f,
                          1.8f);
            }
            registerHit(600 + i, row, L"仅用于之后的笔迹");
        }
    }
    if (editing) {
        positionEditor();
        drawEditor();
    }
    if (thumbMenu >= 0)
        drawThumbMenu();
    if (dialog)
        drawDialogs();
    if (settings) {
        hits.clear();
        settingsDraw();
    }
    if (busy && jobKind != 3) {
        hits.clear();
        fill(R(0, 0, W, H), 0x000000, .25f);
        DRect r = R(W / 2 - 200, H / 2 - 65, 400, 130);
        glassPanel(r, 22);
        text(jobKind == 1   ? L"正在读取图片…"
             : jobKind == 2 ? L"正在导出原分辨率图片…"
                            : L"正在加载图片…",
             R(r.left + 20, r.top + 18, 360, 32), 15, fg(), true, true);
        text(std::to_wstring(progress) + L" / " + std::to_wstring(total),
             R(r.left + 20, r.top + 55, 360, 25), 12, muted(), false, true);
        fill(R(r.left + 35, r.top + 99, 330, 3), muted(), .15f, 2);
        fill(R(r.left + 35, r.top + 99, total ? 330.f * progress / total : 20.f, 3), 0x0A84FF, 1, 2);
    }
}
void App::paint() {
    auto start = std::chrono::steady_clock::now();
    bool wasPreviewDirty = previewDirty;
    if (previewDirty) {
        previewDirty = false;
        refresh();
    }
    if (!dc || IsIconic(hwnd))
        return;
    computeLayout();
    DRect next = currentImageRect();
    if (next.left != sceneImageRect.left || next.top != sceneImageRect.top ||
        next.right != sceneImageRect.right || next.bottom != sceneImageRect.bottom)
        sceneDirty = true;
    bool canPartial = headless || backBufferSync == 0;
    // While the pill/dock morph is running only the bottom stack moves, so repaint that
    // band instead of the whole window: the top bar and the canvas are untouched.
    bool dockBand = canPartial && !sceneDirty && !wasPreviewDirty && dock.shown && dockAnimating &&
                    !fastScene && !editing && !settings && !busy && !effectPicker && !exportMenu &&
                    !dialog && thumbMenu < 0 && !cropping && !drawing && !panning && !selecting &&
                    !comparing && (toast.empty() || now() > toastUntil);
    if (dockBand) {
        if (dock.mode != DockLayout::Expanded)
            buildDockBuffer();
        paintDockBand();
        bandFrames++;
        lastFrameCpuMs =
            std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - start).count();
        frameCount++;
        return;
    }
    uint64_t hash = stateHash();
    // A pure dock-hover frame only changes pixels inside the filmstrip band; every other
    // state change (including tooltips and the pill morph) takes the full path.
    bool partial = canPartial && !sceneDirty && !wasPreviewDirty && hash == lastChromeHash &&
                   dock.shown && dockSettled &&
                   (dockHoverAnim || pillHover > .005f || pillVel != 0) && !editing && !settings &&
                   !busy && !effectPicker && !exportMenu && !drawing && !panning && !selecting &&
                   !cropping && !dialog && thumbMenu < 0 && now() > quietUntil &&
                   (dock.mode == DockLayout::Expanded || dockBuffer != nullptr);
    if (partial) {
        paintPartial();
        partialFrames++;
        lastFrameCpuMs =
            std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - start).count();
        frameCount++;
        return;
    }
    if (sceneDirty || wasPreviewDirty || hash != lastChromeHash)
        backBufferSync = 2;
    lastChromeHash = hash;
    fullFrames++;
    dc->SetTransform(D2D1::Matrix3x2F::Identity());
    HRESULT hr = S_OK;
    if (sceneDirty) {
        dc->SetTarget(scene.Get());
        dc->BeginDraw();
        sceneDraw();
        hr = dc->EndDraw();
        if (SUCCEEDED(hr) && !fastScene) {
            dc->SetTarget(blurInput.Get());
            dc->BeginDraw();
            dc->DrawBitmap(scene.Get(), R(0, 0, W * BlurScale, H * BlurScale), 1,
                           D2D1_INTERPOLATION_MODE_LINEAR);
            hr = dc->EndDraw();
        }
        if (SUCCEEDED(hr) && !fastScene) {
            dc->SetTarget(blurredScene.Get());
            dc->BeginDraw();
            dc->DrawImage(saturate ? saturate.Get() : blur.Get());
            hr = dc->EndDraw();
        }
        sceneDirty = false;
        sceneImageRect = next;
        sceneBuildCount++;
        if (!fastScene)
            buildLuma();
        dockBufferKey = 0;
    }
    if (SUCCEEDED(hr) && dock.mode != DockLayout::Expanded && dock.shown)
        buildDockBuffer();
    if (SUCCEEDED(hr)) {
        dc->SetTarget(target.Get());
        dc->BeginDraw();
        dc->DrawBitmap(scene.Get(), R(0, 0, W, H), 1, D2D1_INTERPOLATION_MODE_LINEAR);
        overlay();
        hr = dc->EndDraw();
    }
    lastFrameCpuMs =
        std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - start).count();
    frameCount++;
    if (SUCCEEDED(hr) && swap) {
        hr = swap->Present(1, 0);
        if (SUCCEEDED(hr) && backBufferSync > 0)
            backBufferSync--;
    }
    if (hr == D2DERR_RECREATE_TARGET || hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET) {
        dropGraphics();
        graphics();
        sceneDirty = true;
        InvalidateRect(hwnd, nullptr, FALSE);
    } else
        check(hr, "Draw window");
}
void App::paintDockBand() {
    float top = std::clamp(H - (OtherBottomPad + ExpandedH + StackGap + ControlsH + 34.f), 0.f, H);
    DRect region = R(0, top, W, H - top);
    partialRegion = region;
    dc->SetTransform(D2D1::Matrix3x2F::Identity());
    dc->SetTarget(target.Get());
    dc->BeginDraw();
    dc->PushAxisAlignedClip(region, D2D1_ANTIALIAS_MODE_ALIASED);
    dc->DrawBitmap(scene.Get(), R(0, 0, W, H), 1, D2D1_INTERPOLATION_MODE_LINEAR);
    // Bottom-stack hit rectangles move with the morph; toolbar hits above stay valid.
    hits.erase(std::remove_if(hits.begin(), hits.end(),
                              [&](const Hit &h) { return (h.r.top + h.r.bottom) * .5f > top; }),
               hits.end());
    controls();
    if (dock.shown)
        dockLayer(false);
    dc->PopAxisAlignedClip();
    HRESULT hr = dc->EndDraw();
    if (SUCCEEDED(hr) && swap)
        hr = swap->Present(1, 0);
    if (hr == D2DERR_RECREATE_TARGET || hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET) {
        dropGraphics();
        graphics();
        sceneDirty = true;
        InvalidateRect(hwnd, nullptr, FALSE);
    } else
        check(hr, "Draw dock morph frame");
}
void App::paintPartial() {
    bool expanded = dock.mode == DockLayout::Expanded;
    DRect region;
    if (expanded) {
        float top = std::max(dock.row.top, dock.tilesBottom - Tile * 1.22f - 8.f - 3.5f);
        region = R(dock.row.left - 14, top, width(dock.row) + 28, dock.blockBottom + 8 - top);
    } else {
        float top = dock.controls.top - 18;
        float left = std::min(dock.controls.left, dock.panel.left) - 20;
        float right = std::max(dock.controls.right, dock.panel.right) + 20;
        if (dock.mode == DockLayout::Pill) {
            left = std::min(left, dock.pill.left - 20);
            right = std::max(right, dock.pill.right + 20);
        }
        float bottom = std::min(H, dock.blockBottom + 18);
        region = R(left, top, right - left, bottom - top);
    }
    partialRegion = region;
    dc->SetTransform(D2D1::Matrix3x2F::Identity());
    dc->SetTarget(target.Get());
    dc->BeginDraw();
    dc->PushAxisAlignedClip(region, D2D1_ANTIALIAS_MODE_ALIASED);
    dc->DrawBitmap(scene.Get(), R(0, 0, W, H), 1, D2D1_INTERPOLATION_MODE_LINEAR);
    hitsLocked = true;
    if (!expanded)
        controls();
    dockLayer(true);
    hitsLocked = false;
    dc->PopAxisAlignedClip();
    HRESULT hr = dc->EndDraw();
    if (SUCCEEDED(hr) && swap)
        hr = swap->Present(1, 0);
    if (hr == D2DERR_RECREATE_TARGET || hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET) {
        dropGraphics();
        graphics();
        sceneDirty = true;
        InvalidateRect(hwnd, nullptr, FALSE);
    } else
        check(hr, "Draw dock frame");
}
void App::refresh(bool reset) {
    sceneDirty = true;
    if (!doc() || !source) {
        preview.reset();
        imageBitmap.Reset();
        InvalidateRect(hwnd, nullptr, FALSE);
        return;
    }
    if (reset)
        renderer->reset();
    preview = std::make_shared<Image>(renderer->render(*source, doc()->state, 1600,
                                                       drawing && tool != Tool::Rectangle ? &live : nullptr,
                                                       comparing, doc()->pixelW, doc()->pixelH));
    if (comparing || cropping) {
        imageBitmap = bitmap(*preview);
    } else {
        if (views.size() != docs.size())
            views.resize(docs.size());
        auto &view = views[index];
        if (view && view->GetPixelSize().width == UINT(preview->w) &&
            view->GetPixelSize().height == UINT(preview->h))
            check(view->CopyFromMemory(nullptr, preview->pixels.data(), preview->w * 4),
                  "Update canvas texture");
        else
            view = bitmap(*preview);
        imageBitmap = view;
        if (!drawing) {
            doc()->displayPreview = preview;
            doc()->thumbnail = resize(*preview, 192);
            if (index >= 0 && index < int(tiles.size()))
                tiles[index] = tileTexture(doc()->thumbnail);
        }
    }
    InvalidateRect(hwnd, nullptr, FALSE);
}
