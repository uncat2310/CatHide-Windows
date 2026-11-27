#pragma once
#include <algorithm>
#include <array>
#include <cmath>
#include <cstdint>
#include <memory>
#include <string>
#include <vector>
namespace cat {
struct Point {
    float x = 0, y = 0;
};
struct Rect {
    float x = 0, y = 0, w = 1, h = 1;
};
struct Image {
    int w = 0, h = 0;
    std::vector<uint32_t> pixels; // premultiplied BGRA, top-down
    Image() = default;
    Image(int W, int H) : w(W), h(H), pixels(size_t(W) * H) {}
    bool empty() const {
        return pixels.empty();
    }
};
enum class Tool { Brush, Rectangle, Eraser };
enum class Effect { Mosaic, Blur, Solid };
struct Stroke {
    Tool tool = Tool::Brush;
    float diameter = 36;
    Effect effect = Effect::Mosaic;
    int strength = 1;
    std::vector<Point> points;
    Rect rect;
};
struct State {
    std::vector<std::shared_ptr<const Stroke>> strokes;
    Rect crop;
    int turns = 0;
    Effect effect = Effect::Mosaic;
    int strength = 1;
    uint64_t revision = 0;
};
class Renderer;
struct Document {
    std::wstring path, name;
    Image thumbnail;
    std::shared_ptr<Image> quickPreview, displayPreview;
    std::shared_ptr<Renderer> renderCache;
    bool alpha = false;
    int pixelW = 0, pixelH = 0;
    std::shared_ptr<Image> memory;
    State state;
    std::vector<State> undo, redo;
    uint64_t serial = 0, saved = 0;
    bool hasExport = false;
    bool customName = false;
    bool dirty() const {
        return state.revision != saved;
    }
    bool edited() const {
        return !state.strokes.empty() || state.turns || state.crop.x != 0 || state.crop.y != 0 ||
               state.crop.w != 1 || state.crop.h != 1;
    }
    void commit(State next) {
        undo.push_back(state);
        redo.clear();
        next.revision = ++serial;
        state = std::move(next);
    }
    void back() {
        if (undo.empty())
            return;
        redo.push_back(state);
        state = undo.back();
        undo.pop_back();
    }
    void forward() {
        if (redo.empty())
            return;
        undo.push_back(state);
        state = redo.back();
        redo.pop_back();
    }
};
Image resize(const Image &, int maxSide);
Image transform(const Image &, const Rect &, int turns);
Point viewToSource(Point uv, const State &);
Rect cropFromView(Rect uv, const State &);
void paintMask(std::vector<uint8_t> &, int w, int h, const Stroke &, float scale, uint8_t value = 255);
Image makeEffect(const Image &, Effect, int strength, int originalW, int originalH);
Image composite(const Image &, const Image &, const std::vector<uint8_t> &);
class Renderer {
    Image base;
    std::array<std::shared_ptr<Image>, 9> effectCache;
    const Image *owner = nullptr;
    int coordinateW = 0, coordinateH = 0;
    std::vector<uint8_t> mask, liveMask;
    std::vector<std::shared_ptr<const Stroke>> maskedStrokes;
    const Stroke *liveOwner = nullptr;
    size_t liveCount = 0;
    Tool liveTool = Tool::Brush;
    float liveDiameter = 0;
    int liveCode = -1;

  public:
    // Used only after the same source pixel buffer has been moved to another Image object.
    void relocateSource(const Image &image) {
        owner = &image;
    }
    void reset() {
        owner = nullptr;
        for (auto &effect : effectCache)
            effect.reset();
        mask.clear();
        maskedStrokes.clear();
        liveMask.clear();
        liveOwner = nullptr;
        liveCount = 0;
    }
    bool cached() const {
        if (!mask.empty() || !maskedStrokes.empty())
            return true;
        for (const auto &effect : effectCache)
            if (effect)
                return true;
        return false;
    }
    Image render(const Image &, const State &, int maxSide = 1600, const Stroke *live = nullptr,
                 bool original = false, int originalW = 0, int originalH = 0);
};
} // namespace cat
