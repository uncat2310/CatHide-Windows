#include "../src/Core.h"
#include "../src/ImageIO.h"
#include "../src/TextEditor.h"
#include <iostream>
#include <filesystem>
#include <chrono>
#include <stdexcept>
using namespace cat;
static int checks = 0;
static void require(bool v, const char *label) {
    checks++;
    if (!v)
        throw std::runtime_error(label);
}
static Image pattern(int w = 200, int h = 120) {
    Image a(w, h);
    for (int y = 0; y < h; y++)
        for (int x = 0; x < w; x++)
            a.pixels[size_t(y) * w + x] = ((x + y) % 2) ? 0xffee22aau : 0xff2255eeu;
    return a;
}
static std::shared_ptr<Stroke> stroke(Tool tool, float size, std::initializer_list<Point> points) {
    auto s = std::make_shared<Stroke>();
    s->tool = tool;
    s->diameter = size;
    s->points = points;
    return s;
}
static bool nearly(float a, float b) {
    return std::abs(a - b) < .0001f;
}
int wmain(int argc, wchar_t **argv) {
    CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    struct ComScope {
        ~ComScope() {
            CoUninitialize();
        }
    } comScope;
    try {
        auto a = pattern();
        Renderer r;
        State s;
        s.strokes.push_back(stroke(Tool::Brush, 32, {{40, 60}, {100, 60}}));
        auto b = r.render(a, s, 0);
        require(b.w == a.w && b.h == a.h, "Full resolution dimensions");
        require(b.pixels[60 * a.w + 65] != a.pixels[60 * a.w + 65], "Brush redacts inside stroke");
        require(b.pixels[100 * a.w + 165] == a.pixels[100 * a.w + 165], "Brush preserves untouched pixels");
        s.strokes.push_back(stroke(Tool::Eraser, 20, {{65, 60}, {75, 60}}));
        b = r.render(a, s, 0);
        require(b.pixels[60 * a.w + 70] == a.pixels[60 * a.w + 70], "Eraser restores exact source pixels");
        require(b.pixels[60 * a.w + 45] != a.pixels[60 * a.w + 45], "Eraser preserves other edits");
        State rect;
        auto box = std::make_shared<Stroke>();
        box->tool = Tool::Rectangle;
        box->rect = {20, 30, 60, 40};
        box->effect = Effect::Solid;
        box->strength = 0;
        rect.strokes.push_back(box);
        rect.effect = Effect::Solid;
        rect.strength = 0;
        b = r.render(a, rect, 0);
        require(b.pixels[40 * a.w + 40] == 0xff141414, "Black solid preset");
        require(b.pixels[40 * a.w + 100] == a.pixels[40 * a.w + 100], "Rectangle boundary");
        rect.strength = 1;
        box = std::make_shared<Stroke>(*box);
        box->strength = 1;
        rect.strokes[0] = box;
        b = r.render(a, rect, 0);
        require(b.pixels[40 * a.w + 40] == 0xff858585, "Gray solid preset");
        rect.strength = 2;
        box = std::make_shared<Stroke>(*box);
        box->strength = 2;
        rect.strokes[0] = box;
        b = r.render(a, rect, 0);
        require(b.pixels[40 * a.w + 40] == 0xfff0f0f0, "White solid preset");
        rect.effect = Effect::Blur;
        box = std::make_shared<Stroke>(*box);
        box->effect = Effect::Blur;
        rect.strokes[0] = box;
        b = r.render(a, rect, 0);
        require(b.pixels[40 * a.w + 40] != a.pixels[40 * a.w + 40], "Blur alters painted region");
        require(b.pixels[100 * a.w + 100] == a.pixels[100 * a.w + 100], "Blur leaves unpainted pixels exact");
        // Tool selection cannot retroactively reinterpret committed strokes.
        State mixed;
        auto mosaic = stroke(Tool::Brush, 22, {{30, 40}, {65, 40}});
        mosaic->effect = Effect::Mosaic;
        mosaic->strength = 2;
        mixed.strokes.push_back(mosaic);
        Renderer mixedRenderer;
        auto mosaicOnly = mixedRenderer.render(a, mixed, 0);
        mixed.effect = Effect::Blur;
        mixed.strength = 0;
        require(mixedRenderer.render(a, mixed, 0).pixels == mosaicOnly.pixels,
                "Selecting blur leaves committed mosaic pixels unchanged");
        auto blurStroke = stroke(Tool::Brush, 20, {{100, 40}, {130, 40}});
        blurStroke->effect = Effect::Blur;
        blurStroke->strength = 1;
        mixed.strokes.push_back(blurStroke);
        auto both = mixedRenderer.render(a, mixed, 0);
        require(both.pixels[40 * a.w + 40] == mosaicOnly.pixels[40 * a.w + 40],
                "New blur stroke preserves mosaic elsewhere");
        auto solid = stroke(Tool::Brush, 18, {{160, 40}, {180, 40}});
        solid->effect = Effect::Solid;
        solid->strength = 0;
        mixed.strokes.push_back(solid);
        mixed.effect = Effect::Solid;
        mixed.strength = 2;
        auto three = mixedRenderer.render(a, mixed, 0);
        require(three.pixels[40 * a.w + 170] == 0xff141414, "Solid stroke keeps its own captured color");
        require(three.pixels[40 * a.w + 40] == both.pixels[40 * a.w + 40] &&
                    three.pixels[40 * a.w + 110] == both.pixels[40 * a.w + 110],
                "Adding solid does not change mosaic or blur");
        auto over = stroke(Tool::Brush, 12, {{40, 40}});
        over->effect = Effect::Solid;
        over->strength = 2;
        mixed.strokes.push_back(over);
        auto overlap = mixedRenderer.render(a, mixed, 0);
        require(overlap.pixels[40 * a.w + 40] == 0xfff0f0f0,
                "Later stroke wins only in its overlapping pixels");
        mixed.strokes.push_back(stroke(Tool::Eraser, 8, {{40, 40}}));
        auto erased = mixedRenderer.render(a, mixed, 0);
        require(erased.pixels[40 * a.w + 40] == a.pixels[40 * a.w + 40],
                "Eraser restores source through overlapping mixed effects");
        mixed.strokes.pop_back();
        require(mixedRenderer.render(a, mixed, 0).pixels == overlap.pixels,
                "Undo mixed effect eraser restores the prior topmost effect");
        mixed.strokes.pop_back();
        require(mixedRenderer.render(a, mixed, 0).pixels == three.pixels,
                "Undo overlap restores earlier mixed effects");
        auto previewMixed = mixedRenderer.render(a, mixed, 1600);
        require(previewMixed.pixels == three.pixels,
                "Preview and export retain the same independent effects at native scale");
        Renderer cached;
        State emptyState;
        Stroke liveStroke;
        liveStroke.diameter = 24;
        liveStroke.points = {{25, 60}};
        auto liveFirst = cached.render(a, emptyState, 0, &liveStroke);
        liveStroke.points.push_back({110, 60});
        auto liveLong = cached.render(a, emptyState, 0, &liveStroke);
        require(liveLong.pixels[60 * a.w + 105] != a.pixels[60 * a.w + 105],
                "Live stroke cache includes new segments");
        State committed;
        committed.strokes.push_back(std::make_shared<Stroke>(liveStroke));
        auto committedResult = cached.render(a, committed, 0);
        require(committedResult.pixels == liveLong.pixels, "Live and committed rendering agree");
        require(cached.render(a, emptyState, 0).pixels == a.pixels, "Undo removes cached redactions");
        require(cached.render(a, committed, 0).pixels == committedResult.pixels,
                "Redo restores cached redactions");
        liveStroke.points = {{170, 60}};
        auto nextStroke = cached.render(a, committed, 0, &liveStroke);
        require(nextStroke.pixels[60 * a.w + 170] != a.pixels[60 * a.w + 170],
                "Reusing a live stroke starts a new gesture");
        cached.render(a, emptyState, 0);
        liveStroke.points = {{30, 25}};
        cached.render(a, emptyState, 0, &liveStroke);
        cached.render(a, emptyState, 0); // canceled single-point gesture
        liveStroke.points = {{170, 90}};
        auto canceledReplacement = cached.render(a, emptyState, 0, &liveStroke);
        require(canceledReplacement.pixels[90 * a.w + 170] != a.pixels[90 * a.w + 170],
                "Canceled dot cannot poison the next gesture cache");
        require(canceledReplacement.pixels[25 * a.w + 30] == a.pixels[25 * a.w + 30],
                "Canceled dot is absent from subsequent strokes");
        Image decoded = pattern();
        Renderer backgroundRenderer;
        backgroundRenderer.render(decoded, mixed, 1600);
        Image foreground = std::move(decoded);
        Renderer foregroundRenderer = std::move(backgroundRenderer);
        foregroundRenderer.relocateSource(foreground);
        auto afterSelection = stroke(Tool::Brush, 14, {{90, 90}, {120, 90}});
        afterSelection->effect = Effect::Solid;
        afterSelection->strength = 1;
        State continued = mixed;
        continued.strokes.push_back(afterSelection);
        Renderer independent;
        require(foregroundRenderer.render(foreground, continued, 1600).pixels ==
                    independent.render(foreground, continued, 1600).pixels,
                "First stroke after background source transfer matches a fresh renderer");
        TextEditor inlineText;
        inlineText.begin(L"filename");
        inlineText.insert(L"中文", 180);
        require(inlineText.value == L"中文", "Inline editor replaces the selected filename with Unicode");
        inlineText.move(inlineText.value.size(), false);
        inlineText.backspace();
        require(inlineText.value == L"中", "Inline editor deletes one Unicode character");
        inlineText.begin(L"\xD83D\xDE3A");
        inlineText.move(inlineText.value.size(), false);
        inlineText.backspace();
        require(inlineText.value.empty(), "Inline editor deletes surrogate pairs atomically");
        inlineText.begin(L"1234");
        inlineText.insert(L"90\n", 4);
        require(inlineText.value == L"90", "Inline editor removes pasted control characters");
        Image largeCoordinates = pattern(3000, 2000);
        Image proxy = resize(largeCoordinates, 1500);
        State coordinateState;
        auto proxyRect = std::make_shared<Stroke>();
        proxyRect->tool = Tool::Rectangle;
        proxyRect->effect = Effect::Solid;
        proxyRect->strength = 0;
        proxyRect->rect = {1200, 800, 600, 200};
        coordinateState.strokes.push_back(proxyRect);
        Renderer proxyRenderer;
        auto proxyResult = proxyRenderer.render(proxy, coordinateState, 1600, nullptr, false, 3000, 2000);
        require(proxyResult.pixels[450 * proxyResult.w + 700] == 0xff141414,
                "Preview proxy maps original-pixel rectangle coordinates correctly");
        require(proxyResult.pixels[450 * proxyResult.w + 950] == proxy.pixels[450 * proxy.w + 950],
                "Preview proxy leaves pixels outside the original-coordinate mask unchanged");
        auto proxyBrush = stroke(Tool::Brush, 80, {{500, 500}});
        proxyBrush->effect = Effect::Solid;
        proxyBrush->strength = 2;
        coordinateState.strokes.push_back(proxyBrush);
        proxyResult = proxyRenderer.render(proxy, coordinateState, 1600, nullptr, false, 3000, 2000);
        require(proxyResult.pixels[250 * proxyResult.w + 260] == 0xfff0f0f0,
                "Proxy brush diameter remains in original pixels");
        require(proxyResult.pixels[250 * proxyResult.w + 280] == proxy.pixels[250 * proxy.w + 280],
                "Proxy brush does not accidentally double its exported size");
        TextEditor editorUndo;
        editorUndo.begin(L"old");
        editorUndo.insert(L"new", 180);
        editorUndo.undo();
        require(editorUndo.value == L"old", "Inline text undo is independent of image undo");
        editorUndo.repeat();
        require(editorUndo.value == L"new", "Inline text redo restores the last insertion");
        editorUndo.begin(std::wstring(200, L'a'));
        editorUndo.move(200, false);
        editorUndo.insert(L"x", 180);
        require(editorUndo.value.size() == 200, "Existing long filenames cannot underflow the input limit");
        Image labeled(3, 2);
        labeled.pixels = {1, 2, 3, 4, 5, 6};
        auto rot = transform(labeled, {}, 1);
        require(rot.w == 2 && rot.h == 3 && rot.pixels == std::vector<uint32_t>({4, 1, 5, 2, 6, 3}),
                "Clockwise rotation positions");
        auto rot2 = transform(labeled, {}, 2);
        require(rot2.pixels == std::vector<uint32_t>({6, 5, 4, 3, 2, 1}), "180 degree rotation");
        auto rot3 = transform(labeled, {}, 3);
        require(rot3.pixels == std::vector<uint32_t>({3, 6, 2, 5, 1, 4}),
                "Counterclockwise rotation positions");
        auto c = transform(a, {.25f, .25f, .5f, .5f}, 1);
        require(c.w == 60 && c.h == 100, "Crop followed by rotation dimensions");
        State nav;
        nav.crop = {.2f, .1f, .6f, .7f};
        for (int t = 0; t < 4; t++) {
            nav.turns = t;
            Point p = {.3f, .6f};
            Point q = viewToSource(p, nav);
            Point local = {(q.x - nav.crop.x) / nav.crop.w, (q.y - nav.crop.y) / nav.crop.h};
            Point roundtrip = local;
            if (t == 1)
                roundtrip = {1 - local.y, local.x};
            if (t == 2)
                roundtrip = {1 - local.x, 1 - local.y};
            if (t == 3)
                roundtrip = {local.y, 1 - local.x};
            require(nearly(p.x, roundtrip.x) && nearly(p.y, roundtrip.y),
                    "Rotated canvas input maps back to source");
            Rect v = cropFromView({.1f, .2f, .5f, .6f}, nav);
            require(v.w > 0 && v.h > 0 && v.x >= nav.crop.x - .0001f && v.y >= nav.crop.y - .0001f,
                    "Crop coordinates stay within source");
        }
        Document doc;
        State edit = doc.state;
        edit.strokes = s.strokes;
        doc.commit(edit);
        require(doc.dirty() && doc.undo.size() == 1, "Commit dirty state");
        doc.saved = doc.state.revision;
        doc.back();
        require(doc.state.strokes.empty() && doc.dirty(), "Undo after export is unsaved");
        doc.forward();
        require(!doc.dirty() && doc.state.strokes.size() == 2, "Redo returns to exported revision");
        doc.back();
        doc.commit(rect);
        require(doc.redo.empty() && doc.dirty(), "Branching clears redo and stays dirty");
        auto temp = std::filesystem::path(argc > 1 ? argv[1] : L".");
        Image transparent(3, 2);
        transparent.pixels = {0, 0x80402010, 0xffabcdef, 0x01010000, 0x80808080, 0xff000000};
        saveImage(transparent, (temp / L"alpha-roundtrip.png").wstring(), false);
        auto png = loadImage((temp / L"alpha-roundtrip.png").wstring());
        require(png.pixels == transparent.pixels, "PNG preserves alpha and premultiplied color roundtrip");
        saveImage(a, (temp / L"roundtrip.jpg").wstring(), true);
        auto jpg = loadImage((temp / L"roundtrip.jpg").wstring());
        require(jpg.w == a.w && jpg.h == a.h, "JPEG dimensions preserved");
        auto fixture = argc > 2 ? std::filesystem::path(argv[2]) : temp.parent_path() / L"tests/fixtures";
        auto unrotated = loadImage((fixture / L"orientation-1.jpg").wstring());
        for (int n = 1; n <= 8; n++) {
            auto oriented = loadImage((fixture / (L"orientation-" + std::to_wstring(n) + L".jpg")).wstring());
            require(oriented.w == (n >= 5 ? unrotated.h : unrotated.w) &&
                        oriented.h == (n >= 5 ? unrotated.w : unrotated.h),
                    "EXIF orientation dimensions");
            for (int y = 0; y < unrotated.h; y++)
                for (int x = 0; x < unrotated.w; x++) {
                    int X = x, Y = y;
                    switch (n) {
                    case 2:
                        X = unrotated.w - 1 - x;
                        break;
                    case 3:
                        X = unrotated.w - 1 - x;
                        Y = unrotated.h - 1 - y;
                        break;
                    case 4:
                        Y = unrotated.h - 1 - y;
                        break;
                    case 5:
                        X = y;
                        Y = x;
                        break;
                    case 6:
                        X = unrotated.h - 1 - y;
                        Y = x;
                        break;
                    case 7:
                        X = unrotated.h - 1 - y;
                        Y = unrotated.w - 1 - x;
                        break;
                    case 8:
                        X = y;
                        Y = unrotated.w - 1 - x;
                        break;
                    }
                    require(oriented.pixels[size_t(Y) * oriented.w + X] ==
                                unrotated.pixels[size_t(y) * unrotated.w + x],
                            "EXIF orientation pixel mapping");
                }
        }
        saveImage(loadImage((fixture / L"orientation-6.jpg").wstring()),
                  (temp / L"metadata-stripped.jpg").wstring(), true);
        auto fac = factory();
        ComPtr<IWICBitmapDecoder> dec;
        check(fac->CreateDecoderFromFilename((temp / L"metadata-stripped.jpg").c_str(), nullptr, GENERIC_READ,
                                             WICDecodeMetadataCacheOnLoad, &dec),
              "Read test output");
        ComPtr<IWICBitmapFrameDecode> frame;
        dec->GetFrame(0, &frame);
        ComPtr<IWICMetadataQueryReader> meta;
        frame->GetMetadataQueryReader(&meta);
        if (meta) {
            PROPVARIANT v;
            PropVariantInit(&v);
            require(FAILED(meta->GetMetadataByName(L"/app1/ifd/{ushort=271}", &v)),
                    "Export removes camera metadata");
            PropVariantClear(&v);
            require(FAILED(meta->GetMetadataByName(L"/app1/ifd/{ushort=315}", &v)),
                    "Export removes author metadata");
            PropVariantClear(&v);
        }
        Image large = pattern(3840, 2160);
        State bench;
        bench.strokes.push_back(stroke(Tool::Brush, 120, {{300, 600}, {2500, 1200}}));
        Renderer previewRenderer;
        auto start = std::chrono::steady_clock::now();
        auto p = previewRenderer.render(large, bench, 1600);
        double first =
            std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - start).count();
        require(p.w == 1600 && p.h == 900, "Preview is limited independently from export");
        start = std::chrono::steady_clock::now();
        for (int i = 0; i < 20; i++)
            p = previewRenderer.render(large, bench, 1600);
        double warm =
            std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - start).count() / 20;
        Renderer exportRenderer;
        start = std::chrono::steady_clock::now();
        auto full = exportRenderer.render(large, bench, 0);
        double final =
            std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - start).count();
        require(full.w == 3840 && full.h == 2160, "Export retains 4K source dimensions");
        std::cout << "PASS " << checks << " assertions\n4K source / 1600px preview: first " << first
                  << " ms, warm mean " << warm << " ms\n4K full render: " << final << " ms\n";
        return 0;
    } catch (const std::exception &e) {
        std::cerr << "FAIL: " << e.what() << "\n";
        return 1;
    }
}
