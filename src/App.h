#pragma once
#include <windows.h>
#include <windowsx.h>
#include <dwmapi.h>
#include <shellapi.h>
#include <shobjidl.h>
#include <shlobj.h>
#include <shlwapi.h>
#include <commctrl.h>
#include <imm.h>
#include <d3d11.h>
#include <dxgi1_3.h>
#include <d2d1_1.h>
#include <d2d1effects.h>
#include <dwrite.h>
#include <wrl/client.h>
#include <filesystem>
#include <thread>
#include <atomic>
#include <mutex>
#include <chrono>
#include <sstream>
#include <iomanip>
#include <map>
#include <unordered_map>
#include <fstream>
#include "ImageIO.h"
#include "TextEditor.h"
using namespace cat;
namespace fs = std::filesystem;
using DRect = D2D1_RECT_F;
inline DRect R(float x, float y, float w, float h) {
    return D2D1::RectF(x, y, x + w, y + h);
}
inline bool has(DRect r, float x, float y) {
    return x >= r.left && x <= r.right && y >= r.top && y <= r.bottom;
}
inline float width(DRect r) {
    return r.right - r.left;
}
inline float height(DRect r) {
    return r.bottom - r.top;
}
inline D2D1_COLOR_F C(unsigned hex, float alpha = 1) {
    return D2D1::ColorF((hex >> 16 & 255) / 255.f, (hex >> 8 & 255) / 255.f, (hex & 255) / 255.f, alpha);
}
inline std::wstring wide(const std::string &s) {
    int n = MultiByteToWideChar(CP_UTF8, 0, s.data(), int(s.size()), nullptr, 0);
    std::wstring v(n, 0);
    MultiByteToWideChar(CP_UTF8, 0, s.data(), int(s.size()), v.data(), n);
    return v;
}
inline uint64_t now() {
    return GetTickCount64();
}
enum Cmd {
    Home = 1,
    Open,
    Folder,
    Export,
    Batch,
    Undo,
    Redo,
    Clear,
    Crop,
    Compare,
    Theme,
    Settings,
    Help,
    Rename,
    Copy,
    Paste,
    Remove,
    Prev,
    Next,
    ZoomIn,
    ZoomOut,
    Fit,
    Actual,
    Brush,
    RectTool,
    Eraser,
    Smaller,
    Larger,
    Close,
    Minimize,
    Maximize,
    Size,
    EffectMenu,
    Strength0,
    Strength1,
    Strength2,
    Expand,
    Collapse,
    CapsuleExpand,
    PillCollapse,
    Rotate,
    CropApply,
    CropCancel,
    CropReset,
    Aspect0,
    Aspect1,
    Aspect2,
    Aspect3,
    Aspect4,
    SettingsClose,
    ResetKeys,
    Format,
    ScrubZoom = 501,
    ExportCurrent = 700,
    ExportBatch = 701,
    ThumbBase = 1000,
    KeyBase = 2000
};
struct Shortcut {
    int cmd;
    const wchar_t *label;
    UINT key, mods;
};
inline const Shortcut defaults[] = {{Brush, L"涂抹画笔", 'B', 0},
                                    {RectTool, L"矩形框选", 'R', 0},
                                    {Eraser, L"橡皮擦", 'E', 0},
                                    {Crop, L"裁剪与旋转", 'C', 0},
                                    {Smaller, L"减小笔刷", VK_OEM_4, 0},
                                    {Larger, L"增大笔刷", VK_OEM_6, 0},
                                    {Open, L"打开图片", 'O', MOD_CONTROL},
                                    {Remove, L"从队列移除", VK_DELETE, MOD_CONTROL},
                                    {Home, L"返回首页", 'W', MOD_CONTROL | MOD_SHIFT},
                                    {Export, L"导出当前图片", 'S', MOD_CONTROL},
                                    {Batch, L"批量导出", 'S', MOD_CONTROL | MOD_SHIFT},
                                    {Undo, L"撤销", 'Z', MOD_CONTROL},
                                    {Redo, L"重做", 'Z', MOD_CONTROL | MOD_SHIFT},
                                    {Clear, L"清空编辑", 'K', MOD_CONTROL | MOD_SHIFT},
                                    {Copy, L"复制结果", 'C', MOD_CONTROL},
                                    {Paste, L"粘贴图片", 'V', MOD_CONTROL},
                                    {Prev, L"上一张", VK_LEFT, MOD_CONTROL},
                                    {Next, L"下一张", VK_RIGHT, MOD_CONTROL},
                                    {ZoomIn, L"放大", VK_OEM_PLUS, MOD_CONTROL},
                                    {ZoomOut, L"缩小", VK_OEM_MINUS, MOD_CONTROL},
                                    {Fit, L"适应窗口", '0', MOD_CONTROL},
                                    {Actual, L"实际大小", '1', MOD_CONTROL}};
