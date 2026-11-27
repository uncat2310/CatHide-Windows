#pragma once
#include <fstream>
#include <numeric>
static Image readTarget(App &a) {
    a.dc->SetTarget(nullptr);
    ComPtr<ID2D1Bitmap1> readback;
    auto properties =
        D2D1::BitmapProperties1(D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                                D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_IGNORE));
    check(a.dc->CreateBitmap(a.target->GetPixelSize(), nullptr, 0, &properties, &readback),
          "Create readback");
    check(readback->CopyFromBitmap(nullptr, a.target.Get(), nullptr), "Copy offscreen surface");
    D2D1_MAPPED_RECT mapped;
    check(readback->Map(D2D1_MAP_OPTIONS_READ, &mapped), "Read offscreen pixels");
    auto dim = readback->GetPixelSize();
    Image out(dim.width, dim.height);
    for (UINT y = 0; y < dim.height; y++)
        memcpy(out.pixels.data() + size_t(y) * dim.width, mapped.bits + size_t(y) * mapped.pitch,
               dim.width * 4);
    readback->Unmap();
    a.dc->SetTarget(a.target.Get());
    return out;
}
static Image readOffscreen(App &a) {
    a.paint();
    return readTarget(a);
}
static int runHeadlessDiagnostics(HINSTANCE instance, const std::wstring &destination,
                                  const std::wstring &fixtures) {
    fs::create_directories(destination);
    std::ofstream report{fs::path(destination) / L"report.txt"};
    HWND window = nullptr;
    try {
        App a;
        a.headless = true;
        a.W = 1060;
        a.H = 780;
        WNDCLASSW definition = {};
        definition.lpfnWndProc = MainProc;
        definition.hInstance = instance;
        definition.lpszClassName = L"CatHideOffscreenTests";
        RegisterClassW(&definition);
        window = CreateWindowExW(0, definition.lpszClassName, L"", WS_POPUP, 0, 0, 1, 1, nullptr,
                                 nullptr, instance, &a);
        if (!window)
            throw std::runtime_error("Cannot create hidden test message target");
        auto require = [&](bool condition, const char *name) {
            if (!condition)
                throw std::runtime_error(name);
            report << "PASS: " << name << "\n";
        };
        auto save = [&](const wchar_t *name) {
            saveImage(readOffscreen(a), (fs::path(destination) / name).wstring(), false);
        };
        auto luminance = [](double v) {
            v /= 255;
            return v <= .04045 ? v / 12.92 : std::pow((v + .055) / 1.055, 2.4);
        };
        auto rgbL = [&](double r, double g, double b) {
            return .2126 * luminance(r) + .7152 * luminance(g) + .0722 * luminance(b);
        };
        auto contrast = [&](double x, double y) {
            return (std::max(x, y) + .05) / (std::min(x, y) + .05);
        };
        double worstPrimary = 100, worstSecondary = 100;
        for (int bg = 0; bg <= 255; bg++) {
            double b = bg / 255.0;
            for (int theme = 0; theme < 2; theme++) {
                bool isDark = theme == 1;
                double veil = isDark ? std::clamp((b - .28) / std::max(.06, b), .06, .80)
                                     : std::clamp((.60 - b) / std::max(.06, 1 - b), .05, .74);
                double panel = isDark ? (1 - veil) * b : veil + (1 - veil) * b;
                double panelL = luminance(panel * 255);
                double primaryL = isDark ? rgbL(240, 241, 245) : rgbL(28, 33, 43);
                double secondaryL = isDark ? rgbL(154, 160, 175) : rgbL(69, 74, 88);
                worstPrimary = std::min(worstPrimary, contrast(panelL, primaryL));
                worstSecondary = std::min(worstSecondary, contrast(panelL, secondaryL));
            }
        }
        require(worstPrimary >= 4.5, "Glass veil keeps primary text at 4.5:1 over black..white");
        require(worstSecondary >= 3.0, "Glass veil keeps secondary text at 3:1 over black..white");
        report << "Worst-case veil contrast: primary=" << worstPrimary
               << ":1 secondary=" << worstSecondary << ":1\n";

        a.import({fixtures});
        uint64_t deadline = now() + 60000;
        while (a.busy && now() < deadline) {
            MSG message;
            while (PeekMessageW(&message, nullptr, 0, 0, PM_REMOVE)) {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            Sleep(1);
        }
        require(!a.busy && a.docs.size() >= 2, "Actual WIC fixture queue imported without visible UI");
        a.dockProgress = 1;
        a.dockVel = 0;
        a.paint();
        save(L"01-light.png");
        std::vector<int> ids = {Home,   Open,     Export,   Rename,   Undo,     Redo,      Clear,
                                Crop,   Compare,  Theme,    Minimize, Maximize, Close};
        for (int id : ids) {
            auto hit = std::find_if(a.hits.begin(), a.hits.end(),
                                    [&](const Hit &h) { return h.id == id; });
            require(hit != a.hits.end() && std::abs((hit->r.top + hit->r.bottom) / 2 - 36) < .01f,
                    "Top-bar controls share the same center baseline");
        }
        // Mac expanded filmstrip: no container, centred row, controls above it.
        require(a.dock.mode == DockLayout::Expanded, "Fit zoom shows the expanded filmstrip");
        require(std::abs((a.dock.row.left + a.dock.row.right) / 2 - a.W / 2) < .01f,
                "Expanded filmstrip is horizontally centred");
        require(a.dock.row.bottom <= a.H - 6 + .01f, "Expanded filmstrip stays inside the window");
        require(a.dock.controls.bottom <= a.dock.row.top - 2 + .01f,
                "Control pill never overlaps the filmstrip");
        require(std::abs((a.dock.controls.left + a.dock.controls.right) / 2 - a.W / 2) < .01f,
                "Control pill is centred");
        require(a.dock.tilesBottom <= a.dock.row.bottom && a.dock.stripX > a.dock.row.left,
                "Tiles are laid out inside the filmstrip row");
        auto thumbHit = std::find_if(a.hits.begin(), a.hits.end(),
                                     [&](const Hit &h) { return h.id >= ThumbBase; });
        require(thumbHit != a.hits.end(), "Filmstrip tiles are interactive");
        require(thumbHit->r.left >= a.dock.row.left && thumbHit->r.right <= a.dock.row.right,
                "Tile hit rectangles stay inside the filmstrip row");
        // Mac Dock magnification: 1.22x with a raised-cosine falloff and 8px lift.
        a.move(a.dock.stripX + 27, a.dock.tilesBottom - 27);
        require(a.hover == ThumbBase + a.dock.start, "Tile hit rectangle matches the drawn layout");
        for (int i = 0; i < 900; i++)
            a.isAnimated();
        require(a.waves[a.dock.start] > .95f, "Hovered tile reaches full Dock magnification");
        if (a.dock.start + 1 < int(a.waves.size()))
            require(a.waves[a.dock.start] > a.waves[a.dock.start + 1],
                    "Magnification falls off towards the neighbours");
        a.tooltipVisible = false;
        a.paint();
        save(L"06-strip-hover.png");

        {
            std::wstring origExt = fs::path(a.doc()->name).extension().wstring();
            a.beginEdit(Rename);
            a.editText(L"report.v2.final");
            require(a.finishEdit(false) && a.doc()->name == L"report.v2.final" + origExt &&
                        a.doc()->customName,
                    "Rename preserves dotted stem");
            require(exportStem(*a.doc()) == L"report.v2.final",
                    "Custom rename omits _cathide suffix");
        }
        {
            Document autoNamed;
            autoNamed.name = L"report.v2.final.jpg";
            require(exportStem(autoNamed) == L"report.v2.final_cathide",
                    "Unrenamed export keeps _cathide suffix");
        }
        a.beginEdit(Rename);
        a.editText(L"中文标题与玻璃控件");
        save(L"02-title-edit.png");
        require(a.editor.value == L"中文标题与玻璃控件", "Unicode in-place filename text");
        require(a.finishEdit(false), "Filename commit");
        a.docs[a.index].name = L"cheongsam_girl_artwork_with_a_really_long_name.png";
        a.beginEdit(Rename);
        a.paint();
        save(L"21-rename-long.png");
        a.finishEdit(true);
        a.docs[a.index].name = L"中文标题与玻璃控件.png";
        a.paint();
        a.beginEdit(Size);
        a.editText(L"80");
        save(L"03-size-edit.png");
        require(a.finishEdit(false) && a.brushSize == 80, "In-place brush value commit");
        a.beginEdit(Size);
        a.editText(L"120");
        require(a.finishEdit(false) && a.brushSize == 120, "Brush max 120 accepted");
        a.command(Larger);
        require(a.brushSize == 120, "Brush Larger stays clamped at 120");
        for (const wchar_t *badSize : {L"121", L"200", L"9999"}) {
            a.beginEdit(Size);
            a.editText(badSize);
            require(!a.finishEdit(false) && a.editor.error,
                    "Out-of-range numeric input stays in the same control");
            a.finishEdit(true);
        }
        a.tool = Tool::Rectangle;
        float rectBrushBefore = a.brushSize;
        a.command(Smaller);
        a.command(Larger);
        require(a.brushSize == rectBrushBefore, "Brush shortcuts do not change size in rectangle mode");
        a.tool = Tool::Brush;
        require(GetWindow(window, GW_CHILD) == nullptr,
                "No native EDIT child or popup text field is created");
        a.effectPicker = true;
        a.paint();
        save(L"04-effect-picker.png");
        a.effectPicker = false;
        a.exportMenu = true;
        save(L"05-export-menu.png");
        a.exportMenu = false;
        a.dark = true;
        a.sceneDirty = true;
        save(L"05-dark.png");
        a.dark = false;
        a.sceneDirty = true;
        a.paint();

        // Segmented controls preview while dragging and commit only on release.
        a.tool = Tool::Brush;
        a.toolPos = 0;
        a.paint();
        DRect brushSeg = {}, eraserSeg = {};
        for (auto &h : a.hits) {
            if (h.id == Brush)
                brushSeg = h.r;
            if (h.id == Eraser)
                eraserSeg = h.r;
        }
        require(brushSeg.right > brushSeg.left && eraserSeg.right > eraserSeg.left,
                "Tool segments expose hit rectangles");
        float segY = (brushSeg.top + brushSeg.bottom) * .5f;
        a.down((brushSeg.left + brushSeg.right) * .5f, segY, false);
        a.move((eraserSeg.left + eraserSeg.right) * .5f, segY);
        require(a.tool == Tool::Brush, "Dragging the tool control previews without committing");
        a.paint();
        save(L"16-drag-lens.png");
        a.up((eraserSeg.left + eraserSeg.right) * .5f, segY);
        require(a.tool == Tool::Eraser, "Releasing the tool control commits the nearest segment");

        // Thumbnail scrubbing switches live while dragging and settles smoothly on release.
        a.tool = Tool::Brush;
        a.paint();
        std::vector<DRect> thumbRects;
        for (auto &h : a.hits)
            if (h.id >= ThumbBase && h.id < ThumbBase + int(a.docs.size()))
                thumbRects.push_back(R(h.r.left + 8, h.r.top + 8, 24, 24));
        require(thumbRects.size() >= 2, "At least two thumbnails for the scrub test");
        int scrubBefore = a.index;
        DRect from = thumbRects[0], to = thumbRects[1];
        int targetIndex = int(std::find_if(a.hits.begin(), a.hits.end(), [&](const Hit &h) {
                                  return h.id >= ThumbBase && has(h.r, (to.left + to.right) * .5f,
                                                                  (to.top + to.bottom) * .5f);
                              })->id) - int(ThumbBase);
        a.down((from.left + from.right) * .5f, (from.top + from.bottom) * .5f, false);
        a.move((to.left + to.right) * .5f, (to.top + to.bottom) * .5f);
        require(a.index == targetIndex, "Scrubbing thumbnails switches live while dragging");
        a.up((to.left + to.right) * .5f, (to.top + to.bottom) * .5f);
        require(a.index == targetIndex, "Releasing keeps the thumbnail under the pointer");
        a.select(scrubBefore);

        // Brush size is disabled while the rectangle tool is active (matching Mac).
        a.tool = Tool::Rectangle;
        a.paint();
        auto sizeSlider = std::find_if(a.hits.begin(), a.hits.end(),
                                       [](const Hit &h) { return h.id == 500; });
        require(sizeSlider != a.hits.end() && !sizeSlider->enabled,
                "Brush slider disables for the rectangle tool");
        a.tool = Tool::Brush;
        a.paint();

        // Right click on a filmstrip tile opens its menu and stays open after releasing right button.
        int beforeIndex = a.index;
        auto tileHit = std::find_if(a.hits.begin(), a.hits.end(),
                                    [](const Hit &h) { return h.id >= ThumbBase; });
        require(tileHit != a.hits.end(), "Filmstrip tile hit for context menu");
        float tx = (tileHit->r.left + tileHit->r.right) * .5f;
        float ty = (tileHit->r.top + tileHit->r.bottom) * .5f;
        a.down(tx, ty, true);
        a.up(tx, ty, true);
        require(a.thumbMenu >= 0 && a.index == beforeIndex,
                "Right click opens the tile menu and keeps it open on release");
        a.paint();
        require(std::any_of(a.hits.begin(), a.hits.end(), [](const Hit &h) { return h.id == 721; }),
                "Tile context menu offers remove");
        save(L"17-thumb-menu.png");
        a.down(10.f, 10.f, false);
        a.up(10.f, 10.f, false);
        require(a.thumbMenu == -1, "Clicking outside dismisses the tile context menu");
        a.paint();

        // Crop starts from the full image and resizes from its edges.
        a.beginCrop();
        a.paint();
        require(a.cropping && a.selection.x == 0 && a.selection.y == 0 && a.selection.w == 1 &&
                    a.selection.h == 1,
                "Crop starts with the full image selected");
        float midY = (a.imageRect.top + a.imageRect.bottom) * .5f;
        a.down(a.imageRect.right - 2, midY, false);
        a.move(a.imageRect.right - width(a.imageRect) * .25f, midY);
        a.up(a.imageRect.right - width(a.imageRect) * .25f, midY);
        require(a.selection.x == 0 && a.selection.w > .6f && a.selection.w < .95f &&
                    a.selection.h == 1,
                "Dragging the right edge resizes the crop from the image border");
        a.selection = {.12f, .12f, .76f, .70f};
        a.paint();
        save(L"18-crop-handles.png");
        a.selection = {.25f, .25f, .40f, .40f};
        a.command(Aspect4);
        require(a.aspect == 4 && a.selection.x < .02f && a.selection.w > .98f,
                "Aspect preset resets to fit full image instead of shrinking previous crop");
        float bottomY = a.imageRect.top + (a.selection.y + a.selection.h) * height(a.imageRect);
        float midX = a.imageRect.left + (a.selection.x + a.selection.w * .5f) * width(a.imageRect);
        a.down(midX, bottomY, false);
        a.move(midX, a.imageRect.bottom + 80.f);
        a.up(midX, a.imageRect.bottom + 80.f, false);
        float lockedRatio = (a.selection.w * float(a.preview->w)) / (a.selection.h * float(a.preview->h));
        require(std::abs(lockedRatio - 16.f / 9.f) < .02f && a.selection.x >= 0 && a.selection.y >= 0 &&
                    a.selection.x + a.selection.w <= 1.0001f && a.selection.y + a.selection.h <= 1.0001f,
                "Locked 16:9 crop edge drag keeps aspect ratio at image boundary");
        float rightX = a.imageRect.left + (a.selection.x + a.selection.w) * width(a.imageRect);
        bottomY = a.imageRect.top + (a.selection.y + a.selection.h) * height(a.imageRect);
        a.down(rightX, bottomY, false);
        a.move(a.imageRect.right + 80.f, a.imageRect.bottom + 80.f);
        a.up(a.imageRect.right + 80.f, a.imageRect.bottom + 80.f, false);
        lockedRatio = (a.selection.w * float(a.preview->w)) / (a.selection.h * float(a.preview->h));
        require(std::abs(lockedRatio - 16.f / 9.f) < .02f && a.selection.x >= 0 && a.selection.y >= 0 &&
                    a.selection.x + a.selection.w <= 1.0001f && a.selection.y + a.selection.h <= 1.0001f,
                "Locked 16:9 crop corner drag keeps aspect ratio at image boundary");
        a.command(CropCancel);
        a.paint();
        require(!a.cropping, "Crop cancel restores the editor");

        // Losing focus mid-stroke cancels live stroke preview so preview matches export.
        {
            a.tool = Tool::Brush;
            Image committed = *a.doc()->displayPreview;
            size_t strokeCountBefore = a.doc()->state.strokes.size();
            float sx = (a.imageRect.left + a.imageRect.right) * .5f;
            float sy = (a.imageRect.top + a.imageRect.bottom) * .5f;
            a.down(sx, sy, false);
            a.move(sx + 28.f, sy + 18.f);
            a.paint();
            require(a.drawing, "Brush stroke active before WM_KILLFOCUS");
            SendMessageW(window, WM_KILLFOCUS, 0, 0);
            a.paint();
            require(!a.drawing && a.doc()->state.strokes.size() == strokeCountBefore &&
                        a.doc()->displayPreview->pixels == committed.pixels &&
                        a.preview->pixels == committed.pixels,
                    "WM_KILLFOCUS clears live stroke preview and matches committed export");
        }

        // Import volume prompt is a custom glass surface, not a system MessageBox.
        a.dialog = 1;
        a.dialogTitle = L"打开更多图片";
        a.dialogText = L"队列中已有 3 张图片。\n选择“追加”保留当前队列，或“替换”清空当前队列后打开。";
        a.paint();
        require(std::any_of(a.hits.begin(), a.hits.end(), [](const Hit &h) { return h.id == 800; }),
                "Import dialog exposes its primary action");
        save(L"19-import-dialog.png");
        a.dialog = 0;
        a.paint();

        // Exit confirmation and help use the same glass dialog system, not MessageBox.
        State dirtyState = a.doc()->state;
        auto dirtyStroke = std::make_shared<Stroke>();
        dirtyStroke->tool = Tool::Rectangle;
        dirtyStroke->effect = Effect::Solid;
        dirtyStroke->strength = 0;
        dirtyStroke->rect = {4, 4, 40, 30};
        dirtyState.strokes.push_back(dirtyStroke);
        a.changed(dirtyState);
        a.paint();
        a.requestClose();
        require(a.dialog == 2 && a.dialogPrimary == L"退出",
                "Closing with unsaved edits opens the unified glass dialog");
        a.paint();
        require(std::any_of(a.hits.begin(), a.hits.end(), [](const Hit &h) { return h.id == 800; }) &&
                    std::any_of(a.hits.begin(), a.hits.end(), [](const Hit &h) { return h.id == 802; }),
                "Exit dialog offers cancel and a primary action");
        save(L"23-exit-dialog.png");
        a.dialogChoice(0);
        require(a.dialog == 0, "Exit dialog can be cancelled");

        a.showHelp();
        require(a.dialog == 3, "Help opens the unified glass dialog");
        a.paint();
        save(L"24-help-dialog.png");
        a.dialogChoice(0);
        a.paint();

        // Docked filmstrip mid-morph: both surfaces cross-fade without clipping the tiles.
        a.zoom = std::min((a.W - 88) / (float(a.doc()->pixelW) * a.doc()->state.crop.w),
                          (a.H - 54 - 216) / (float(a.doc()->pixelH) * a.doc()->state.crop.h)) * 2.f;
        a.dockMode = App::DockMode::Auto;
        a.dockProgress = .35f;
        a.dockVel = 0;
        a.paint();
        require(a.dock.alphaDock > .05f && a.dock.alphaPill > .02f,
                "Dock morph frame renders without a second overlapping surface");
        save(L"20-dock-morph.png");
        a.dockProgress = 0;
        a.zoom = 0;
        a.dockMode = App::DockMode::Auto;
        a.paint();

        // Wheel zoom eases towards a target instead of snapping one notch per frame.
        a.zoomTarget = 0;
        a.zoom = 0;
        a.paint();
        a.zoomTo(2.f, a.W * .5f, a.H * .5f);
        a.isAnimated();
        require(a.zoom > 0.f && a.zoom < 2.f, "Wheel zoom eases towards its target");
        for (int i = 0; i < 4000; i++)
            a.isAnimated();
        require(std::abs(a.zoom - 2.f) < .002f && a.zoomTarget == 0,
                "Wheel zoom settles on its target");
        // The cursor anchor must stay on the same image point while zooming.
        a.fit();
        a.paint();
        Point anchorBefore = a.sourcePoint(a.W * .5f, a.H * .5f);
        a.zoomTo(2.2f, a.W * .5f, a.H * .5f);
        for (int i = 0; i < 4000; i++)
            a.isAnimated();
        a.paint();
        Point anchorAfter = a.sourcePoint(a.W * .5f, a.H * .5f);
        require(std::abs(anchorAfter.x - anchorBefore.x) < 2.f &&
                    std::abs(anchorAfter.y - anchorBefore.y) < 2.f,
                "Smooth zoom keeps the cursor anchor on the same image point");
        a.fit();
        a.paint();

        // Dock morph repaints only the bottom stack, leaving the canvas and top bar alone.
        a.zoom = std::min((a.W - 88) / (float(a.doc()->pixelW) * a.doc()->state.crop.w),
                          (a.H - 54 - 216) / (float(a.doc()->pixelH) * a.doc()->state.crop.h)) * 2.f;
        a.dockMode = App::DockMode::Auto;
        a.dockProgress = 0;
        a.dockVel = 0;
        a.paint();
        uint64_t buildsBefore = a.sceneBuildCount;
        a.command(CapsuleExpand);
        a.dockProgress = .3f;
        a.dockVel = 0;
        a.bandFrames = 0;
        a.isAnimated();
        require(a.dockAnimating, "Dock morph animation is active");
        a.paint();
        require(a.bandFrames == 1, "Dock morph takes the bottom-band repaint path");
        require(a.sceneBuildCount == buildsBefore, "Dock morph does not rebuild the canvas scene");
        save(L"22-dock-band.png");
        a.zoom = 0;
        a.dockMode = App::DockMode::Auto;
        a.dockProgress = 1;
        a.dockVel = 0;
        a.paint();

        // Zoom beyond fit -> collapsed glass pill in the same bottom-centre slot.
        float fitW = float(a.doc()->pixelW) * a.doc()->state.crop.w;
        float fitH = float(a.doc()->pixelH) * a.doc()->state.crop.h;
        if (a.doc()->state.turns % 2)
            std::swap(fitW, fitH);
        a.zoom = std::min((a.W - 88) / fitW, (a.H - 54 - 162) / fitH) * 2.f;
        a.paint();
        require(!a.dockWantsExpanded() && a.dock.mode == DockLayout::Pill,
                "Zooming beyond fit collapses the filmstrip into the pill");
        a.dockProgress = 0;
        a.dockVel = 0;
        a.isAnimated();
        a.paint();
        save(L"10-pill.png");
        auto pill = std::find_if(a.hits.begin(), a.hits.end(),
                                 [&](const Hit &h) { return h.id == CapsuleExpand; });
        require(pill != a.hits.end(), "Collapsed filmstrip exposes its glass pill");
        require(std::abs((pill->r.left + pill->r.right) / 2 - a.W / 2) < .01f,
                "Collapsed pill is centred");
        require(pill->r.bottom <= a.H - 14 + .01f && pill->r.top > a.dock.controls.bottom,
                "Pill sits between the window edge and the control pill");
        a.move((pill->r.left + pill->r.right) / 2, (pill->r.top + pill->r.bottom) / 2);
        for (int i = 0; i < 600; i++)
            a.isAnimated();
        require(a.pillHover > .9f, "Pill hover animation reaches its target");
        a.paint();
        save(L"11-pill-hover.png");
        a.command(CapsuleExpand);
        a.dockProgress = .862f;
        a.dockVel = 0;
        a.isAnimated();
        a.paint();
        require(a.dock.mode == DockLayout::Dock, "Clicking the pill restores the glass dock");
        save(L"12-dock-zoomed.png");
        require(a.dock.panel.left >= 8 && a.dock.panel.right <= a.W - 8,
                "Glass dock fits inside the window");
        auto collapsePill = std::find_if(a.hits.begin(), a.hits.end(),
                                         [&](const Hit &h) { return h.id == PillCollapse; });
        require(collapsePill != a.hits.end(), "Glass dock exposes its collapse pill");
        {
            float size = App::Tile * 1.12f;
            float cx = a.dock.stripX + App::Tile * .5f;
            DRect tile = R(cx - size * .5f, a.dock.tilesBottom - 3 - size, size, size);
            require(tile.left >= a.dock.panel.left && tile.right <= a.dock.panel.right &&
                        tile.top >= a.dock.panel.top && tile.bottom <= a.dock.panel.bottom,
                    "Dock hover magnification stays inside the glass panel");
        }
        a.command(PillCollapse);
        require(!a.dockWantsExpanded(), "Dock collapse pill shrinks it back to the pill");
        a.zoom = 0;
        a.dockMode = App::DockMode::Auto;
        a.dockProgress = 1;
        a.dockVel = 0;
        a.isAnimated();
        a.paint();
        require(a.dock.mode == DockLayout::Expanded, "Returning to fit restores the expanded strip");

        auto slider = std::find_if(a.hits.begin(), a.hits.end(), [](const Hit &h) { return h.id == 500; });
        require(slider != a.hits.end(), "Brush slider exists");
        auto sliderRect = slider->r;
        a.pressed = 500;
        a.move(sliderRect.right, (sliderRect.top + sliderRect.bottom) / 2);
        require(std::abs(a.brushSize - 120.f) < .01f, "Brush slider reaches its maximum at its right edge");
        a.move(sliderRect.left, (sliderRect.top + sliderRect.bottom) / 2);
        require(std::abs(a.brushSize - 8.f) < .01f, "Brush slider reaches its minimum at its left edge");
        a.pressed = 0;
        a.brushSize = 36;
        a.paint();
        for (int id : {ZoomOut, Fit, ZoomIn})
            require(std::find_if(a.hits.begin(), a.hits.end(), [&](const Hit &h) { return h.id == id; }) !=
                        a.hits.end(),
                    "Zoom control exposes its click zones");

        // Partial repaint of the filmstrip must match a full repaint exactly.
        a.dockMode = App::DockMode::Auto;
        a.dockProgress = 1;
        a.dockVel = 0;
        a.zoom = 0;
        a.paint();
        a.move(a.dock.stripX + 27, a.dock.tilesBottom - 27);
        a.isAnimated();
        a.tooltipVisible = false;
        a.paint();
        a.move(a.dock.stripX + 91, a.dock.tilesBottom - 27);
        a.isAnimated();
        a.tooltipVisible = false;
        a.quietUntil = 0;
        uint64_t partialBefore = a.partialFrames, fullBefore = a.fullFrames;
        a.paint();
        require(a.partialFrames == partialBefore + 1, "Filmstrip hover frame takes the partial repaint path");
        Image partialFrame = readTarget(a);
        DRect band = a.partialRegion;
        saveImage(partialFrame, (fs::path(destination) / L"13-partial-frame.png").wstring(), false);
        a.lastChromeHash = 0;
        a.paint();
        require(a.fullFrames == fullBefore + 1, "Forced full frame stays available");
        Image fullFrame = readTarget(a);
        saveImage(fullFrame, (fs::path(destination) / L"14-full-frame.png").wstring(), false);
        float scale = a.dpi / 96.f;
        long outside = 0, inside = 0;
        int worstOutside = 0;
        for (int y = 0; y < fullFrame.h; y++)
            for (int x = 0; x < fullFrame.w; x++) {
                uint32_t p = partialFrame.pixels[size_t(y) * fullFrame.w + x];
                uint32_t q = fullFrame.pixels[size_t(y) * fullFrame.w + x];
                int diff = 0;
                for (int c = 0; c < 4; c++)
                    diff = std::max(diff, std::abs(int((p >> (c * 8)) & 255) - int((q >> (c * 8)) & 255)));
                bool inBand = x >= int(band.left * scale) && x <= int(band.right * scale) &&
                              y >= int(band.top * scale) && y <= int(band.bottom * scale);
                if (inBand)
                    inside += diff > 4;
                else {
                    outside += diff > 0;
                    worstOutside = std::max(worstOutside, diff);
                }
            }
        require(worstOutside == 0, "Partial filmstrip frame never disturbs pixels outside its band");
        require(double(inside) < double(fullFrame.w) * fullFrame.h * .002,
                "Partial filmstrip frame matches the full repaint inside its band");
        report << "Partial band pixels differing inside band: " << inside << ", outside: " << outside
               << "\n";

        a.lastChromeHash = 0;
        a.paint();
        uint64_t uploads = a.bitmapUploads, decodes = imageDecodeCount(), tiles = a.tileUploads;
        std::vector<double> latency;
        for (int i = 0; i < 2000; i++) {
            auto start = std::chrono::steady_clock::now();
            a.select(i % int(a.docs.size()));
            latency.push_back(std::chrono::duration<double, std::micro>(
                                  std::chrono::steady_clock::now() - start)
                                  .count());
        }
        require(a.bitmapUploads == uploads, "2000 cached switches perform zero GPU texture uploads");
        require(imageDecodeCount() == decodes, "2000 cached switches perform zero image decodes");
        require(a.tileUploads == tiles, "Filmstrip tile textures are not re-uploaded on switching");
        int previous = a.index;
        a.cacheWindow = 0;
        a.select((previous + 1) % int(a.docs.size()));
        int kept = a.index;
        int other = (kept + 1) % int(a.docs.size());
        require(!a.views[other], "Distant documents release their GPU texture");
        require(a.docs[other].renderCache && !a.docs[other].renderCache->cached(),
                "Distant documents release their stroke composition cache");
        uint64_t uploadsAfterTrim = a.bitmapUploads;
        a.select(other);
        require(a.bitmapUploads == uploadsAfterTrim + 1,
                "Returning to a trimmed document performs exactly one texture upload");
        require(a.preview == a.docs[other].displayPreview,
                "Trimmed document still shows its processed preview immediately");
        a.cacheWindow = 16;
        a.select(previous);
        std::sort(latency.begin(), latency.end());
        report << "Cached selection CPU microseconds: mean="
               << std::accumulate(latency.begin(), latency.end(), 0.0) / latency.size()
               << ", p95=" << latency[size_t(latency.size() * .95)] << "\n";

        ComPtr<ID3D11DeviceContext> gpu;
        a.d3d->GetImmediateContext(&gpu);
        ComPtr<ID3D11Query> fence;
        D3D11_QUERY_DESC query = {D3D11_QUERY_EVENT, 0};
        check(a.d3d->CreateQuery(&query, &fence), "Create GPU completion query");
        auto gpuFrame = [&](bool forceFull) {
            auto start = std::chrono::steady_clock::now();
            if (forceFull)
                a.lastChromeHash = 0;
            a.paint();
            a.dc->Flush();
            gpu->End(fence.Get());
            gpu->Flush();
            uint64_t end = now() + 5000;
            while (gpu->GetData(fence.Get(), nullptr, 0, D3D11_ASYNC_GETDATA_DONOTFLUSH) == S_FALSE) {
                if (now() > end)
                    throw std::runtime_error("GPU completion timed out");
                SwitchToThread();
            }
            return std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - start)
                .count();
        };
        a.dockMode = App::DockMode::Auto;
        a.zoom = 0;
        a.dockProgress = 1;
        a.dockVel = 0;
        a.quietUntil = 0;
        a.isAnimated();
        a.paint();
        std::vector<double> hoverFrames, fullFrames;
        for (int i = 0; i < 60; i++) {
            float x = a.dock.stripX + 20 + (i % 20) * 9.f;
            a.move(x, a.dock.tilesBottom - 27);
            a.isAnimated();
            a.tooltipVisible = false;
            hoverFrames.push_back(gpuFrame(false));
        }
        for (int i = 0; i < 24; i++) {
            float x = a.dock.stripX + 20 + (i % 20) * 9.f;
            a.move(x, a.dock.tilesBottom - 27);
            a.isAnimated();
            a.tooltipVisible = false;
            fullFrames.push_back(gpuFrame(true));
        }
        auto stats = [](std::vector<double> v, double &mean, double &p95) {
            std::sort(v.begin(), v.end());
            mean = std::accumulate(v.begin(), v.end(), 0.0) / v.size();
            p95 = v[size_t(v.size() * .95)];
        };
        double hoverMean, hoverP95, fullMean, fullP95;
        stats(hoverFrames, hoverMean, hoverP95);
        stats(fullFrames, fullMean, fullP95);
        report << "Filmstrip hover partial frame GPU ms: mean=" << hoverMean << " p95=" << hoverP95
               << "\n";
        report << "Forced full frame GPU ms: mean=" << fullMean << " p95=" << fullP95 << "\n";
        // Dock morph frames only touch the bottom stack.
        a.zoom = std::min((a.W - 88) / (float(a.doc()->pixelW) * a.doc()->state.crop.w),
                          (a.H - 54 - 216) / (float(a.doc()->pixelH) * a.doc()->state.crop.h)) * 2.f;
        a.dockMode = App::DockMode::Auto;
        a.dockProgress = 0;
        a.dockVel = 0;
        a.dockAnimating = true;
        a.fastScene = false;
        a.paint();
        a.paint();
        std::vector<double> bandSamples;
        for (int i = 0; i < 16; i++) {
            a.dockProgress = .10f + .05f * i;
            a.dockAnimating = true;
            a.fastScene = false;
            a.sceneDirty = false;
            bandSamples.push_back(gpuFrame(false));
        }
        double bandMean, bandP95;
        stats(bandSamples, bandMean, bandP95);
        report << "Dock morph band frame GPU ms: mean=" << bandMean << " p95=" << bandP95 << "\n";
        report << "Band frames: " << a.bandFrames << "\n";
        a.zoom = 0;
        a.dockMode = App::DockMode::Auto;
        a.dockProgress = 1;
        a.dockVel = 0;
        a.sceneDirty = true;
        a.paint();
        report << "Partial frames: " << a.partialFrames << ", full frames: " << a.fullFrames << "\n";
        require(hoverMean < fullMean, "Filmstrip hover frames cost less than full repaints");
        a.zoom = 0;
        a.panX = a.panY = 0;
        a.sceneDirty = true;
        a.isAnimated();
        a.paint();
        std::vector<double> zoomFrames, panFrames;
        for (int i = 0; i < 16; i++) {
            a.zoomAt(1.15f, a.W / 2, a.H / 2);
            zoomFrames.push_back(gpuFrame(false));
        }
        a.zoom = 0;
        a.sceneDirty = true;
        a.paint();
        for (int i = 0; i < 16; i++) {
            a.panX += 24;
            a.sceneDirty = true;
            panFrames.push_back(gpuFrame(false));
        }
        double zoomMean, zoomP95, panMean, panP95;
        stats(zoomFrames, zoomMean, zoomP95);
        stats(panFrames, panMean, panP95);
        report << "Zoom frame GPU ms: mean=" << zoomMean << " p95=" << zoomP95 << "\n";
        report << "Pan frame GPU ms: mean=" << panMean << " p95=" << panP95 << "\n";
        // Smoothed wheel-zoom frames: linear sampling while the target eases, no blur rebuild.
        a.zoom = 0;
        a.zoomTarget = 0;
        a.dockProgress = 1;
        a.dockMode = App::DockMode::Auto;
        a.fastScene = false;
        a.sceneDirty = true;
        a.paint();
        std::vector<double> smoothZoom;
        for (int i = 0; i < 16; i++) {
            a.zoomTo((i % 2) ? 2.2f : 1.5f, a.W * .5f, a.H * .5f);
            a.isAnimated();
            smoothZoom.push_back(gpuFrame(false));
        }
        double smoothMean, smoothP95;
        stats(smoothZoom, smoothMean, smoothP95);
        report << "Smoothed wheel-zoom frame GPU ms: mean=" << smoothMean
               << " p95=" << smoothP95 << "\n";
        require(smoothMean < zoomMean, "Smoothed wheel-zoom frames cost less than snapped zoom frames");
        a.zoomTarget = 0;
        a.zoom = 0;
        a.fastScene = false;
        a.sceneDirty = true;
        a.paint();
        a.panX = a.panY = 0;
        a.zoom = 0;
        a.sceneDirty = true;
        a.paint();

        auto &d = a.docs[a.index];
        State state = d.state;
        auto stroke = std::make_shared<Stroke>();
        stroke->tool = Tool::Rectangle;
        stroke->effect = Effect::Solid;
        stroke->strength = 0;
        stroke->rect = {float(d.pixelW) * .2f, float(d.pixelH) * .2f, float(d.pixelW) * .3f,
                        float(d.pixelH) * .15f};
        state.strokes.push_back(stroke);
        a.changed(state);
        auto expected = d.displayPreview;
        a.select((a.index + 1) % int(a.docs.size()));
        int edited = int(&d - a.docs.data());
        a.select(edited);
        require(a.preview == expected, "Edited preview retained by identity across selection");
        save(L"07-edited.png");
        a.tool = Tool::Eraser;
        a.strengthPos = 0;
        save(L"08-final.png");

        a.W = 900;
        a.H = 620;
        a.targets();
        a.dockMode = App::DockMode::Auto;
        a.dockProgress = 1;
        a.dockVel = 0;
        a.paint();
        require(a.dock.row.right <= a.W - 8 && a.dock.row.left >= 8,
                "Expanded filmstrip fits a narrow window");
        require(a.dock.controls.right <= a.W - 8 && a.dock.controls.left >= 8,
                "Control pill fits a narrow window");
        a.docs[a.index].name = L"一个非常非常长的文件名用来检查标题裁剪和省略号显示是否稳定.png";
        a.sceneDirty = true;
        save(L"15-narrow-long-title.png");
        a.docs[a.index].name = L"01-busy-portrait.jpg";
        a.W = 1060;
        a.H = 780;
        a.targets();
        a.source.reset();
        a.preview.reset();
        a.docs.clear();
        a.tiles.clear();
        a.views.clear();
        a.index = -1;
        a.sceneDirty = true;
        save(L"09-home.png");
        require(!IsWindowVisible(window), "Diagnostic window remained hidden throughout");
        report << "ALL BACKEND UI CHECKS PASSED\n";
        DestroyWindow(window);
        window = nullptr;
        return 0;
    } catch (const std::exception &e) {
        report << "FAIL: " << e.what() << "\n";
        if (window)
            DestroyWindow(window);
        return 1;
    }
}
