#include "Core.h"
namespace cat {
Image resize(const Image &a, int limit) {
    if (a.empty() || limit <= 0 || std::max(a.w, a.h) <= limit)
        return a;
    double s = double(limit) / std::max(a.w, a.h);
    Image b(std::max(1, int(a.w * s + .5)), std::max(1, int(a.h * s + .5)));
    for (int y = 0; y < b.h; y++)
        for (int x = 0; x < b.w; x++) {
            float fx = (x + .5f) * a.w / b.w - .5f, fy = (y + .5f) * a.h / b.h - .5f;
            int x0 = std::clamp(int(std::floor(fx)), 0, a.w - 1),
                y0 = std::clamp(int(std::floor(fy)), 0, a.h - 1), x1 = std::min(x0 + 1, a.w - 1),
                y1 = std::min(y0 + 1, a.h - 1);
            float tx = std::clamp(fx - x0, 0.f, 1.f), ty = std::clamp(fy - y0, 0.f, 1.f);
            uint32_t p = 0;
            for (int c = 0; c < 4; c++) {
                auto at = [&](int X, int Y) {
                    return float((a.pixels[size_t(Y) * a.w + X] >> (c * 8)) & 255);
                };
                int v = int((at(x0, y0) * (1 - tx) + at(x1, y0) * tx) * (1 - ty) +
                            (at(x0, y1) * (1 - tx) + at(x1, y1) * tx) * ty + .5f);
                p |= uint32_t(v) << (c * 8);
            }
            b.pixels[size_t(y) * b.w + x] = p;
        }
    return b;
}
Image transform(const Image &a, const Rect &r, int turns) {
    if (a.empty())
        return {};
    int x0 = std::clamp(int(std::round(r.x * a.w)), 0, a.w - 1),
        y0 = std::clamp(int(std::round(r.y * a.h)), 0, a.h - 1);
    int w = std::clamp(int(std::round(r.w * a.w)), 1, a.w - x0),
        h = std::clamp(int(std::round(r.h * a.h)), 1, a.h - y0);
    int t = (turns % 4 + 4) % 4;
    Image out(t % 2 ? h : w, t % 2 ? w : h);
    for (int y = 0; y < h; y++)
        for (int x = 0; x < w; x++) {
            int X = x, Y = y;
            if (t == 1) {
                X = h - 1 - y;
                Y = x;
            }
            if (t == 2) {
                X = w - 1 - x;
                Y = h - 1 - y;
            }
            if (t == 3) {
                X = y;
                Y = w - 1 - x;
            }
            out.pixels[size_t(Y) * out.w + X] = a.pixels[size_t(y + y0) * a.w + x + x0];
        }
    return out;
}
Point viewToSource(Point p, const State &s) {
    Point q = p;
    switch (s.turns % 4) {
    case 1:
        q = {p.y, 1 - p.x};
        break;
    case 2:
        q = {1 - p.x, 1 - p.y};
        break;
    case 3:
        q = {1 - p.y, p.x};
        break;
    }
    return {s.crop.x + q.x * s.crop.w, s.crop.y + q.y * s.crop.h};
}
Rect cropFromView(Rect r, const State &s) {
    Point a = viewToSource({r.x, r.y}, s), b = viewToSource({r.x + r.w, r.y + r.h}, s);
    return {std::min(a.x, b.x), std::min(a.y, b.y), std::abs(a.x - b.x), std::abs(a.y - b.y)};
}
void paintMask(std::vector<uint8_t> &m, int w, int h, const Stroke &s, float scale, uint8_t value) {
    if (s.tool == Tool::Eraser)
        value = 0;
    if (s.tool == Tool::Rectangle) {
        int l = std::clamp(int(std::floor(s.rect.x * scale)), 0, w),
            t = std::clamp(int(std::floor(s.rect.y * scale)), 0, h),
            r = std::clamp(int(std::ceil((s.rect.x + s.rect.w) * scale)), 0, w),
            b = std::clamp(int(std::ceil((s.rect.y + s.rect.h) * scale)), 0, h);
        for (int y = t; y < b; y++)
            std::fill(m.begin() + size_t(y) * w + l, m.begin() + size_t(y) * w + r, value);
        return;
    }
    float rad = std::max(.5f, s.diameter * scale / 2);
    for (size_t i = 0; i < s.points.size(); i++) {
        Point a = s.points[i ? i - 1 : 0], b = s.points[i];
        a.x *= scale;
        a.y *= scale;
        b.x *= scale;
        b.y *= scale;
        int l = std::max(0, int(std::floor(std::min(a.x, b.x) - rad))),
            r = std::min(w, int(std::ceil(std::max(a.x, b.x) + rad))),
            t = std::max(0, int(std::floor(std::min(a.y, b.y) - rad))),
            bt = std::min(h, int(std::ceil(std::max(a.y, b.y) + rad)));
        float dx = b.x - a.x, dy = b.y - a.y, len = dx * dx + dy * dy;
        for (int y = t; y < bt; y++)
            for (int x = l; x < r; x++) {
                float u =
                    len > 0 ? std::clamp(((x + .5f - a.x) * dx + (y + .5f - a.y) * dy) / len, 0.f, 1.f) : 0;
                float xx = x + .5f - a.x - u * dx, yy = y + .5f - a.y - u * dy;
                if (xx * xx + yy * yy <= rad * rad)
                    m[size_t(y) * w + x] = value;
            }
    }
}
static Image box(const Image &a, int radius, bool horizontal) {
    Image b(a.w, a.h);
    int n = horizontal ? a.w : a.h, lines = horizontal ? a.h : a.w;
    for (int l = 0; l < lines; l++) {
        int64_t sums[4] = {};
        auto idx = [&](int p) {
            p = std::clamp(p, 0, n - 1);
            return horizontal ? size_t(l) * a.w + p : size_t(p) * a.w + l;
        };
        auto add = [&](int p, int sign) {
            auto v = a.pixels[idx(p)];
            for (int c = 0; c < 4; c++)
                sums[c] += sign * int((v >> (c * 8)) & 255);
        };
        for (int k = -radius; k <= radius; k++)
            add(k, 1);
        for (int p = 0; p < n; p++) {
            uint32_t v = 0;
            for (int c = 0; c < 4; c++)
                v |= uint32_t(sums[c] / (radius * 2 + 1)) << (c * 8);
            b.pixels[idx(p)] = v;
            add(p - radius, -1);
            add(p + radius + 1, 1);
        }
    }
    return b;
}
Image makeEffect(const Image &a, Effect e, int strength, int ow, int oh) {
    if (a.empty())
        return {};
    strength = std::clamp(strength, 0, 2);
    Image b(a.w, a.h);
    float s = float(a.w) / ow;
    int dim = std::max(ow, oh);
    if (e == Effect::Solid) {
        int grays[] = {20, 133, 240};
        uint32_t v = uint32_t(grays[strength]);
        std::fill(b.pixels.begin(), b.pixels.end(), 0xff000000u | v | (v << 8) | (v << 16));
        return b;
    }
    if (e == Effect::Blur) {
        int div[] = {150, 80, 44}, minimum[] = {4, 8, 14};
        int radius =
            std::max(1, int(std::max(minimum[strength], int(std::round(float(dim) / div[strength]))) * s));
        b = a;
        for (int i = 0; i < 3; i++) {
            b = box(b, radius, true);
            b = box(b, radius, false);
        }
        return b;
    }
    int div[] = {110, 65, 38}, minimum[] = {6, 10, 16};
    int block =
        std::max(2, int(std::max(minimum[strength], int(std::round(float(dim) / div[strength]))) * s));
    for (int y = 0; y < a.h; y += block)
        for (int x = 0; x < a.w; x += block) {
            int r = std::min(a.w, x + block), bt = std::min(a.h, y + block);
            uint64_t sums[4] = {};
            for (int yy = y; yy < bt; yy++)
                for (int xx = x; xx < r; xx++) {
                    uint32_t p = a.pixels[size_t(yy) * a.w + xx];
                    for (int c = 0; c < 4; c++)
                        sums[c] += (p >> (c * 8)) & 255;
                }
            uint32_t p = 0;
            int count = (r - x) * (bt - y);
            for (int c = 0; c < 4; c++)
                p |= uint32_t(sums[c] / count) << (c * 8);
            for (int yy = y; yy < bt; yy++)
                std::fill(b.pixels.begin() + size_t(yy) * a.w + x, b.pixels.begin() + size_t(yy) * a.w + r,
                          p);
        }
    return b;
}
Image composite(const Image &a, const Image &fx, const std::vector<uint8_t> &m) {
    Image b = a;
    for (size_t i = 0; i < m.size(); i++)
        if (m[i])
            b.pixels[i] = fx.pixels[i];
    return b;
}
// The label mask records the topmost stroke's immutable effect preset at each pixel.
// Erasing writes label zero, restoring source pixels regardless of earlier effect types.
static uint8_t effectCode(const Stroke &stroke) {
    return stroke.tool == Tool::Eraser
               ? 0
               : uint8_t(1 + int(stroke.effect) * 3 + std::clamp(stroke.strength, 0, 2));
}
Image Renderer::render(const Image &a, const State &s, int maxSide, const Stroke *live, bool original,
                       int originalW, int originalH) {
    int ow = originalW > 0 ? originalW : a.w, oh = originalH > 0 ? originalH : a.h;
    if (owner != &a || coordinateW != ow || coordinateH != oh || base.empty() ||
        (maxSide > 0 && std::max(base.w, base.h) != std::min(maxSide, std::max(a.w, a.h))) ||
        (maxSide <= 0 && base.w != a.w)) {
        reset();
        base = resize(a, maxSide);
        owner = &a;
        coordinateW = ow;
        coordinateH = oh;
    }
    if (original || (s.strokes.empty() && !live)) {
        liveOwner = nullptr;
        liveCount = 0;
        return transform(base, s.crop, s.turns);
    }
    const size_t count = size_t(base.w) * base.h;
    const float scale = float(base.w) / ow;
    bool prefix = mask.size() == count && maskedStrokes.size() <= s.strokes.size();
    if (prefix)
        for (size_t i = 0; i < maskedStrokes.size(); ++i)
            if (maskedStrokes[i] != s.strokes[i]) {
                prefix = false;
                break;
            }
    bool changed = !prefix || maskedStrokes.size() != s.strokes.size();
    if (!prefix) {
        mask.assign(count, 0);
        maskedStrokes.clear();
    }
    for (size_t i = maskedStrokes.size(); i < s.strokes.size(); ++i)
        paintMask(mask, base.w, base.h, *s.strokes[i], scale, effectCode(*s.strokes[i]));
    maskedStrokes = s.strokes;
    const std::vector<uint8_t> *labels = &mask;
    if (live) {
        int code = effectCode(*live);
        if (changed || liveOwner != live || liveCount > live->points.size() || liveTool != live->tool ||
            liveDiameter != live->diameter || liveCode != code || liveCount == 0) {
            liveMask = mask;
            liveCount = 0;
        }
        if (live->tool == Tool::Rectangle) {
            liveMask = mask;
            paintMask(liveMask, base.w, base.h, *live, scale, uint8_t(code));
        } else if (liveCount < live->points.size()) {
            Stroke tail;
            tail.tool = live->tool;
            tail.diameter = live->diameter;
            tail.points.assign(live->points.begin() + (liveCount ? liveCount - 1 : 0), live->points.end());
            paintMask(liveMask, base.w, base.h, tail, scale, uint8_t(code));
        }
        liveOwner = live;
        liveCount = live->points.size();
        liveTool = live->tool;
        liveDiameter = live->diameter;
        liveCode = code;
        labels = &liveMask;
    } else {
        liveOwner = nullptr;
        liveCount = 0;
    }
    std::array<bool, 9> used = {};
    for (uint8_t code : *labels)
        if (code)
            used[code - 1] = true;
    Image result = base;
    // Export releases each full-resolution effect before generating the next one.
    for (int i = 0; i < 9; i++)
        if (used[i]) {
            std::shared_ptr<Image> effect = maxSide > 0 ? effectCache[i] : nullptr;
            if (!effect) {
                effect = std::make_shared<Image>(makeEffect(base, Effect(i / 3), i % 3, ow, oh));
                if (maxSide > 0)
                    effectCache[i] = effect;
            }
            for (size_t p = 0; p < count; p++)
                if ((*labels)[p] == i + 1)
                    result.pixels[p] = effect->pixels[p];
        }
    return transform(result, s.crop, s.turns);
}
} // namespace cat