inline UINT modifiers() {
    return ((GetKeyState(VK_CONTROL) & 0x8000) ? MOD_CONTROL : 0) |
           ((GetKeyState(VK_SHIFT) & 0x8000) ? MOD_SHIFT : 0) |
           ((GetKeyState(VK_MENU) & 0x8000) ? MOD_ALT : 0);
}
inline std::wstring keyLabel(const Shortcut &s) {
    std::wstring v;
    if (s.mods & MOD_CONTROL)
        v += L"Ctrl + ";
    if (s.mods & MOD_SHIFT)
        v += L"Shift + ";
    if (s.mods & MOD_ALT)
        v += L"Alt + ";
    wchar_t name[80] = {};
    GetKeyNameTextW(MapVirtualKeyW(s.key, MAPVK_VK_TO_VSC) << 16, name, 80);
    if (s.key == VK_LEFT)
        v += L"←";
    else if (s.key == VK_RIGHT)
        v += L"→";
    else if (s.key == VK_DELETE)
        v += L"Delete";
    else
        v += name;
    return v;
}
struct Hit {
    int id;
    DRect r;
    bool enabled;
    std::wstring tip;
};
// Mirrors the Mac filmstrip: an expanded strip with no container at fit zoom, a glass
// dock while zoomed, and a small glass pill once the dock is collapsed.
struct DockLayout {
    enum Mode { Hidden, Expanded, Dock, Pill };
    Mode mode = Hidden;
    bool shown = false, zoomed = false;
    DRect row = {};      // expanded strip content bounds
    DRect panel = {};    // glass dock panel
    DRect pill = {};     // collapsed pill
    DRect controls = {}; // floating control pill
    DRect viewport = {}; // canvas fit area
    DRect prev = {}, next = {}, collapse = {};
    int visible = 0, start = 0;
    float tile = 54, spacing = 10, stripX = 0, scroll = 0, tilesBottom = 0, radius = 20, blockH = 0, blockBottom = 0;
    float alphaStrip = 1, alphaDock = 0, alphaPill = 0;
};
std::wstring sanitizeStem(std::wstring);
std::wstring safeName(std::wstring);
std::wstring exportStem(const Document &);
struct App {
    HWND hwnd = nullptr;
    float dpi = 96, W = 1060, H = 780;
    bool dark = false;
    int theme = 0;
    std::wstring config;
    ComPtr<ID3D11Device> d3d;
    ComPtr<IDXGISwapChain1> swap;
    ComPtr<ID2D1Factory1> d2factory;
    ComPtr<ID2D1Device> d2device;
    ComPtr<ID2D1DeviceContext> dc;
    ComPtr<ID2D1Bitmap1> target, scene, blurredScene, blurInput, imageBitmap, iconBitmap, dockBuffer;
    ComPtr<ID2D1SolidColorBrush> ink;
    ComPtr<ID2D1Effect> blur, saturate;
    ComPtr<IDWriteFactory> dw;
    std::map<int, ComPtr<IDWriteTextFormat>> textFormats;
    std::map<wchar_t, ComPtr<ID2D1PathGeometry>> iconPaths;
    std::map<wchar_t, ComPtr<ID2D1PathGeometry>> iconFillPaths;
    ComPtr<ID2D1StrokeStyle> roundStroke;
    ComPtr<ID2D1BitmapBrush1> checkerBrush;
    bool sceneDirty = true, sourceAlpha = false;
    int backBufferSync = 2;
    HANDLE frameReady = nullptr;
    bool animationActive = false;
    DRect sceneImageRect = {};
    uint64_t sceneBuildCount = 0, frameCount = 0, partialFrames = 0, fullFrames = 0;
    double lastFrameCpuMs = 0;
    TextEditor editor;
    int editing = 0;
    uint64_t caretEpoch = 0;
    bool caretVisible = true;
    DRect editRect = {};
    bool editDragging = false;
    ComPtr<IDWriteTextLayout> editLayout;
    D2D1_POINT_2F editOrigin = {};
    enum class DockMode { Auto, Expanded, Collapsed };
    DockMode dockMode = DockMode::Auto;
    DockLayout dock;
    float dockProgress = 1, dockVel = 0, pillHover = 0, pillVel = 0;
    std::vector<float> waveVel;
    bool exportMenu = false;
    bool zoomDrag = false;
    float zoomDragBase = 0;
    bool dockAnimating = false, dockSettled = true, needsPaint = false, dockHoverAnim = false;
    bool hitsLocked = false;
    uint64_t lastChromeHash = 0;
    DRect partialRegion = {};
    uint64_t dockBufferKey = 0, tileUploads = 0;
    DRect dockBufferRect = {};
    std::vector<ComPtr<ID2D1Bitmap1>> tiles;
    std::map<uint64_t, ComPtr<ID2D1RoundedRectangleGeometry>> panelShapes;
    ComPtr<ID2D1GradientStopCollection> shineStops, edgeStops, pointerStops;
    ComPtr<ID2D1LinearGradientBrush> shineBrush, edgeBrush;
    ComPtr<ID2D1RadialGradientBrush> pointerBrush;
    int glassTheme = -1;
    std::vector<float> luma;
    int lumaCols = 0, lumaRows = 0;
    std::chrono::steady_clock::time_point animationClock = std::chrono::steady_clock::now();
    std::unordered_map<int, float> hoverAlpha, pressAlpha;
    float titleHover = 0.f;
    float zoomZoneHover[3] = {};
    float aspectPos = 0.f, aspectVel = 0.f;
    float stripScroll = 0.f, stripScrollVel = 0.f, stripScrollTarget = 0.f;
    bool stripManualScroll = false;

