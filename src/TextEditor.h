#pragma once
#include <algorithm>
#include <string>
#include <vector>
struct TextEditor {
    std::wstring value, original, composition;
    size_t caret = 0, anchor = 0;
    int compositionCursor = 0;
    float scroll = 0;
    bool error = false;
    struct Snapshot {
        std::wstring value;
        size_t caret, anchor;
    };
    std::vector<Snapshot> history, redo;
    void remember() {
        history.push_back({value, caret, anchor});
        if (history.size() > 100)
            history.erase(history.begin());
        redo.clear();
    }
    void undo() {
        if (history.empty())
            return;
        redo.push_back({value, caret, anchor});
        auto state = std::move(history.back());
        history.pop_back();
        value = std::move(state.value);
        caret = state.caret;
        anchor = state.anchor;
        error = false;
    }
    void repeat() {
        if (redo.empty())
            return;
        history.push_back({value, caret, anchor});
        auto state = std::move(redo.back());
        redo.pop_back();
        value = std::move(state.value);
        caret = state.caret;
        anchor = state.anchor;
        error = false;
    }

    size_t left() const {
        return std::min(caret, anchor);
    }
    size_t right() const {
        return std::max(caret, anchor);
    }
    bool selected() const {
        return caret != anchor;
    }
    static size_t previous(const std::wstring &s, size_t p) {
        if (!p)
            return 0;
        --p;
        if (p && s[p] >= 0xdc00 && s[p] <= 0xdfff && s[p - 1] >= 0xd800 && s[p - 1] <= 0xdbff)
            --p;
        return p;
    }
    static size_t next(const std::wstring &s, size_t p) {
        if (p >= s.size())
            return s.size();
        if (s[p] >= 0xd800 && s[p] <= 0xdbff && p + 1 < s.size() && s[p + 1] >= 0xdc00 && s[p + 1] <= 0xdfff)
            return p + 2;
        return p + 1;
    }
    void begin(std::wstring text) {
        value = original = std::move(text);
        anchor = 0;
        caret = value.size();
        composition.clear();
        history.clear();
        redo.clear();
        scroll = 0;
        error = false;
    }
    void eraseSelection() {
        size_t a = left(), b = right();
        value.erase(a, b - a);
        caret = anchor = a;
    }
    void insert(std::wstring text, size_t limit) {
        remember();
        text.erase(std::remove_if(text.begin(), text.end(), [](wchar_t c) { return c < 32; }), text.end());
        eraseSelection();
        if (value.size() >= limit)
            text.clear();
        else if (value.size() + text.size() > limit)
            text.resize(limit - value.size());
        if (!text.empty() && text.back() >= 0xd800 && text.back() <= 0xdbff)
            text.pop_back();
        value.insert(caret, text);
        caret += text.size();
        anchor = caret;
        error = false;
    }
    void backspace() {
        remember();
        if (selected()) {
            eraseSelection();
            return;
        }
        size_t p = previous(value, caret);
        value.erase(p, caret - p);
        caret = anchor = p;
        error = false;
    }
    void remove() {
        remember();
        if (selected()) {
            eraseSelection();
            return;
        }
        value.erase(caret, next(value, caret) - caret);
        error = false;
    }
    void move(size_t pos, bool extend) {
        caret = std::min(pos, value.size());
        if (!extend)
            anchor = caret;
        error = false;
    }
};
