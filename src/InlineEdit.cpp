#include "App.h"
void App::positionEditor() {
    for (const auto &hit : hits)
        if (hit.id == editing) {
            editRect = hit.r;
            return;
        }
}
void App::beginEdit(int id) {
    if (!doc() || busy || !(id == Rename || id == Size))
        return;
    if (editing == id)
        return;
    if (editing && !finishEdit(false))
        return;
    effectPicker = false;
    editing = id;
    editor.begin(id == Rename ? fs::path(doc()->name).stem().wstring() : std::to_wstring(int(brushSize)));
    caretEpoch = now();
    caretVisible = true;
    positionEditor();
    if (!headless) {
        SetFocus(hwnd);
        if (id == Rename)
            ImmAssociateContextEx(hwnd, nullptr, IACE_DEFAULT);
        else
            ImmAssociateContextEx(hwnd, nullptr, 0);
    }
    InvalidateRect(hwnd, nullptr, FALSE);
}
bool App::finishEdit(bool cancel) {
    if (!editing)
        return true;
    if (!cancel && doc()) {
        if (editing == Size) {
            wchar_t *end = nullptr;
            long n = wcstol(editor.value.c_str(), &end, 10);
            if (editor.value.empty() || *end || n < int(MinBrush) || n > int(MaxBrush)) {
                editor.error = true;
                InvalidateRect(hwnd, nullptr, FALSE);
                return false;
            }
            brushSize = float(n);
        } else if (!editor.value.empty()) {
            std::wstring cleaned = sanitizeStem(editor.value);
            if (!cleaned.empty()) {
                std::wstring ext = fs::path(doc()->name).extension().wstring();
                std::wstring next = cleaned + ext;
                if (next != doc()->name) {
                    doc()->name = next;
                    doc()->customName = true;
                }
            }
        }
    }
    editing = 0;
    editor.composition.clear();
    if (!headless)
        ImmAssociateContextEx(hwnd, nullptr, 0);
    InvalidateRect(hwnd, nullptr, FALSE);
    return true;
}
void App::editText(const std::wstring &value) {
    if (!editing)
        return;
    editor.insert(value, editing == Size ? 4 : 180);
    caretEpoch = now();
    caretVisible = true;
    InvalidateRect(hwnd, nullptr, FALSE);
}
bool App::editKey(UINT key, UINT mods) {
    if (!editing)
        return false;
    bool shift = (mods & MOD_SHIFT) != 0, ctrl = (mods & MOD_CONTROL) != 0;
    if (key == VK_RETURN) {
        if (editor.composition.empty())
            finishEdit(false);
        return true;
    }
    if (key == VK_ESCAPE) {
        if (!editor.composition.empty()) {
            if (!headless) {
                HIMC context = ImmGetContext(hwnd);
                if (context) {
                    ImmNotifyIME(context, NI_COMPOSITIONSTR, CPS_CANCEL, 0);
                    ImmReleaseContext(hwnd, context);
                }
            }
            editor.composition.clear();
        } else
            finishEdit(true);
        return true;
    }
    if (ctrl && key == 'Z') {
        if (shift)
            editor.repeat();
        else
            editor.undo();
    } else if (ctrl && key == 'Y')
        editor.repeat();
    else if (key == VK_TAB) {
        int next = editing == Rename ? Size : Rename;
        if (finishEdit(false))
            beginEdit(next);
        return true;
    } else if (ctrl && key == 'A') {
        editor.anchor = 0;
        editor.caret = editor.value.size();
    } else if (ctrl && (key == 'C' || key == 'X')) {
        if (editor.selected() && !headless && OpenClipboard(hwnd)) {
            auto text = editor.value.substr(editor.left(), editor.right() - editor.left());
            HGLOBAL data = GlobalAlloc(GMEM_MOVEABLE, (text.size() + 1) * sizeof(wchar_t));
            if (data) {
                void *p = GlobalLock(data);
                memcpy(p, text.c_str(), (text.size() + 1) * sizeof(wchar_t));
                GlobalUnlock(data);
                EmptyClipboard();
                if (!SetClipboardData(CF_UNICODETEXT, data))
                    GlobalFree(data);
            }
            CloseClipboard();
            if (key == 'X') {
                editor.remember();
                editor.eraseSelection();
            }
        }
    } else if (ctrl && key == 'V') {
        if (!headless && OpenClipboard(hwnd)) {
            HANDLE data = GetClipboardData(CF_UNICODETEXT);
            if (data) {
                const wchar_t *p = static_cast<const wchar_t *>(GlobalLock(data));
                if (p) {
                    size_t cap = std::min(size_t(GlobalSize(data) / sizeof(wchar_t)),
                                          size_t(editing == Size ? 32 : 256));
                    size_t n = 0;
                    while (n < cap && p[n])
                        n++;
                    std::wstring text(p, n);
                    GlobalUnlock(data);
                    editor.insert(std::move(text), editing == Size ? 4 : 180);
                }
            }
            CloseClipboard();
        }
    } else if (key == VK_LEFT) {
        size_t p =
            editor.selected() && !shift ? editor.left() : TextEditor::previous(editor.value, editor.caret);
        if (ctrl) {
            while (p && editor.value[p - 1] != L' ')
                p = TextEditor::previous(editor.value, p);
        }
        editor.move(p, shift);
    } else if (key == VK_RIGHT) {
        size_t p =
            editor.selected() && !shift ? editor.right() : TextEditor::next(editor.value, editor.caret);
        if (ctrl) {
            while (p < editor.value.size() && editor.value[p] != L' ')
                p = TextEditor::next(editor.value, p);
        }
        editor.move(p, shift);
    } else if (key == VK_HOME)
        editor.move(0, shift);
    else if (key == VK_END)
        editor.move(editor.value.size(), shift);
    else if (key == VK_BACK)
        editor.backspace();
    else if (key == VK_DELETE)
        editor.remove();
    caretEpoch = now();
    caretVisible = true;
    InvalidateRect(hwnd, nullptr, FALSE);
    return true;
}
bool App::editIme(LPARAM flags) {
    if (!editing || headless)
        return false;
    HIMC context = ImmGetContext(hwnd);
    if (!context)
        return false;
    auto read = [&](DWORD what) {
        LONG bytes = ImmGetCompositionStringW(context, what, nullptr, 0);
        std::wstring text(bytes > 0 ? size_t(bytes) / 2 : 0, 0);
        if (bytes > 0)
            ImmGetCompositionStringW(context, what, text.data(), bytes);
        return text;
    };
    if (flags & GCS_RESULTSTR) {
        editor.composition.clear();
        editText(read(GCS_RESULTSTR));
    }
    if (flags & GCS_COMPSTR) {
        editor.composition = read(GCS_COMPSTR);
        editor.compositionCursor = int(ImmGetCompositionStringW(context, GCS_CURSORPOS, nullptr, 0));
    }
    ImmReleaseContext(hwnd, context);
    InvalidateRect(hwnd, nullptr, FALSE);
    return true;
}
void App::drawEditor() {
    if (!editing || !dw)
        return;
    DRect r = editRect;
    float padding = editing == Size ? 6.f : 12.f, available = width(r) - 2 * padding;
    std::wstring display = editor.value;
    display.insert(editor.caret, editor.composition);
    ComPtr<IDWriteTextFormat> format;
    dw->CreateTextFormat(L"Microsoft YaHei UI", nullptr, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_STYLE_NORMAL,
                         DWRITE_FONT_STRETCH_NORMAL, 13, L"zh-CN", &format);
    format->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    ComPtr<IDWriteTextLayout> layout;
    dw->CreateTextLayout(display.c_str(), UINT(display.size()), format.Get(), 20000, 40, &layout);
    DWRITE_TEXT_METRICS metrics;
    layout->GetMetrics(&metrics);
    float cx = 0, cy = 0;
    DWRITE_HIT_TEST_METRICS hit;
    UINT caret =
        UINT(editor.caret + (editor.composition.empty()
                                 ? 0
                                 : std::clamp(editor.compositionCursor, 0, int(editor.composition.size()))));
    layout->HitTestTextPosition(caret, FALSE, &cx, &cy, &hit);
    float originX = r.left + padding, originY = r.top + (height(r) - metrics.height) / 2;
    if (metrics.widthIncludingTrailingWhitespace < available) {
        originX += (available - metrics.widthIncludingTrailingWhitespace) / 2;
        editor.scroll = 0;
    } else {
        if (cx - editor.scroll > available - 2)
            editor.scroll = cx - available + 2;
        if (cx < editor.scroll)
            editor.scroll = cx;
        originX -= editor.scroll;
    }
    editLayout = layout;
    editOrigin = {originX, originY};
    dc->PushAxisAlignedClip(R(r.left + padding, r.top + 3, available, height(r) - 6),
                            D2D1_ANTIALIAS_MODE_ALIASED);
    if (editor.selected() && editor.composition.empty()) {
        UINT count = 0;
        layout->HitTestTextRange(UINT(editor.left()), UINT(editor.right() - editor.left()), originX, originY,
                                 nullptr, 0, &count);
        std::vector<DWRITE_HIT_TEST_METRICS> regions(count);
        if (count)
            layout->HitTestTextRange(UINT(editor.left()), UINT(editor.right() - editor.left()), originX,
                                     originY, regions.data(), count, &count);
        for (const auto &region : regions)
            fill(R(region.left - 1, region.top, region.width + 2, region.height), 0x0A84FF,
                 dark ? .36f : .20f, 3);
    }
    ink->SetColor(C(fg()));
    dc->DrawTextLayout({originX, originY}, layout.Get(), ink.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
    if (!editor.composition.empty()) {
        float x1, y1, x2, y2;
        layout->HitTestTextPosition(UINT(editor.caret), FALSE, &x1, &y1, &hit);
        layout->HitTestTextPosition(UINT(editor.caret + editor.composition.size()), FALSE, &x2, &y2, &hit);
        line(originX + x1, originY + metrics.height, originX + x2, originY + metrics.height, fg(), .8f, 1);
    }
    if (caretVisible && !editor.selected())
        line(originX + cx, originY + 2, originX + cx, originY + metrics.height - 2, fg(), 1, 1);
    dc->PopAxisAlignedClip();
    if (editing == Rename) {
        // The title glass itself is the field: no second capsule, only a quiet accent line.
        line(originX, originY + metrics.height + 3, originX + std::max(12.f, metrics.widthIncludingTrailingWhitespace),
             originY + metrics.height + 3, editor.error ? 0xd75151 : 0x0A84FF,
             editor.error ? .9f : .60f, 1.5f);
    } else {
        outline(R(r.left + .5f, r.top + .5f, width(r) - 1, height(r) - 1),
                editor.error ? 0xd75151 : 0x0A84FF, editor.error ? .8f : .45f, 1, 9);
    }
    if (!headless && editing == Rename) {
        HIMC context = ImmGetContext(hwnd);
        if (context) {
            POINT point = {LONG((originX + cx) * dpi / 96), LONG((originY + metrics.height + 3) * dpi / 96)};
            COMPOSITIONFORM comp = {};
            comp.dwStyle = CFS_POINT;
            comp.ptCurrentPos = point;
            ImmSetCompositionWindow(context, &comp);
            CANDIDATEFORM candidate = {};
            candidate.dwStyle = CFS_CANDIDATEPOS;
            candidate.ptCurrentPos = point;
            ImmSetCandidateWindow(context, &candidate);
            ImmReleaseContext(hwnd, context);
        }
    }
}

void App::editPointer(float x, float y, bool extend) {
    if (!editing || !editLayout)
        return;
    BOOL trailing = FALSE, inside = FALSE;
    DWRITE_HIT_TEST_METRICS hit = {};
    editLayout->HitTestPoint(x - editOrigin.x, y - editOrigin.y, &trailing, &inside, &hit);
    editor.move(hit.textPosition + (trailing ? hit.length : 0), extend);
    caretEpoch = now();
    caretVisible = true;
    InvalidateRect(hwnd, nullptr, FALSE);
}