    std::vector<Document> docs;
    int index = -1;
    std::shared_ptr<Image> source, preview;
    std::shared_ptr<Renderer> renderer = std::make_shared<Renderer>();
    std::vector<ComPtr<ID2D1Bitmap1>> views;
    uint64_t bitmapUploads = 0, selectionCount = 0;
    int cacheWindow = 16;
    bool headless = false;
    std::vector<Hit> hits;
    std::vector<Shortcut> keys;
    Tool tool = Tool::Brush;
    float brushSize = 36, zoom = 0, panX = 0, panY = 0;
    float zoomTarget = 0, zoomAnchorX = 0, zoomAnchorY = 0;
    bool fitAnimating = false;
    uint64_t bandFrames = 0;
    bool comparing = false, space = false, previewDirty = false;
    bool cropping = false;
    State cropBefore;
    Rect selection;
    Rect cropSelStart;
    int cropHandle = 0;
    bool cropMoving = false;
    int aspect = 0;
    int dialog = 0;             // 1 import choice, 2 unsaved confirm, 3 error
    int dialogNext = 0;         // 1 append import, 2 replace import, 3 remove image
    std::wstring dialogTitle, dialogText, dialogError, dialogPrimary = L"继续";
    std::vector<std::wstring> pendingPaths;
    int thumbMenu = -1;
    bool thumbMenuJustOpened = false;
    int removeTarget = -1;
    float thumbMenuX = 0, thumbMenuY = 0;
    bool fastScene = false;
    uint64_t interactUntil = 0, quietUntil = 0;
    DRect imageRect = {};
    float mouseX = -1000, mouseY = -1000, downX = 0, downY = 0, oldPanX = 0, oldPanY = 0;
    bool tracking = false, drawing = false, panning = false, selecting = false, stripDrag = false;
    int pressed = 0, hover = 0;
    Stroke live;
    float toolPos = 0, toolVel = 0, strengthPos = 1, strengthVel = 0;
    std::vector<float> waves;
    ULONGLONG gestureDistance = 0;
    POINT gesturePoint = {};
    bool settings = false, effectPicker = false, tooltipVisible = false;
    int settingScroll = 0, captureKey = -1;
    std::wstring toast;
    uint64_t toastUntil = 0, hoverAt = 0;
    std::wstring tooltip;
    bool jpeg = false;
    bool busy = false;
    std::thread worker;
    std::mutex jobMutex;
    std::vector<Document> imported;
    std::vector<std::wstring> importErrors;
    std::wstring jobError;
    int jobKind = 0;
    int progress = 0, total = 0;
    std::vector<int> exported;
    static constexpr UINT JobDone = WM_APP + 1, Progress = WM_APP + 2;
    ~App() {
        if (frameReady)
            CloseHandle(frameReady);

        if (worker.joinable())
            worker.join();
    }
    Document *doc() {
        return index >= 0 && index < int(docs.size()) ? &docs[index] : nullptr;
    }
    const Document *doc() const {
        return index >= 0 && index < int(docs.size()) ? &docs[index] : nullptr;
    }
    unsigned fg() const {
        return dark ? 0xf2f3f7 : 0x171a20;
    }
    unsigned muted() const {
        return dark ? 0xb4bac6 : 0x4b505b;
    }
    static constexpr float TopY = 14, TopH = 44, Tile = 58, TileGap = 11, StripPad = 8,
                           ArrowW = 32, ArrowH = 44, CounterW = 58, ExpandedH = 106, DockStripH = 86,
                           PillH = 36, StripTopPad = 12, ExpandedBottomPad = 8, OtherBottomPad = 14,
                           StackGap = 8, ControlsH = 48, PillBlockH = 44, BlurScale = 0.5f,
                           MinBrush = 8.f, MaxBrush = 120.f;
    float snapPx(float v) const {
        float s = dpi / 96.f;
        return s > 0 ? std::round(v * s) / s : v;
    }
    DRect snapRect(DRect r) const {
        return {snapPx(r.left), snapPx(r.top), snapPx(r.right), snapPx(r.bottom)};
    }
    float hoverAmount(int id) const;
    float pressAmount(int id) const;
    float brushDiameterPx() const;
    bool isDockHitId(int id) const;
    void init(HWND);
    void graphics();
    void targets();
    void dropGraphics();
    void refresh(bool reset = false);
    void paint();
    void paintPartial();
    void paintDockBand();
    void sceneDraw();
    void overlay();
    void topbar();
    void computeLayout();
    bool dockWantsExpanded();
    void activateDocument(int);
    void trimDocumentCaches();
    void beginEdit(int);
    bool finishEdit(bool cancel = false);
    void editText(const std::wstring &);
    bool editKey(UINT, UINT);
    void drawEditor();
    void editPointer(float, float, bool extend);
    bool editIme(LPARAM);
    void positionEditor();
    void drawDockCollapse(float alpha);
    void drawThumbMenu();
    void drawDialogs();
    void dialogChoice(int choice);
    void startImport(std::vector<std::wstring> paths);
    void clearQueue();
    void removeNow(int target = -1);
    void cropStart(float x, float y);
    void cropDrag(float x, float y);
    int cropHitTest(float x, float y);
    void drawSelectionPill(DRect);

    void controls();
    void segmented(DRect track, const wchar_t *const *labels, const wchar_t *icons, int count,
                   int selected, float thumb, int idBase, bool enabled, bool strong = false);
    void zoomControl(DRect r);
    void dockTile(int docIndex, DRect base, float wave, bool selected, float alpha, float maxScale,
                  float maxLift);
    void dockLayer(bool partial);
    void buildDockBuffer();
    void drawPill(float alpha);
    void drawExportMenu();
    float backdropLuma(DRect);
    void buildLuma();
    ComPtr<ID2D1RoundedRectangleGeometry> panelShape(DRect, float radius);
    ComPtr<ID2D1Bitmap1> tileTexture(const Image &);
    void buildTiles();
    uint64_t stateHash();
    void settingsDraw();
    void fill(DRect, unsigned, float = 1, float radius = 0);
    void outline(DRect, unsigned, float = 1, float stroke = 1, float radius = 0);
    void softShadow(DRect r, float radius, float alpha, float dy, float maxSpread, float peakAlpha,
                    int steps = 14, unsigned color = 0x060913);
    IDWriteTextFormat *ensureTextFormat(float = 12, bool = false, bool = false, bool = false);
    float measureText(const std::wstring &, float = 12, bool = false);
    void text(const std::wstring &, DRect, float = 12, unsigned = 0, bool = false, bool = false,
              bool = false, float alpha = 1.f);
    void glyph(wchar_t, DRect, float = 16, unsigned = 0, float alpha = 1);
    void line(float, float, float, float, unsigned, float = 1, float = 1);
    void lineRound(float, float, float, float, unsigned, float = 1, float = 1);
    void glassPanel(DRect, float radius = 20, bool sheen = false);
    void glassMaterial(DRect, float radius, float alpha, D2D1_POINT_2F offset = {});
    void pointerSheen(DRect, float radius);
    void button(int, DRect, const std::wstring &, const std::wstring &, bool = true, bool = false);
    void iconButton(int, DRect, wchar_t, const std::wstring &, bool = true, bool = false,
                    float iconSize = 18.f);
    void registerHit(int, DRect, const std::wstring &, bool = true);
    ComPtr<ID2D1Bitmap1> bitmap(const Image &);
    void drawImage(ID2D1Bitmap1 *, DRect, float = 1, bool fast = false);
    DRect currentImageRect();
    Point sourcePoint(float, float);
    void fit() {
        dockMode = DockMode::Auto;
        zoom = 0;
        zoomTarget = 0;
        fitAnimating = false;
        panX = panY = 0;
        fastScene = false;
        quietUntil = now() + 200;
        sceneDirty = true;
    }
    void animateFit();
    void command(int);
    void open(bool folder = false);
    void import(std::vector<std::wstring>);
    void select(int);
    void exportImages(bool);
    void paste();
    void changed(State);
    void setEffect(Effect);
    void setStrength(int);
    void beginCrop();
    float cropTargetRatio() const;
    void cropRatio(bool resetFirst = false);
    int resolveSegment(int base, int count, float x, float &pos, float &vel);
    void zoomAt(float, float, float);
    void zoomTo(float, float, float);
    int dirtyCount();
    void requestClose();
    void requestHome();
    void goHome();
    void showHelp();
    void notice(const std::wstring &);
    void error(const std::wstring &);
    void down(float, float, bool = false);
    void move(float, float);
    void up(float, float, bool = false);
    bool cancelGesture();
    void wheel(float, float, float);
    void key(UINT, bool);
    void savePrefs();
    void loadPrefs();
    bool isAnimated();
    void completed();
};
