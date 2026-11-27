#include "App.h"
static App *app = nullptr;
static LRESULT CALLBACK MainProc(HWND hwnd, UINT m, WPARAM w, LPARAM l);
float App::hoverAmount(int id) const {
    auto it = hoverAlpha.find(id);
    if (it != hoverAlpha.end())
        return it->second;
    return hover == id ? 1.f : 0.f;
}
float App::pressAmount(int id) const {
    auto it = pressAlpha.find(id);
    if (it != pressAlpha.end())
        return it->second;
    return pressed == id ? 1.f : 0.f;
}
float App::brushDiameterPx() const {
    if (!doc() || doc()->pixelW <= 0 || doc()->pixelH <= 0)
        return brushSize;
    int maxDim = std::max(doc()->pixelW, doc()->pixelH);
    return std::max(4.f, brushSize * float(maxDim) / 1000.f);
}
bool App::isDockHitId(int id) const {
    return id == Prev || id == Next || id == CapsuleExpand || id == PillCollapse || id >= ThumbBase;
}
void App::changed(State s) {
    if (!doc())
        return;
    doc()->commit(std::move(s));
    refresh();
}
void App::setEffect(Effect e) {
    if (!doc())
        return;
    doc()->state.effect = e;
    InvalidateRect(hwnd, nullptr, FALSE);
}
void App::setStrength(int value) {
    if (!doc())
        return;
    doc()->state.strength = std::clamp(value, 0, 2);
    InvalidateRect(hwnd, nullptr, FALSE);
}
int App::dirtyCount() {
    int n = 0;
    for (auto &d : docs)
        if (d.dirty())
            n++;
    return n;
}
void App::requestClose() {
    if (busy) {
        notice(L"正在处理图片，请稍后再关闭");
        return;
    }
    int n = dirtyCount();
    if (!n) {
        savePrefs();
        DestroyWindow(hwnd);
        return;
    }
    dialog = 2;
    dialogNext = 4;
    dialogPrimary = L"退出";
    dialogTitle = L"保留你的编辑";
    dialogText = L"还有 " + std::to_wstring(n) +
                 L" 张图片的修改尚未导出。\n放弃这些修改并退出？";
    InvalidateRect(hwnd, nullptr, FALSE);
}
void App::goHome() {
    cancelGesture();
    clearQueue();
    cropping = false;
    comparing = false;
    fit();
    refresh(true);
}
void App::requestHome() {
    int n = dirtyCount();
    if (!n) {
        goHome();
        return;
    }
    dialog = 2;
    dialogNext = 5;
    dialogPrimary = L"返回首页";
    dialogTitle = L"保留你的编辑";
    dialogText = L"还有 " + std::to_wstring(n) +
                 L" 张图片的修改尚未导出。\n放弃这些修改并返回首页？";
    InvalidateRect(hwnd, nullptr, FALSE);
}
void App::showHelp() {
    dialog = 3;
    dialogNext = 0;
    dialogPrimary = L"确定";
    dialogTitle = L"使用指南";
    dialogText =
        L"打开或拖入图片、文件夹，也可 Ctrl+V 粘贴。\n"
        L"B 涂抹 · R 框选 · E 橡皮 · [ / ] 调笔刷。\n"
        L"滚轮平滑缩放 · 空格 / 右键拖动平移 · 方向键微调。\n"
        L"按住 \\ 或眼睛按钮查看原图。\n"
        L"C 裁剪 / 旋转 · Enter 确认 · Esc 取消。\n"
        L"裁剪时拖动四条边或四角，从原图边缘拉大缩小。\n"
        L"Ctrl+Z 撤销 · Ctrl+Shift+Z 重做 · Ctrl+Shift+K 清空打码。\n"
        L"Ctrl+S 导出 · Ctrl+Shift+S 批量导出 · Ctrl+C 复制结果。\n"
        L"Ctrl+← / → 切换图片；右键缩略图可导出或移除。\n"
        L"点击图片标题重命名；Ctrl+, 打开设置与快捷键。\n"
        L"图片只在本机处理。PNG 保留透明通道；\n"
        L"JPEG 以白色合成透明区域；导出会清除原图元数据。\n"
        L"CatHide Windows · C++ / Direct2D / Direct3D 11\n"
        L"根据 uncat2310 的 CatHide Mac 版构建。";
    InvalidateRect(hwnd, nullptr, FALSE);
}
void App::open(bool folder) {
    if (busy)
        return;
    ComPtr<IFileOpenDialog> d;
    check(CoCreateInstance(CLSID_FileOpenDialog, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&d)),
          "Open file dialog");
    DWORD flags;
    d->GetOptions(&flags);
    d->SetOptions(flags | FOS_FORCEFILESYSTEM | (folder ? FOS_PICKFOLDERS : FOS_ALLOWMULTISELECT));
    d->SetTitle(folder ? L"打开图片文件夹" : L"打开一张或多张图片");
    if (!folder) {
        COMDLG_FILTERSPEC types[] = {
            {L"图片", L"*.png;*.jpg;*.jpeg;*.bmp;*.tif;*.tiff;*.gif;*.webp;*.heic;*.heif;*.jxr"},
            {L"所有文件", L"*.*"}};
        d->SetFileTypes(2, types);
    }
    if (d->Show(hwnd) != S_OK)
        return;
    ComPtr<IShellItemArray> a;
    d->GetResults(&a);
    DWORD count = 0;
    a->GetCount(&count);
    std::vector<std::wstring> paths;
    for (DWORD i = 0; i < count; i++) {
        ComPtr<IShellItem> item;
        a->GetItemAt(i, &item);
        PWSTR p = nullptr;
        if (SUCCEEDED(item->GetDisplayName(SIGDN_FILESYSPATH, &p))) {
            paths.push_back(p);
            CoTaskMemFree(p);
        }
    }
    import(std::move(paths));
}
void App::import(std::vector<std::wstring> paths) {
    if (busy)
        return;
    paths = expandPaths(paths);
    if (paths.empty()) {
        notice(L"没有找到支持的图片（文件夹只读取当前层）");
        return;
    }
    if (!docs.empty()) {
        pendingPaths = std::move(paths);
        dialogNext = 0;
        dialog = 1;
        dialogTitle = L"打开更多图片";
        dialogText = L"队列中已有 " + std::to_wstring(docs.size()) +
                     L" 张图片。\n选择“追加”保留当前队列，或“替换”清空当前队列后打开。";
        InvalidateRect(hwnd, nullptr, FALSE);
        return;
    }
    startImport(std::move(paths));
}
void App::clearQueue() {
    cancelGesture();
    docs.clear();
    views.clear();
    tiles.clear();
    index = -1;
    source.reset();
    preview.reset();
    renderer->reset();
    sceneDirty = true;
}
void App::startImport(std::vector<std::wstring> paths) {
    std::vector<std::wstring> fresh;
    for (auto &p : paths) {
        bool duplicate = false;
        for (auto &d : docs)
            if (!d.path.empty() && _wcsicmp(d.path.c_str(), p.c_str()) == 0)
                duplicate = true;
        if (!duplicate)
            fresh.push_back(p);
    }
    if (fresh.empty()) {
        notice(L"这些图片已在列表中");
        return;
    }
    if (worker.joinable())
        worker.join();
    busy = true;
    jobKind = 1;
    progress = 0;
    total = int(fresh.size());
    imported.clear();
    importErrors.clear();
    jobError.clear();

    InvalidateRect(hwnd, nullptr, FALSE);
    worker = std::thread([this, paths = std::move(fresh)] {
        CoInitializeEx(nullptr, COINIT_MULTITHREADED);
        std::vector<Document> loaded;
        std::vector<std::wstring> errors;

        for (size_t i = 0; i < paths.size(); i++) {
            try {
                Document d;
                d.path = paths[i];
                d.name = fs::path(paths[i]).filename().wstring();
                d.quickPreview = std::make_shared<Image>(loadImage(paths[i], 1600, &d.pixelW, &d.pixelH));
                d.displayPreview = d.quickPreview;
                if (d.pixelW == d.quickPreview->w && d.pixelH == d.quickPreview->h)
                    d.memory = d.quickPreview;
                d.alpha = std::any_of(d.quickPreview->pixels.begin(), d.quickPreview->pixels.end(),
                                      [](uint32_t p) { return (p >> 24) != 255; });
                d.renderCache = std::make_shared<Renderer>();
                d.thumbnail = resize(*d.quickPreview, 192);

                loaded.push_back(std::move(d));
            } catch (const std::exception &e) {
                errors.push_back(fs::path(paths[i]).filename().wstring() + L"：" + wide(e.what()));
            }
            PostMessageW(hwnd, Progress, i + 1, paths.size());
        }
        {
            std::lock_guard<std::mutex> lock(jobMutex);
            imported = std::move(loaded);
            importErrors = std::move(errors);
        }
        CoUninitialize();
        PostMessageW(hwnd, JobDone, 0, 0);
    });
}
void App::dialogChoice(int choice) {
    if (!dialog)
        return;
    if (dialog == 3) {
        dialog = 0;
        dialogTitle.clear();
        dialogText.clear();
        dialogError.clear();
        InvalidateRect(hwnd, nullptr, FALSE);
        return;
    }
    if (choice == 0) {
        dialog = 0;
        dialogNext = 0;
        dialogPrimary = L"继续";
        removeTarget = -1;
        pendingPaths.clear();
        InvalidateRect(hwnd, nullptr, FALSE);
        return;
    }
    if (dialog == 1) {
        if (choice == 1) {
            auto paths = pendingPaths;
            pendingPaths.clear();
            dialog = 0;
            startImport(std::move(paths));
        } else if (choice == 2) {
            bool dirty = std::any_of(docs.begin(), docs.end(),
                                     [](const Document &d) { return d.edited(); });
            if (dirty) {
                dialog = 2;
                dialogNext = 2;
                dialogTitle = L"保留你的编辑";
                dialogPrimary = L"替换队列";
                dialogText = L"当前队列里有还没导出的打码修改。\n替换队列会丢失这些修改，是否继续？";
            } else {
                auto paths = pendingPaths;
                pendingPaths.clear();
                dialog = 0;
                clearQueue();
                startImport(std::move(paths));
            }
        }
        InvalidateRect(hwnd, nullptr, FALSE);
        return;
    }
    if (dialog == 2) {
        if (choice == 1) {
            int next = dialogNext;
            auto paths = pendingPaths;
            pendingPaths.clear();
            dialog = 0;
            dialogNext = 0;
            dialogPrimary = L"继续";
            if (next == 2) {
                clearQueue();
                startImport(std::move(paths));
            } else if (next == 3) {
                int docIndex = removeTarget;
                removeTarget = -1;
                removeNow(docIndex);
            } else if (next == 4) {
                savePrefs();
                DestroyWindow(hwnd);
            } else if (next == 5)
                goHome();
        }
        InvalidateRect(hwnd, nullptr, FALSE);
    }
}
void App::removeNow(int docIndex) {
    if (docIndex < 0)
        docIndex = index;
    if (docIndex < 0 || docIndex >= int(docs.size()))
        return;
    bool wasCurrent = (docIndex == index);
    cancelGesture();
    docs.erase(docs.begin() + docIndex);
    if (docIndex < int(tiles.size()))
        tiles.erase(tiles.begin() + docIndex);
    if (docIndex < int(views.size()))
        views.erase(views.begin() + docIndex);
    if (docIndex < int(waves.size()))
        waves.erase(waves.begin() + docIndex);
    if (docIndex < int(waveVel.size()))
        waveVel.erase(waveVel.begin() + docIndex);
    if (docs.empty()) {
        source = {};
        index = -1;
        refresh(true);
        notice(L"已从列表移除");
        return;
    }
    if (wasCurrent) {
        source = {};
        int next = std::min(docIndex, int(docs.size()) - 1);
        index = -1;
        select(next);
    } else if (docIndex < index) {
        index--;
    }
    sceneDirty = true;
    notice(L"已从列表移除");
    InvalidateRect(hwnd, nullptr, FALSE);
}
void App::activateDocument(int n) {
    if (n < 0 || n >= int(docs.size()))
        return;
    index = n;
    auto &d = docs[n];
    source = d.quickPreview ? d.quickPreview : d.memory;
    preview = d.displayPreview ? d.displayPreview : source;
    if (!d.renderCache)
        d.renderCache = std::make_shared<Renderer>();
    renderer = d.renderCache;
    sourceAlpha = d.alpha;
    if (views.size() != docs.size())
        views.resize(docs.size());
    if (!views[n] && preview)
        views[n] = bitmap(*preview);
    imageBitmap = views[n];
    sceneDirty = true;
    selectionCount++;
    trimDocumentCaches();
    InvalidateRect(hwnd, nullptr, FALSE);
}
// Keeps the working set bounded on very large queues: documents far from the current one
// release their GPU texture and stroke-composition cache, while their CPU preview and
// thumbnail stay so switching back is still instant (texture is re-uploaded once).
void App::trimDocumentCaches() {
    int count = int(docs.size());
    for (int i = 0; i < count; i++) {
        if (i == index || std::abs(i - index) <= cacheWindow)
            continue;
        if (i < int(views.size()))
            views[i].Reset();
        if (docs[i].renderCache)
            docs[i].renderCache->reset();
    }
}
void App::select(int n) {
    if (busy || n < 0 || n >= int(docs.size()) || n == index)
        return;
    if (!stripDrag) {
        cancelGesture();
        stripManualScroll = false;
    }
    if (editing)
        finishEdit(false);
    comparing = false;
    cropping = false;
    quietUntil = now() + 200;
    fit();
    activateDocument(n);
}
std::wstring sanitizeStem(std::wstring name) {
    for (auto &c : name)
        if (c < 32 || wcschr(L"<>:\"/\\|?*", c))
            c = L'_';
    while (!name.empty() && (name.back() == L' ' || name.back() == L'.'))
        name.pop_back();
    if (name.empty())
        name = L"CatHide";
    std::wstring up = name;
    std::transform(up.begin(), up.end(), up.begin(), towupper);
    if (up == L"CON" || up == L"PRN" || up == L"AUX" || up == L"NUL" ||
        (up.size() == 4 && (up.substr(0, 3) == L"COM" || up.substr(0, 3) == L"LPT") && up[3] >= L'0' &&
         up[3] <= L'9'))
        name = L"_" + name;
    return name;
}
std::wstring safeName(std::wstring name) {
    return sanitizeStem(fs::path(name).stem().wstring());
}
std::wstring exportStem(const Document &d) {
    std::wstring stem = safeName(d.name);
    return d.customName ? stem : stem + L"_cathide";
}
void App::exportImages(bool batch) {
    if (!doc() || busy || cropping)
        return;
    std::vector<int> ids;
    if (batch) {
        for (int i = 0; i < int(docs.size()); i++)
            if (docs[i].edited())
                ids.push_back(i);
        if (ids.empty()) {
            notice(L"没有已打码或裁剪的图片");
            return;
        }
    } else
        ids.push_back(index);
    std::vector<std::wstring> destinations;
    if (batch) {
        ComPtr<IFileOpenDialog> d;
        check(CoCreateInstance(CLSID_FileOpenDialog, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&d)),
              "Choose export folder");
        d->SetOptions(FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM);
        d->SetTitle(L"批量导出到文件夹（不覆盖已有文件）");
        if (d->Show(hwnd) != S_OK)
            return;
        ComPtr<IShellItem> item;
        d->GetResult(&item);
        PWSTR path;
        item->GetDisplayName(SIGDN_FILESYSPATH, &path);
        fs::path folder(path);
        CoTaskMemFree(path);
        for (int i : ids) {
            std::wstring stem = exportStem(docs[i]), ext = jpeg ? L".jpg" : L".png";
            fs::path p = folder / (stem + ext);
            int suffix = 2;
            while (fs::exists(p) ||
                   std::find(destinations.begin(), destinations.end(), p.wstring()) != destinations.end())
                p = folder / (stem + L"_" + std::to_wstring(suffix++) + ext);
            destinations.push_back(p.wstring());
        }
    } else {
        ComPtr<IFileSaveDialog> d;
        check(CoCreateInstance(CLSID_FileSaveDialog, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&d)),
              "Save image dialog");
        COMDLG_FILTERSPEC types[] = {{L"PNG · 无损透明", L"*.png"}, {L"JPEG · 95% 质量", L"*.jpg;*.jpeg"}};
        d->SetFileTypes(2, types);
        d->SetFileTypeIndex(jpeg ? 2 : 1);
        d->SetDefaultExtension(jpeg ? L"jpg" : L"png");
        d->SetFileName(exportStem(*doc()).c_str());
        wchar_t last[MAX_PATH];
        GetPrivateProfileStringW(L"export", L"folder", L"", last, MAX_PATH, config.c_str());
        if (*last) {
            ComPtr<IShellItem> folder;
            if (SUCCEEDED(SHCreateItemFromParsingName(last, nullptr, IID_PPV_ARGS(&folder))))
                d->SetFolder(folder.Get());
        }
        d->SetTitle(L"导出处理后的图片");
        if (d->Show(hwnd) != S_OK)
            return;
        UINT type;
        d->GetFileTypeIndex(&type);
        jpeg = type == 2;
        ComPtr<IShellItem> item;
        d->GetResult(&item);
        PWSTR p;
        item->GetDisplayName(SIGDN_FILESYSPATH, &p);
        fs::path dest(p);
        CoTaskMemFree(p);
        std::wstring ext = dest.extension().wstring();
        std::transform(ext.begin(), ext.end(), ext.begin(), towlower);
        if ((jpeg && ext != L".jpg" && ext != L".jpeg") || (!jpeg && ext != L".png")) {
            error(L"请使用与所选格式一致的扩展名（PNG 或 JPEG）。");
            return;
        }
        for (auto &img : docs)
            if (!img.path.empty() &&
                _wcsicmp(fs::absolute(dest).c_str(), fs::absolute(img.path).c_str()) == 0) {
                error(L"为保护原图，请将导出图片保存为另一个文件名。");
                return;
            }
        destinations.push_back(dest.wstring());
    }
    WritePrivateProfileStringW(L"export", L"folder", fs::path(destinations[0]).parent_path().c_str(),
                               config.c_str());
    savePrefs();
    if (worker.joinable())
        worker.join();
    std::vector<Document> jobs;
    for (int i : ids)
        jobs.push_back(docs[i]);
    busy = true;
    jobKind = 2;
    progress = 0;
    total = int(ids.size());
    jobError.clear();
    exported.clear();
    bool jpg = jpeg;
    InvalidateRect(hwnd, nullptr, FALSE);
    worker = std::thread(
        [this, ids = std::move(ids), jobs = std::move(jobs), dest = std::move(destinations), jpg] {
            CoInitializeEx(nullptr, COINIT_MULTITHREADED);
            std::wstring errors;
            std::vector<int> success;
            for (size_t i = 0; i < jobs.size(); i++) {
                try {
                    auto &d = jobs[i];
                    Image original = d.memory ? *d.memory : loadImage(d.path);
                    Renderer full;
                    Image out = full.render(original, d.state, 0);
                    saveImage(out, dest[i], jpg);
                    success.push_back(ids[i]);
                } catch (const std::exception &e) {
                    errors += jobs[i].name + L"：" + wide(e.what()) + L"\n";
                }
                PostMessageW(hwnd, Progress, i + 1, jobs.size());
            }
            {
                std::lock_guard<std::mutex> lock(jobMutex);
                exported = std::move(success);
                jobError = errors;
            }
            CoUninitialize();
            PostMessageW(hwnd, JobDone, 0, 0);
        });
}
void App::completed() {
    if (worker.joinable())
        worker.join();
    busy = false;
    std::lock_guard<std::mutex> lock(jobMutex);
    if (jobKind == 1) {
        for (auto &d : imported)
            docs.push_back(std::move(d));
        imported.clear();
        views.resize(docs.size());
        for (int i = 0; i < int(docs.size()); i++)
            if (!views[i] && docs[i].displayPreview)
                views[i] = bitmap(*docs[i].displayPreview);
        buildTiles();
        trimDocumentCaches();
        if (index < 0 && !docs.empty()) {
            fit();
            activateDocument(0);
        }
        if (!importErrors.empty()) {
            std::wstring msg = L"部分图片无法读取：\n";
            for (size_t i = 0; i < std::min(size_t(5), importErrors.size()); i++)
                msg += L"\n" + importErrors[i];
            error(msg);
        }

    } else if (jobKind == 2) {
        for (int i : exported) {
            docs[i].saved = docs[i].state.revision;
            docs[i].hasExport = true;
        }
        notice(L"已导出 " + std::to_wstring(exported.size()) + L" 张图片 · 已清理隐私元数据");
        if (!jobError.empty())
            error(L"部分导出失败；已成功的图片仍然保留。\n\n" + jobError);
        if (exported.size() == 1 && jobError.empty() && docs.size() > 1) {
            int n = int(docs.size());
            for (int step = 1; step < n; step++) {
                int j = (index + step) % n;
                if (!docs[j].hasExport || docs[j].dirty()) {
                    PostMessageW(hwnd, WM_APP + 3, j, 0);
                    break;
                }
            }
        }
    }
    jobKind = 0;
    InvalidateRect(hwnd, nullptr, FALSE);
}
void App::paste() {
    if (busy)
        return;
    if (IsClipboardFormatAvailable(CF_HDROP)) {
        std::vector<std::wstring> paths;
        if (OpenClipboard(hwnd)) {
            auto h = static_cast<HDROP>(GetClipboardData(CF_HDROP));
            UINT n = DragQueryFileW(h, 0xffffffff, nullptr, 0);
            for (UINT i = 0; i < n; i++) {
                UINT len = DragQueryFileW(h, i, nullptr, 0);
                std::wstring p(len + 1, 0);
                DragQueryFileW(h, i, p.data(), len + 1);
                p.resize(len);
                paths.push_back(p);
            }
            CloseClipboard();
        }
        if (!paths.empty()) {
            import(std::move(paths));
            return;
        }
    }
    Image a = pasteImage(hwnd);
    Document d;
    d.name = L"剪贴板_" + std::to_wstring(now()) + L".png";
    d.thumbnail = resize(a, 192);
    d.pixelW = a.w;
    d.pixelH = a.h;
    d.quickPreview = std::make_shared<Image>(resize(a, 1600));
    d.displayPreview = d.quickPreview;
    d.alpha = std::any_of(a.pixels.begin(), a.pixels.end(), [](uint32_t p) { return (p >> 24) != 255; });
    d.renderCache = std::make_shared<Renderer>();
    d.memory = std::make_shared<Image>(std::move(a));
    docs.push_back(std::move(d));
    tiles.push_back(tileTexture(docs.back().thumbnail));
    index = int(docs.size()) - 1;
    source = docs.back().quickPreview;
    cancelGesture();
    cropping = false;
    comparing = false;
    fit();
    views.resize(docs.size());
    activateDocument(index);
    notice(L"已从剪贴板添加图片");
}
void App::beginCrop() {
    if (!doc())
        return;
    if (cropping) {
        command(CropCancel);
        return;
    }
    cancelGesture();
    comparing = false;
    cropBefore = doc()->state;
    cropping = true;
    selection = {0, 0, 1, 1};
    cropSelStart = selection;
    cropHandle = 0;
    cropMoving = false;
    aspect = 0;
    fastScene = false;
    fit();
    refresh();
}
float App::cropTargetRatio() const {
    if (!doc())
        return 1.f;
    if (aspect == 1) {
        float w = float(doc()->pixelW), h = float(doc()->pixelH);
        if (doc()->state.turns % 2)
            std::swap(w, h);
        return h > 0 ? w / h : 1.f;
    }
    if (aspect == 2)
        return 1.f;
    if (aspect == 3)
        return 4.f / 3.f;
    if (aspect == 4)
        return 16.f / 9.f;
    return 0.f;
}
void App::cropRatio(bool resetFirst) {
    if (resetFirst)
        selection = {};
    if (aspect == 0 || !doc() || !preview || preview->empty())
        return;
    float norm = cropTargetRatio() / (float(preview->w) / float(preview->h));
    float cx = selection.x + selection.w * .5f, cy = selection.y + selection.h * .5f;
    if (selection.w / selection.h > norm)
        selection.w = selection.h * norm;
    else
        selection.h = selection.w / norm;
    selection.x = std::clamp(cx - selection.w * .5f, 0.f, 1.f - selection.w);
    selection.y = std::clamp(cy - selection.h * .5f, 0.f, 1.f - selection.h);
}
int App::cropHitTest(float x, float y) {
    if (!doc() || width(imageRect) < 1)
        return 0;
    DRect s = R(imageRect.left + selection.x * width(imageRect),
                imageRect.top + selection.y * height(imageRect), selection.w * width(imageRect),
                selection.h * height(imageRect));
    // Keep the grab band usable on very small images/selections instead of letting all
    // four edges overlap in the middle.
    float t = std::clamp(std::min({18.f, width(s) * .28f, height(s) * .28f}), 3.f, 18.f);
    int h = 0;
    if (std::abs(x - s.left) < t)
        h |= 1;
    if (std::abs(x - s.right) < t)
        h |= 2;
    if (std::abs(y - s.top) < t)
        h |= 4;
    if (std::abs(y - s.bottom) < t)
        h |= 8;
    if (h)
        return h;
    // Outside the selection: drag the nearest edges, so cropping always starts from the
    // full image border instead of requiring a new free-hand rectangle.
    if (x < s.left)
        h |= 1;
    else if (x > s.right)
        h |= 2;
    if (y < s.top)
        h |= 4;
    else if (y > s.bottom)
        h |= 8;
    return h;
}
void App::cropStart(float x, float y) {
    cropSelStart = selection;
    cropHandle = cropHitTest(x, y);
    cropMoving = cropHandle == 0;
}
void App::cropDrag(float x, float y) {
    if (!doc() || width(imageRect) < 1 || height(imageRect) < 1)
        return;
    float px = std::clamp((x - imageRect.left) / width(imageRect), 0.f, 1.f);
    float py = std::clamp((y - imageRect.top) / height(imageRect), 0.f, 1.f);
    if (cropMoving) {
        float dx = (x - downX) / width(imageRect), dy = (y - downY) / height(imageRect);
        selection.x = std::clamp(cropSelStart.x + dx, 0.f, 1.f - cropSelStart.w);
        selection.y = std::clamp(cropSelStart.y + dy, 0.f, 1.f - cropSelStart.h);
        selection.w = cropSelStart.w;
        selection.h = cropSelStart.h;
        sceneDirty = true;
        return;
    }
    Rect start = cropSelStart;
    float left = start.x, top = start.y, right = start.x + start.w, bottom = start.y + start.h;
    if (cropHandle & 1)
        left = std::min(px, right - .03f);
    if (cropHandle & 2)
        right = std::max(px, left + .03f);
    if (cropHandle & 4)
        top = std::min(py, bottom - .03f);
    if (cropHandle & 8)
        bottom = std::max(py, top + .03f);
    if (aspect) {
        float norm = cropTargetRatio() / (float(preview->w) / float(preview->h));
        bool horizontal = (cropHandle & 3) != 0;
        bool vertical = (cropHandle & 12) != 0;
        float minW = norm >= 1.f ? .03f * norm : .03f;
        float minH = norm >= 1.f ? .03f : .03f / norm;
        if (horizontal && !vertical) {
            float anchorX = (cropHandle & 1) ? start.x + start.w : start.x;
            float maxW = std::min((cropHandle & 1) ? anchorX : 1.f - anchorX, norm);
            float rawW = (cropHandle & 1) ? anchorX - px : px - anchorX;
            float w = std::clamp(rawW, std::min(minW, maxW), maxW);
            float h = w / norm;
            left = (cropHandle & 1) ? anchorX - w : anchorX;
            right = left + w;
            top = std::clamp(start.y + start.h * .5f - h * .5f, 0.f, 1.f - h);
            bottom = top + h;
        } else if (vertical && !horizontal) {
            float anchorY = (cropHandle & 4) ? start.y + start.h : start.y;
            float maxH = std::min((cropHandle & 4) ? anchorY : 1.f - anchorY, 1.f / norm);
            float rawH = (cropHandle & 4) ? anchorY - py : py - anchorY;
            float h = std::clamp(rawH, std::min(minH, maxH), maxH);
            float w = h * norm;
            top = (cropHandle & 4) ? anchorY - h : anchorY;
            bottom = top + h;
            left = std::clamp(start.x + start.w * .5f - w * .5f, 0.f, 1.f - w);
            right = left + w;
        } else {
            float anchorX = (cropHandle & 1) ? start.x + start.w : start.x;
            float anchorY = (cropHandle & 4) ? start.y + start.h : start.y;
            float maxW = (cropHandle & 1) ? anchorX : 1.f - anchorX;
            float maxH = (cropHandle & 4) ? anchorY : 1.f - anchorY;
            float limitW = std::min(maxW, maxH * norm);
            float dx = (cropHandle & 1) ? anchorX - px : px - anchorX;
            float dy = (cropHandle & 4) ? anchorY - py : py - anchorY;
            float rawW = std::abs(dx - start.w) >= std::abs(dy - start.h) * norm ? dx : dy * norm;
            float w = std::clamp(rawW, std::min(minW, limitW), limitW);
            float h = w / norm;
            left = (cropHandle & 1) ? anchorX - w : anchorX;
            right = left + w;
            top = (cropHandle & 4) ? anchorY - h : anchorY;
            bottom = top + h;
        }
    }
    selection = {left, top, std::max(.03f, right - left), std::max(.03f, bottom - top)};
    selection.x = std::clamp(selection.x, 0.f, 1.f - selection.w);
    selection.y = std::clamp(selection.y, 0.f, 1.f - selection.h);
    selection.w = std::min(selection.w, 1.f);
    selection.h = std::min(selection.h, 1.f);
    sceneDirty = true;
}
void App::zoomAt(float factor, float x, float y) {
    if (!doc() || cropping || busy)
        return;
    fitAnimating = false;
    imageRect = currentImageRect();
    float fullW = doc()->pixelW * doc()->state.crop.w;
    if (doc()->state.turns % 2)
        fullW = doc()->pixelH * doc()->state.crop.h;
    float old = width(imageRect) / fullW;
    float next = std::clamp(old * factor, .1f, 8.f), ratio = next / old;
    float cx = (imageRect.left + imageRect.right) / 2, cy = (imageRect.top + imageRect.bottom) / 2;
    panX += (cx - x) * (ratio - 1);
    panY += (cy - y) * (ratio - 1);
    zoom = next;
    zoomTarget = 0;
    fastScene = false;
    quietUntil = now() + 160;
    sceneDirty = true;
    InvalidateRect(hwnd, nullptr, FALSE);
}
void App::zoomTo(float scale, float x, float y) {
    if (!doc() || cropping || busy)
        return;
    fitAnimating = false;
    zoomTarget = std::clamp(scale, .1f, 8.f);
    zoomAnchorX = x;
    zoomAnchorY = y;
    fastScene = true;
    interactUntil = now() + 280;
    InvalidateRect(hwnd, nullptr, FALSE);
}
void App::animateFit() {
    if (!doc() || cropping || busy)
        return;
    if (zoom <= 0.f && std::abs(panX) < .5f && std::abs(panY) < .5f) {
        fit();
        InvalidateRect(hwnd, nullptr, FALSE);
        return;
    }
    computeLayout();
    float fw = doc()->pixelW > 0 ? float(doc()->pixelW) : (preview ? float(preview->w) : 1.f);
    float fh = doc()->pixelH > 0 ? float(doc()->pixelH) : (preview ? float(preview->h) : 1.f);
    fw *= doc()->state.crop.w;
    fh *= doc()->state.crop.h;
    if (doc()->state.turns % 2)
        std::swap(fw, fh);
    DRect v = dock.viewport;
    if (width(v) < 8 || height(v) < 8)
        v = R(44, 74, std::max(160.f, W - 88), std::max(120.f, H - 74 - 182));
    float fitScale = std::min(width(v) / std::max(1.f, fw), height(v) / std::max(1.f, fh));
    float fitTarget = std::min(1.f, fitScale);
    if (zoom <= 0.f)
        zoom = fitTarget;
    zoomTarget = fitTarget;
    fitAnimating = true;
    dockMode = DockMode::Auto;
    fastScene = true;
    interactUntil = now() + 450;
    InvalidateRect(hwnd, nullptr, FALSE);
}
void App::command(int id) {
    if (id >= 600 && id <= 602) {
        setEffect(Effect(id - 600));
        effectPicker = false;
        return;
    }
    if (editing && id != Rename && id != Size && !finishEdit(false))
        return;
    if (busy && id != Minimize && id != Maximize && id != Close &&
        !(jobKind == 3 && (id == Prev || id == Next)))
        return;
    if (id >= KeyBase && id < KeyBase + int(keys.size())) {
        captureKey = id - KeyBase;
        InvalidateRect(hwnd, nullptr, FALSE);
        return;
    }
    if (id >= ThumbBase && id < ThumbBase + int(docs.size())) {
        select(id - ThumbBase);
        return;
    }
    switch (id) {
    case Open:
        open();
        break;
    case Folder:
        open(true);
        break;
    case Paste:
        paste();
        break;
    case Home:
        requestHome();
        break;
    case Export:
        exportImages(false);
        break;
    case ExportCurrent:
        exportImages(false);
        break;
    case ExportBatch:
        exportImages(true);
        break;
    case Batch:
        exportImages(true);
        break;
    case Undo:
        if (doc() && !cropping) {
            doc()->back();
            refresh();
        }
        break;
    case Redo:
        if (doc() && !cropping) {
            doc()->forward();
            refresh();
        }
        break;
    case Clear:
        if (doc() && !cropping && !doc()->state.strokes.empty()) {
            State s = doc()->state;
            s.strokes.clear();
            changed(std::move(s));
        }
        break;
    case Brush:
        tool = Tool::Brush;
        break;
    case RectTool:
        tool = Tool::Rectangle;
        break;
    case Eraser:
        tool = Tool::Eraser;
        break;
    case Smaller:
        if (tool != Tool::Rectangle)
            brushSize = std::max(MinBrush, brushSize - 4.f);
        break;
    case Larger:
        if (tool != Tool::Rectangle)
            brushSize = std::min(MaxBrush, brushSize + 4.f);
        break;
    case Size:
        if (tool != Tool::Rectangle)
            beginEdit(Size);
        break;
    case Strength0:
    case Strength1:
    case Strength2:
        setStrength(id - Strength0);
        break;
    case EffectMenu:
        effectPicker = !effectPicker;
        exportMenu = false;
        break;
    case Theme:
        sceneDirty = true;
        theme = (theme + 1) % 3;
        glassTheme = -1;
        pointerStops.Reset();
        pointerBrush.Reset();
        edgeStops.Reset();
        edgeBrush.Reset();
        dockBufferKey = 0;
        savePrefs();
        loadPrefs();
        {
            BOOL b = dark;
            DwmSetWindowAttribute(hwnd, 20, &b, sizeof(b));
        }
        notice(theme == 0 ? L"外观：跟随系统" : theme == 1 ? L"外观：浅色模式" : L"外观：深色模式");
        break;
    case Settings:
        settings = true;
        captureKey = -1;
        effectPicker = false;
        exportMenu = false;
        if (cancelGesture())
            refresh();
        break;
    case SettingsClose:
        settings = false;
        captureKey = -1;
        savePrefs();
        break;
    case Format:
        jpeg = !jpeg;
        savePrefs();
        break;
    case ResetKeys:
        keys.assign(std::begin(defaults), std::end(defaults));
        captureKey = -1;
        savePrefs();
        break;
    case Help:
        showHelp();
        break;
    case Rename:
        beginEdit(Rename);
        break;
    case Copy:
        if (doc() && !cropping) {
            Renderer full;
            Image original = doc()->memory ? *doc()->memory : loadImage(doc()->path);
            copyImage(hwnd, full.render(original, doc()->state, 0));
            notice(L"已复制原分辨率图片");
        }
        break;
    case Remove: {
        int docIndex = (removeTarget >= 0 && removeTarget < int(docs.size())) ? removeTarget : index;
        if (docIndex >= 0 && docIndex < int(docs.size())) {
            if (docs[docIndex].dirty()) {
                removeTarget = docIndex;
                dialog = 2;
                dialogNext = 3;
                dialogPrimary = L"移除";
                dialogTitle = L"保留你的编辑";
                dialogText = L"这张图片的修改尚未导出。\n继续会移除它并丢失修改。";
                InvalidateRect(hwnd, nullptr, FALSE);
            } else {
                removeTarget = -1;
                removeNow(docIndex);
            }
        }
        break;
    }
    case Prev:
        stripManualScroll = false;
        select(index - 1);
        break;
    case Next:
        stripManualScroll = false;
        select(index + 1);
        break;
    case ZoomIn:
        zoomAt(1.25f, W / 2, H / 2);
        break;
    case ZoomOut:
        zoomAt(.8f, W / 2, H / 2);
        break;
    case Fit:
        animateFit();
        break;
    case Actual:
        if (doc()) {
            fitAnimating = false;
            zoom = 1;
            zoomTarget = 0;
            fastScene = false;
            quietUntil = now() + 200;
            panX = panY = 0;
            sceneDirty = true;
        }
        break;
    case Expand:
    case CapsuleExpand:
        dockMode = DockMode::Expanded;
        break;
    case Collapse:
    case PillCollapse:
        dockMode = DockMode::Collapsed;
        break;
    case Crop:
        if (doc())
            beginCrop();
        break;
    case CropCancel:
        if (cropping) {
            doc()->state = cropBefore;
            cropping = false;
            fit();
            refresh();
        }
        break;
    case CropApply:
        if (cropping && selection.w * preview->w >= 1 && selection.h * preview->h >= 1) {
            State s = doc()->state;
            s.crop = cropFromView(selection, s);
            doc()->state = cropBefore;
            cropping = false;
            changed(std::move(s));
            fit();
        }
        break;
    case Rotate:
        if (cropping) {
            doc()->state.turns = (doc()->state.turns + 1) % 4;
            refresh();
            cropRatio(true);
        }
        break;
    case CropReset:
        if (cropping) {
            doc()->state.crop = {};
            doc()->state.turns = 0;
            aspect = 0;
            refresh();
            cropRatio(true);
        }
        break;
    case Aspect0:
    case Aspect1:
    case Aspect2:
    case Aspect3:
    case Aspect4:
        aspect = id - Aspect0;
        cropRatio(aspect != 0);
        break;
    case Close:
        SendMessageW(hwnd, WM_CLOSE, 0, 0);
        break;
    case Minimize:
        ShowWindow(hwnd, SW_MINIMIZE);
        break;
    case Maximize:
        ShowWindow(hwnd, IsZoomed(hwnd) ? SW_RESTORE : SW_MAXIMIZE);
        break;
    }
    InvalidateRect(hwnd, nullptr, FALSE);
}
bool App::cancelGesture() {
    bool dirty = drawing;
    drawing = false;
    selecting = false;
    panning = false;
    stripDrag = false;
    pressed = 0;
    live = {};
    if (GetCapture() == hwnd)
        ReleaseCapture();
    return dirty;
}
int App::resolveSegment(int base, int count, float x, float &pos, float &vel) {
    bool dragged = std::abs(x - downX) >= 3.f;
    int best = base;
    float bestDistance = 1e9f;
    DRect track = {};
    for (auto &h : hits)
        if (h.id >= base && h.id < base + count) {
            if (track.right <= track.left)
                track = h.r;
            else {
                track.left = std::min(track.left, h.r.left);
                track.right = std::max(track.right, h.r.right);
            }
            float d = std::abs(x - (h.r.left + h.r.right) * .5f);
            if (d < bestDistance) {
                bestDistance = d;
                best = h.id;
            }
        }
    if (dragged && track.right > track.left) {
        pos = std::clamp((x - track.left) / (width(track) / float(count)) - .5f, 0.f,
                         float(count - 1));
        vel = 0;
    }
    return best - base;
}
void App::down(float x, float y, bool right) {
    if (busy)
        return;
    if (editing && has(editRect, x, y)) {
        editDragging = true;
        editPointer(x, y, false);
        if (!headless)
            SetCapture(hwnd);
        return;
    }
    if (editing && !finishEdit(false))
        return;
    if (!headless)
        SetFocus(hwnd);
    mouseX = x;
    mouseY = y;
    downX = x;
    downY = y;
    pressed = 0;
    for (auto it = hits.rbegin(); it != hits.rend(); ++it)
        if (it->enabled && has(it->r, x, y)) {
            pressed = it->id;
            break;
        }
    // Modal dialog: only its own buttons react.
    if (dialog) {
        if (pressed && !headless)
            SetCapture(hwnd);
        return;
    }
    if (thumbMenu >= 0) {
        if (pressed == 720 || pressed == 721) {
            if (!headless)
                SetCapture(hwnd);
            return;
        }
        if (right && pressed >= ThumbBase && pressed < ThumbBase + int(docs.size())) {
            thumbMenu = pressed - ThumbBase;
            thumbMenuX = x;
            thumbMenuY = y;
            thumbMenuJustOpened = true;
            pressed = 0;
            InvalidateRect(hwnd, nullptr, FALSE);
            return;
        }
        thumbMenu = -1;
        thumbMenuJustOpened = false;
        pressed = 0;
        InvalidateRect(hwnd, nullptr, FALSE);
        return;
    }
    if (effectPicker && !(pressed >= 600 && pressed <= 602) && pressed != EffectMenu) {
        effectPicker = false;
        InvalidateRect(hwnd, nullptr, FALSE);
        return;
    }
    if (exportMenu && pressed != Export && !(pressed >= 710 && pressed <= 711)) {
        exportMenu = false;
        InvalidateRect(hwnd, nullptr, FALSE);
        return;
    }
    // Right click on a thumbnail opens the per-image context menu instead of selecting.
    if (right && pressed >= ThumbBase && pressed < ThumbBase + int(docs.size())) {
        thumbMenu = pressed - ThumbBase;
        thumbMenuX = x;
        thumbMenuY = y;
        thumbMenuJustOpened = true;
        pressed = 0;
        InvalidateRect(hwnd, nullptr, FALSE);
        return;
    }
    if (settings) {
        if (pressed) {
            if (!headless)
                SetCapture(hwnd);
            return;
        }
        return;
    }
    if (pressed) {
        if (!headless)
            SetCapture(hwnd);
        if (pressed == Compare && !cropping) {
            comparing = true;
            refresh();
        } else if (pressed >= ThumbBase && pressed < ThumbBase + int(docs.size())) {
            stripDrag = true;
            stripManualScroll = true;
        } else if (pressed == 500) {
            move(x, y);
        } else if (pressed == ScrubZoom) {
            fitAnimating = false;
            zoomDrag = true;
            float full = doc()->pixelW * doc()->state.crop.w;
            if (doc()->state.turns % 2)
                full = doc()->pixelH * doc()->state.crop.h;
            zoomDragBase = zoom > 0 ? zoom : (full > 0 ? width(imageRect) / full : 1.f);
            return;
        }
        return;
    }
    if (!doc() || !has(imageRect, x, y))
        return;
    if (!headless)
        SetCapture(hwnd);
    if (space || right) {
        fitAnimating = false;
        panning = true;
        oldPanX = panX;
        oldPanY = panY;
        fastScene = true;
        interactUntil = now() + 900;
        if (!headless)
            SetCursor(LoadCursorW(nullptr, IDC_SIZEALL));
        return;
    }
    if (dock.mode == DockLayout::Dock)
        dockMode = DockMode::Auto;
    if (cropping) {
        selecting = true;
        cropStart(x, y);
        return;
    }
    drawing = true;
    live = {};
    live.tool = tool;
    live.diameter = brushDiameterPx();
    live.effect = doc()->state.effect;
    live.strength = doc()->state.strength;
    live.points.push_back(sourcePoint(x, y));
    if (tool != Tool::Rectangle)
        refresh();
}
void App::move(float x, float y) {
    if (editing && editDragging) {
        editPointer(x, y, true);
        return;
    }
    float previousX = mouseX, previousY = mouseY;
    mouseX = x;
    mouseY = y;
    if (!headless && !tracking) {
        TRACKMOUSEEVENT t = {sizeof(t), TME_LEAVE, hwnd, 0};
        TrackMouseEvent(&t);
        tracking = true;
    }
    if (zoomDrag) {
        float full = doc() ? doc()->pixelW * doc()->state.crop.w : 1.f;
        if (doc() && doc()->state.turns % 2)
            full = doc()->pixelH * doc()->state.crop.h;
        float nextZoom = std::clamp(zoomDragBase * std::exp((x - downX) * .014f), .1f, 8.f);
        zoomTo(nextZoom, W * .5f, (dock.viewport.top + dock.viewport.bottom) * .5f);
        InvalidateRect(hwnd, nullptr, FALSE);
        return;
    }
    int old = hover;
    hover = 0;
    std::wstring tip;
    for (auto it = hits.rbegin(); it != hits.rend(); ++it)
        if (has(it->r, x, y)) {
            if (it->enabled) {
                hover = it->id;
                tip = it->tip;
            }
            break;
        }
    if (old != hover) {
        hoverAt = now();
        tooltipVisible = false;
        tooltip = tip;
    }
    if (busy || dialog || thumbMenu >= 0) {
        InvalidateRect(hwnd, nullptr, FALSE);
        return;
    }
    if (pressed == 500) {
        float left = 0, span = 1;
        for (auto &h : hits)
            if (h.id == 500) {
                left = h.r.left;
                span = std::max(1.f, h.r.right - h.r.left);
                break;
            }
        brushSize = MinBrush + (MaxBrush - MinBrush) * std::clamp((x - left) / span, 0.f, 1.f);
    } else if (stripDrag && !docs.empty()) {
        int targetIdx = std::clamp(
            int(std::floor((x - dock.stripX + stripScroll + TileGap * .5f) / (Tile + TileGap))), 0,
            int(docs.size()) - 1);
        if (targetIdx != index)
            select(targetIdx);
    } else if (panning) {
        panX = oldPanX + x - downX;
        panY = oldPanY + y - downY;
        fastScene = true;
        interactUntil = now() + 900;
    } else if (selecting)
        cropDrag(x, y);
    else if (drawing) {
        if (tool != Tool::Rectangle) {
            Point p = sourcePoint(x, y), last = live.points.back();
            if (std::hypot(p.x - last.x, p.y - last.y) > .25f) {
                live.points.push_back(p);
                previewDirty = true;
            }
        }
    }
    if (!headless && cropping && !selecting && has(imageRect, x, y)) {
        int h = cropHitTest(x, y);
        LPCWSTR cursor = IDC_CROSS;
        if ((h & 1) && (h & 4))
            cursor = IDC_SIZENWSE;
        else if ((h & 2) && (h & 4))
            cursor = IDC_SIZENESW;
        else if (h & 3)
            cursor = IDC_SIZEWE;
        else if (h & 12)
            cursor = IDC_SIZENS;
        SetCursor(LoadCursorW(nullptr, cursor));
    } else if (!headless && editing && has(editRect, x, y))
        SetCursor(LoadCursorW(nullptr, IDC_IBEAM));
    else if (!headless && doc() && has(imageRect, x, y) && !hover)
        SetCursor(LoadCursorW(nullptr, panning || space ? IDC_SIZEALL : IDC_CROSS));
    else if (!headless)
        SetCursor(LoadCursorW(nullptr, hover ? IDC_HAND : IDC_ARROW));
    if (previousX != x || previousY != y || old != hover)
        InvalidateRect(hwnd, nullptr, FALSE);
}
void App::up(float x, float y, bool right) {
    if (editDragging) {
        editDragging = false;
        if (!headless && GetCapture() == hwnd)
            ReleaseCapture();
        return;
    }
    if (busy) {
        cancelGesture();
        return;
    }
    if (dialog) {
        int id = pressed;
        pressed = 0;
        if (GetCapture() == hwnd)
            ReleaseCapture();
        if (id == 800)
            dialogChoice(1);
        else if (id == 801)
            dialogChoice(2);
        else if (id == 802)
            dialogChoice(0);
        InvalidateRect(hwnd, nullptr, FALSE);
        return;
    }
    if (thumbMenu >= 0) {
        int hitId = 0;
        for (auto it = hits.rbegin(); it != hits.rend(); ++it)
            if ((it->id == 720 || it->id == 721) && it->enabled && has(it->r, x, y)) {
                hitId = it->id;
                break;
            }
        int n = thumbMenu;
        if (right && thumbMenuJustOpened) {
            thumbMenuJustOpened = false;
            pressed = 0;
            if (!headless && GetCapture() == hwnd)
                ReleaseCapture();
            if (hitId == 720) {
                thumbMenu = -1;
                select(n);
                command(Export);
            } else if (hitId == 721) {
                thumbMenu = -1;
                removeTarget = n;
                command(Remove);
            }
            InvalidateRect(hwnd, nullptr, FALSE);
            return;
        }
        int id = pressed;
        pressed = 0;
        if (!headless && GetCapture() == hwnd)
            ReleaseCapture();
        thumbMenu = -1;
        thumbMenuJustOpened = false;
        if (id == hitId && id == 720) {
            select(n);
            command(Export);
        } else if (id == hitId && id == 721) {
            removeTarget = n;
            command(Remove);
        }
        InvalidateRect(hwnd, nullptr, FALSE);
        return;
    }
    if (zoomDrag) {
        bool click = std::abs(x - downX) < 3;
        DRect zr = {};
        for (auto &h : hits)
            if (h.id == ScrubZoom) {
                zr = h.r;
                break;
            }
        if (click && zr.right > zr.left) {
            if (x < zr.left + 33)
                command(ZoomOut);
            else if (x > zr.right - 33)
                command(ZoomIn);
            else
                command(Fit);
        }
        zoomDrag = false;
        fastScene = false;
        sceneDirty = true;
        if (!headless && GetCapture() == hwnd)
            ReleaseCapture();
        InvalidateRect(hwnd, nullptr, FALSE);
        return;
    }
    int id = pressed;
    bool wasDraw = drawing;
    bool wasSelect = selecting;
    bool wasStrip = stripDrag;
    drawing = false;
    panning = false;
    selecting = false;
    stripDrag = false;
    pressed = 0;
    if (GetCapture() == hwnd)
        ReleaseCapture();
    if (fastScene) {
        fastScene = false;
        sceneDirty = true;
    }
    if (comparing) {
        comparing = false;
        refresh();
    }
    if (wasStrip) {
        stripManualScroll = false;
        if (!docs.empty()) {
            int pick = std::clamp(
                int(std::floor((x - dock.stripX + stripScroll + TileGap * .5f) / (Tile + TileGap))), 0,
                int(docs.size()) - 1);
            select(pick);
        }
    } else if (wasSelect && cropping) {
        cropDrag(x, y);
        if (selection.w < .02f || selection.h < .02f)
            selection = {0, 0, 1, 1};
        sceneDirty = true;
    } else if (wasDraw && doc()) {
        if (tool != Tool::Rectangle)
            live.points.push_back(sourcePoint(x, y));
        if (tool == Tool::Rectangle) {
            Point a = sourcePoint(downX, downY), b = sourcePoint(x, y);
            live.rect = {std::min(a.x, b.x), std::min(a.y, b.y), std::abs(a.x - b.x), std::abs(a.y - b.y)};
            if (live.rect.w < .5f || live.rect.h < .5f) {
                refresh();
                return;
            }
            live.points.clear();
        }
        State s = doc()->state;
        s.strokes.push_back(std::make_shared<Stroke>(std::move(live)));
        changed(std::move(s));
    } else if (id >= Brush && id <= Eraser) {
        tool = Tool(resolveSegment(Brush, 3, x, toolPos, toolVel));
    } else if (id >= Strength0 && id <= Strength2) {
        setStrength(resolveSegment(Strength0, 3, x, strengthPos, strengthVel));
    } else if (id >= Aspect0 && id <= Aspect4) {
        aspect = resolveSegment(Aspect0, 5, x, aspectPos, aspectVel);
        cropRatio(aspect != 0);
        sceneDirty = true;
    } else if (id == Export) {
        if (docs.size() > 1)
            exportMenu = !exportMenu;
        else
            command(Export);
    } else if (id == 710 || id == 711) {
        exportMenu = false;
        bool inside = false;
        for (auto &h : hits)
            if (h.id == id && has(h.r, x, y) && h.enabled)
                inside = true;
        if (inside)
            command(id == 710 ? ExportCurrent : ExportBatch);
    } else if (id && id != 500 && id != ScrubZoom && id != Compare && id < ThumbBase) {
        bool inside = false;
        for (auto &h : hits)
            if (h.id == id && has(h.r, x, y) && h.enabled)
                inside = true;
        if (inside)
            command(id);
    } else if (id >= KeyBase) {
        command(id);
    }
    InvalidateRect(hwnd, nullptr, FALSE);
}
void App::wheel(float delta, float x, float y) {
    if (busy || dialog || thumbMenu >= 0)
        return;
    if (settings) {
        settingScroll += delta > 0 ? -2 : 2;
        InvalidateRect(hwnd, nullptr, FALSE);
        return;
    }
    if (!doc())
        return;
    if (dock.shown && !cropping && int(docs.size()) > dock.visible) {
        bool overStrip = (dock.mode == DockLayout::Expanded && has(dock.row, x, y)) ||
                         (dock.mode == DockLayout::Dock && has(dock.panel, x, y));
        if (overStrip) {
            float stripViewW = std::max(Tile, dock.visible * (Tile + TileGap) - TileGap);
            float contentW = std::max(stripViewW, int(docs.size()) * (Tile + TileGap) - TileGap);
            float maxScroll = std::max(0.f, contentW - stripViewW);
            stripScrollTarget = std::clamp(stripScrollTarget - delta * .85f, 0.f, maxScroll);
            stripManualScroll = true;
            InvalidateRect(hwnd, nullptr, FALSE);
            return;
        }
    }
    imageRect = currentImageRect();
    float full = doc()->pixelW * doc()->state.crop.w;
    if (doc()->state.turns % 2)
        full = doc()->pixelH * doc()->state.crop.h;
    float current = zoom > 0 ? zoom : (full > 0 ? width(imageRect) / full : 1.f);
    float base = zoomTarget > 0 ? zoomTarget : current;
    zoomTo(base * std::pow(1.16f, delta / 120.f), x, y);
}
void App::key(UINT key, bool down) {
    if (editing) {
        if (down)
            editKey(key, modifiers());
        return;
    }
    if (dialog) {
        if (!down)
            return;
        if (key == VK_ESCAPE)
            dialogChoice(0);
        else if (key == VK_RETURN)
            dialogChoice(1);
        else if (key == 'Y')
            dialogChoice(1);
        else if (key == 'N' && dialog == 1)
            dialogChoice(2);
        return;
    }
    if (thumbMenu >= 0) {
        if (down) {
            if (key == VK_ESCAPE) {
                thumbMenu = -1;
                thumbMenuJustOpened = false;
            } else if (key == VK_DELETE) {
                int docIndex = thumbMenu;
                thumbMenu = -1;
                thumbMenuJustOpened = false;
                removeTarget = docIndex;
                command(Remove);
            }
            InvalidateRect(hwnd, nullptr, FALSE);
        }
        return;
    }
    if (key == VK_SPACE) {
        space = down;
        return;
    }
    if (key == VK_OEM_5 && !settings && !cropping && doc() && !busy && comparing != down) {
        comparing = down;
        refresh();
        return;
    }
    if (!down)
        return;
    if (key == VK_ESCAPE) {
        if (exportMenu) {
            exportMenu = false;
            InvalidateRect(hwnd, nullptr, FALSE);
            return;
        }
        if (effectPicker) {
            effectPicker = false;
            InvalidateRect(hwnd, nullptr, FALSE);
            return;
        }
        if (captureKey >= 0) {
            captureKey = -1;
            InvalidateRect(hwnd, nullptr, FALSE);
        } else if (settings)
            command(SettingsClose);
        else if (cropping)
            command(CropCancel);
        else if (drawing || panning) {
            cancelGesture();
            refresh();
        }
        return;
    }
    if (settings && captureKey >= 0) {
        if (key == VK_CONTROL || key == VK_SHIFT || key == VK_MENU)
            return;
        UINT mods = modifiers();
        if (key == VK_SPACE || key == VK_OEM_5 || key == VK_RETURN || key == VK_F1 ||
            (key == VK_OEM_COMMA && mods == MOD_CONTROL)) {
            notice(L"这个按键已用于固定交互，请选择其他组合");
            return;
        }
        for (int i = 0; i < int(keys.size()); i++)
            if (i != captureKey && keys[i].key == key && keys[i].mods == mods) {
                notice(L"与“" + std::wstring(keys[i].label) + L"”冲突，请选择其他按键");
                return;
            }
        keys[captureKey].key = key;
        keys[captureKey].mods = mods;
        captureKey = -1;
        savePrefs();
        InvalidateRect(hwnd, nullptr, FALSE);
        return;
    }
    if (key == VK_F1) {
        command(Help);
        return;
    }
    if (key == VK_OEM_COMMA && modifiers() == MOD_CONTROL) {
        command(Settings);
        return;
    }
    if (settings)
        return;
    if (cropping) {
        if (key == VK_RETURN)
            command(CropApply);
        return;
    }
    for (auto &k : keys)
        if (k.key == key && k.mods == modifiers()) {
            command(k.cmd);
            return;
        }
    if (doc() && modifiers() == 0) {
        if (!dock.zoomed && docs.size() > 1) {
            if (key == VK_LEFT) {
                command(Prev);
                return;
            }
            if (key == VK_RIGHT) {
                command(Next);
                return;
            }
        }
        if (key == VK_LEFT)
            panX += 12;
        if (key == VK_RIGHT)
            panX -= 12;
        if (key == VK_UP)
            panY += 12;
        if (key == VK_DOWN)
            panY -= 12;
        sceneDirty = true;
        InvalidateRect(hwnd, nullptr, FALSE);
    }
}
bool App::isAnimated() {
    auto time = std::chrono::steady_clock::now();
    float dt = std::clamp(std::chrono::duration<float>(time - animationClock).count(), .0005f, .05f);
    animationClock = time;
    if (!animationActive)
        dt = 1.f / 120;
    bool animate = false;
    // Semi-implicit spring, sub-stepped so variable frame times stay stable.
    auto spring = [&](float &pos, float &vel, float goal, float response, float damping) {
        if (std::abs(goal - pos) < .0006f && std::abs(vel) < .008f) {
            if (pos != goal) {
                pos = goal;
                animate = true;
            }
            vel = 0;
            return;
        }
        float omega = 6.2831853f / std::max(.05f, response);
        int steps = std::clamp(int(std::ceil(dt * 240.f)), 1, 24);
        float h = dt / steps;
        for (int i = 0; i < steps; i++) {
            float accel = omega * omega * (goal - pos) - 2.f * damping * omega * vel;
            vel += accel * h;
            pos += vel * h;
        }
        animate = true;
    };
    auto easeMap = [&](std::unordered_map<int, float> &map, int activeId, float inRate, float outRate,
                       bool *dockTouched = nullptr) {
        if (activeId && map.find(activeId) == map.end())
            map[activeId] = 0.f;
        float kIn = 1.f - std::exp(-dt * inRate);
        float kOut = 1.f - std::exp(-dt * outRate);
        for (auto it = map.begin(); it != map.end();) {
            float goal = (it->first == activeId) ? 1.f : 0.f;
            float diff = goal - it->second;
            if (std::abs(diff) < .004f) {
                if (it->second != goal) {
                    it->second = goal;
                    animate = true;
                    if (dockTouched && isDockHitId(it->first))
                        *dockTouched = true;
                }
                if (goal == 0.f) {
                    it = map.erase(it);
                    continue;
                }
            } else {
                it->second += diff * (goal > it->second ? kIn : kOut);
                animate = true;
                if (dockTouched && isDockHitId(it->first))
                    *dockTouched = true;
            }
            ++it;
        }
    };
    spring(toolPos, toolVel, float(tool), .18f, .80f);
    if (doc())
        spring(strengthPos, strengthVel, float(doc()->state.strength), .18f, .80f);
    spring(aspectPos, aspectVel, float(aspect), .18f, .80f);
    int activeHover = (!settings && !busy && !dialog)
                          ? (thumbMenu >= 0 ? ((hover == 720 || hover == 721) ? hover : 0) : hover)
                          : 0;
    int activePress = (!settings && !busy && !dialog)
                          ? (thumbMenu >= 0 ? ((pressed == 720 || pressed == 721) ? pressed : 0) : pressed)
                          : 0;
    bool dockButtonAnim = false;
    easeMap(hoverAlpha, activeHover, 22.f, 15.f, &dockButtonAnim);
    easeMap(pressAlpha, activePress, 30.f, 22.f, &dockButtonAnim);
    {
        float goalTitle = (activeHover == Rename) ? 1.f : 0.f;
        float k = 1.f - std::exp(-dt * (goalTitle > titleHover ? 20.f : 14.f));
        if (std::abs(goalTitle - titleHover) < .004f) {
            if (titleHover != goalTitle) {
                titleHover = goalTitle;
                animate = true;
            }
        } else {
            titleHover += (goalTitle - titleHover) * k;
            animate = true;
        }
    }
    if (doc() && !cropping && !zoomDrag && !settings && !busy && !dialog) {
        int zIds[3] = {ZoomOut, Fit, ZoomIn};
        for (int z = 0; z < 3; z++) {
            bool hot = false;
            for (const auto &h : hits)
                if (h.id == zIds[z] && h.enabled && has(h.r, mouseX, mouseY)) {
                    hot = true;
                    break;
                }
            float goal = hot ? 1.f : 0.f;
            float k = 1.f - std::exp(-dt * (hot ? 22.f : 15.f));
            if (std::abs(goal - zoomZoneHover[z]) < .004f) {
                if (zoomZoneHover[z] != goal) {
                    zoomZoneHover[z] = goal;
                    animate = true;
                }
            } else {
                zoomZoneHover[z] += (goal - zoomZoneHover[z]) * k;
                animate = true;
            }
        }
    }
    computeLayout();
    if (fitAnimating && zoomTarget > 0.f) {
        float full = 1.f;
        if (doc()) {
            full = doc()->pixelW * doc()->state.crop.w;
            if (doc()->state.turns % 2)
                full = doc()->pixelH * doc()->state.crop.h;
        }
        imageRect = currentImageRect();
        float current = zoom > 0 ? zoom : (full > 0 ? width(imageRect) / full : 1.f);
        float zoomGoal = zoomTarget;
        if (std::abs(zoomGoal - current) > std::max(.001f, zoomGoal * .002f) ||
            std::abs(panX) > .35f || std::abs(panY) > .35f) {
            float k = 1.f - std::exp(-dt * 18.f);
            zoom = current + (zoomGoal - current) * k;
            panX *= (1.f - k);
            panY *= (1.f - k);
            sceneDirty = true;
            fastScene = true;
            interactUntil = now() + 300;
            animate = true;
        } else {
            zoom = 0.f;
            zoomTarget = 0.f;
            panX = 0.f;
            panY = 0.f;
            fitAnimating = false;
            fastScene = false;
            sceneDirty = true;
            quietUntil = now() + 180;
            animate = true;
        }
        computeLayout();
    } else if (zoomTarget > 0.f) {
        float full = 1.f;
        if (doc()) {
            full = doc()->pixelW * doc()->state.crop.w;
            if (doc()->state.turns % 2)
                full = doc()->pixelH * doc()->state.crop.h;
        }
        imageRect = currentImageRect();
        float current = zoom > 0 ? zoom : (full > 0 ? width(imageRect) / full : 1.f);
        float zoomGoal = zoomTarget;
        if (std::abs(zoomGoal - current) > std::max(.0006f, current * .0008f)) {
            float k = 1.f - std::exp(-dt * 30.f);
            float next = current + (zoomGoal - current) * k;
            float ratio = next / std::max(.0001f, current);
            float cx = (imageRect.left + imageRect.right) * .5f;
            float cy = (imageRect.top + imageRect.bottom) * .5f;
            panX += (cx - zoomAnchorX) * (ratio - 1);
            panY += (cy - zoomAnchorY) * (ratio - 1);
            zoom = next;
            sceneDirty = true;
            fastScene = true;
            interactUntil = now() + 280;
            animate = true;
        } else {
            if (zoom != zoomGoal) {
                zoom = zoomGoal;
                sceneDirty = true;
            }
            zoomTarget = 0;
            fastScene = false;
            sceneDirty = true;
            animate = true;
        }
    }
    float dockGoal = dock.mode == DockLayout::Expanded || dock.mode == DockLayout::Dock ? 1.f : 0.f;
    spring(dockProgress, dockVel, dockGoal, .24f, .84f);
    dockSettled = std::abs(dockGoal - dockProgress) < .0012f && std::abs(dockVel) < .02f;
    if (dockSettled) {
        dockProgress = dockGoal;
        dockVel = 0;
    }
    dockAnimating = !dockSettled;
    bool pillHot =
        dock.mode == DockLayout::Pill && has(dock.pill, mouseX, mouseY) && !settings && !busy;
    spring(pillHover, pillVel, pillHot ? 1.f : 0.f, .13f, .74f);
    dockHoverAnim = dockButtonAnim || pillHot || pillHover > .0015f || std::abs(pillVel) > .01f;
    if (dock.shown && docs.size() > 1) {
        float beforeScroll = stripScroll;
        spring(stripScroll, stripScrollVel, stripScrollTarget, .22f, .86f);
        if (stripScroll != beforeScroll || std::abs(stripScrollVel) > .01f)
            dockHoverAnim = true;
        dock.scroll = stripScroll;
    } else {
        stripScroll = stripScrollTarget = stripScrollVel = 0.f;
        dock.scroll = 0.f;
    }
    if ((dock.mode == DockLayout::Expanded || dock.mode == DockLayout::Dock) && docs.size() > 1) {
        if (waves.size() != docs.size())
            waves.assign(docs.size(), 0);
        if (waveVel.size() != docs.size())
            waveVel.assign(docs.size(), 0);
        float left, right, top, bottom;
        if (dock.mode == DockLayout::Expanded) {
            left = dock.row.left;
            right = dock.row.right;
            top = dock.tilesBottom - Tile - 8;
            bottom = dock.blockBottom;
        } else {
            left = dock.panel.left;
            right = dock.panel.right;
            top = dock.panel.top;
            bottom = dock.panel.bottom;
        }
        bool active = mouseX >= left - 4 && mouseX <= right + 4 && mouseY >= top - 4 &&
                      mouseY <= bottom + 4 && !settings && !busy;
        for (int i = 0; i < int(waves.size()); i++) {
            float goal = 0;
            if (active) {
                float center = dock.stripX + i * (Tile + TileGap) - stripScroll + Tile * .5f;
                float stripRight = dock.stripX + dock.visible * (Tile + TileGap) - TileGap;
                if (center >= dock.stripX - 8.f && center <= stripRight + 8.f) {
                    float d = std::abs(mouseX - center) / 108.f;
                    if (d < 1)
                        goal = .5f * (1.f + std::cos(3.14159265f * d));
                }
            }
            float beforeWave = waves[i];
            spring(waves[i], waveVel[i], goal, .13f, .78f);
            if (waves[i] != beforeWave || std::abs(waveVel[i]) > .008f)
                dockHoverAnim = true;
        }
    }
    if (fastScene && now() > interactUntil) {
        fastScene = false;
        sceneDirty = true;
        animate = true;
    }
    if (!toast.empty() && now() > toastUntil) {
        toast.clear();
        animate = true;
    }
    if (!tooltip.empty() && !tooltipVisible && now() > hoverAt + 650) {
        tooltipVisible = true;
        animate = true;
    }
    if (editing) {
        bool visible = ((now() - caretEpoch) / 500) % 2 == 0;
        if (visible != caretVisible) {
            caretVisible = visible;
            animate = true;
        }
    }
    animationActive = animate;
    return animate;
}
static LRESULT CALLBACK MainProc(HWND hwnd, UINT m, WPARAM w, LPARAM l) {
    try {
        if (m == WM_NCCREATE) {
            app = static_cast<App *>(reinterpret_cast<CREATESTRUCT *>(l)->lpCreateParams);
            return DefWindowProcW(hwnd, m, w, l);
        }
        if (!app)
            return DefWindowProcW(hwnd, m, w, l);
        switch (m) {
        case WM_CREATE:
            app->init(hwnd);
            return 0;
        case WM_NCCALCSIZE:
            if (w)
                return 0;
            break;
        case WM_NCHITTEST: {
            POINT p = {GET_X_LPARAM(l), GET_Y_LPARAM(l)};
            ScreenToClient(hwnd, &p);
            RECT r;
            GetClientRect(hwnd, &r);
            int b = int(7 * app->dpi / 96);
            if (!IsZoomed(hwnd)) {
                bool left = p.x < b, right = p.x >= r.right - b, top = p.y < b, bottom = p.y >= r.bottom - b;
                if (top && left)
                    return HTTOPLEFT;
                if (top && right)
                    return HTTOPRIGHT;
                if (bottom && left)
                    return HTBOTTOMLEFT;
                if (bottom && right)
                    return HTBOTTOMRIGHT;
                if (left)
                    return HTLEFT;
                if (right)
                    return HTRIGHT;
                if (top)
                    return HTTOP;
                if (bottom)
                    return HTBOTTOM;
            }
            float x = p.x * 96 / app->dpi, y = p.y * 96 / app->dpi;
            if (y < 60 && !app->settings && !app->busy) {
                bool hit = false;
                for (auto &h : app->hits)
                    if (has(h.r, x, y))
                        hit = true;
                if (!hit)
                    return HTCAPTION;
            }
            return HTCLIENT;
        }
        case WM_GETMINMAXINFO: {
            auto *info = reinterpret_cast<MINMAXINFO *>(l);
            info->ptMinTrackSize = {LONG(900 * app->dpi / 96), LONG(620 * app->dpi / 96)};
            HMONITOR monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            MONITORINFO mi = {sizeof(mi)};
            if (GetMonitorInfoW(monitor, &mi)) {
                info->ptMaxPosition = {mi.rcWork.left - mi.rcMonitor.left, mi.rcWork.top - mi.rcMonitor.top};
                info->ptMaxSize = {mi.rcWork.right - mi.rcWork.left, mi.rcWork.bottom - mi.rcWork.top};
            }
            return 0;
        }
        case WM_DPICHANGED: {
            app->dpi = HIWORD(w);
            RECT *r = reinterpret_cast<RECT *>(l);
            SetWindowPos(hwnd, nullptr, r->left, r->top, r->right - r->left, r->bottom - r->top,
                         SWP_NOZORDER | SWP_NOACTIVATE);
            app->targets();
            InvalidateRect(hwnd, nullptr, FALSE);
            return 0;
        }
        case WM_MOVE:
            if (app->editing)
                app->positionEditor();
            return 0;
        case WM_SIZE:
            if (app->dc && w != SIZE_MINIMIZED) {
                app->targets();
                InvalidateRect(hwnd, nullptr, FALSE);
            }
            return 0;
        case WM_PAINT: {
            PAINTSTRUCT ps;
            BeginPaint(hwnd, &ps);
            EndPaint(hwnd, &ps);
            app->needsPaint = true;
            return 0;
        }
        case WM_CHAR:
            if (app->editing) {
                if (w >= 32)
                    app->editText(std::wstring(1, wchar_t(w)));
                return 0;
            }
            return 0;
        case WM_IME_STARTCOMPOSITION:
            if (app->editing) {
                app->editor.composition.clear();
                return 0;
            }
            break;
        case WM_IME_COMPOSITION:
            if (app->editing) {
                app->editIme(l);
                return 0;
            }
            break;
        case WM_IME_ENDCOMPOSITION:
            if (app->editing) {
                app->editor.composition.clear();
                InvalidateRect(hwnd, nullptr, FALSE);
                return 0;
            }
            break;
        case WM_IME_CHAR:
            if (app->editing)
                return 0;
            break;
        case WM_ERASEBKGND:
            return 1;
        case WM_TIMER:
            return 0;
        case WM_LBUTTONDOWN:
            app->down(GET_X_LPARAM(l) * 96 / app->dpi, GET_Y_LPARAM(l) * 96 / app->dpi);
            return 0;
        case WM_RBUTTONDOWN:
            app->down(GET_X_LPARAM(l) * 96 / app->dpi, GET_Y_LPARAM(l) * 96 / app->dpi, true);
            return 0;
        case WM_MOUSEMOVE:
            app->move(GET_X_LPARAM(l) * 96 / app->dpi, GET_Y_LPARAM(l) * 96 / app->dpi);
            return 0;
        case WM_LBUTTONUP:
            app->up(GET_X_LPARAM(l) * 96 / app->dpi, GET_Y_LPARAM(l) * 96 / app->dpi, false);
            return 0;
        case WM_RBUTTONUP:
            app->up(GET_X_LPARAM(l) * 96 / app->dpi, GET_Y_LPARAM(l) * 96 / app->dpi, true);
            return 0;
        case WM_MOUSELEAVE:
            app->tracking = false;
            app->mouseX = -1000;
            app->mouseY = -1000;
            app->hover = 0;
            app->tooltip.clear();
            InvalidateRect(hwnd, nullptr, FALSE);
            return 0;
        case WM_MOUSEWHEEL: {
            POINT p = {GET_X_LPARAM(l), GET_Y_LPARAM(l)};
            ScreenToClient(hwnd, &p);
            app->wheel(float(GET_WHEEL_DELTA_WPARAM(w)), p.x * 96 / app->dpi, p.y * 96 / app->dpi);
            return 0;
        }
        case WM_GESTURE: {
            GESTUREINFO g = {sizeof(g)};
            if (GetGestureInfo(reinterpret_cast<HGESTUREINFO>(l), &g)) {
                POINT p = {g.ptsLocation.x, g.ptsLocation.y};
                ScreenToClient(hwnd, &p);
                if (g.dwID == GID_ZOOM) {
                    if (!(g.dwFlags & GF_BEGIN) && app->gestureDistance) {
                        float full = app->doc()->pixelW * app->doc()->state.crop.w;
                        if (app->doc()->state.turns % 2)
                            full = app->doc()->pixelH * app->doc()->state.crop.h;
                        float current = app->zoom > 0
                                            ? app->zoom
                                            : (full > 0 ? width(app->imageRect) / full : 1.f);
                        float base = app->zoomTarget > 0 ? app->zoomTarget : current;
                        app->zoomTo(base * float(g.ullArguments) / app->gestureDistance,
                                    p.x * 96 / app->dpi, p.y * 96 / app->dpi);
                    }
                    app->gestureDistance = g.ullArguments;
                } else if (g.dwID == GID_PAN && app->doc() && !app->busy && !app->cropping) {
                    if (!(g.dwFlags & GF_BEGIN)) {
                        app->panX += (p.x - app->gesturePoint.x) * 96 / app->dpi;
                        app->panY += (p.y - app->gesturePoint.y) * 96 / app->dpi;
                        InvalidateRect(hwnd, nullptr, FALSE);
                    }
                    app->gesturePoint = p;
                }
                CloseGestureInfoHandle(reinterpret_cast<HGESTUREINFO>(l));
                return 0;
            }
            break;
        }
        case WM_MOUSEHWHEEL:
            app->panX -= GET_WHEEL_DELTA_WPARAM(w) * .5f;
            app->sceneDirty = true;
            InvalidateRect(hwnd, nullptr, FALSE);
            return 0;
        case WM_KEYDOWN:
        case WM_SYSKEYDOWN:
            if (w == VK_PROCESSKEY)
                return DefWindowProcW(hwnd, m, w, l);
            app->key(UINT(w), true);
            if (m == WM_SYSKEYDOWN && w == VK_F4)
                return DefWindowProcW(hwnd, m, w, l);
            return 0;
        case WM_KEYUP:
        case WM_SYSKEYUP:
            app->key(UINT(w), false);
            return 0;
        case WM_KILLFOCUS:
            if (app->editing && !app->finishEdit(false))
                app->finishEdit(true);
            app->effectPicker = false;
            app->thumbMenu = -1;
            app->thumbMenuJustOpened = false;
            app->space = false;
            if (app->cancelGesture() || app->comparing) {
                app->comparing = false;
                app->refresh();
            }
            return 0;
        case WM_CANCELMODE:
            app->cancelGesture();
            app->refresh();
            return 0;
        case WM_DROPFILES: {
            auto drop = reinterpret_cast<HDROP>(w);
            UINT n = DragQueryFileW(drop, 0xffffffff, nullptr, 0);
            std::vector<std::wstring> paths;
            for (UINT i = 0; i < n; i++) {
                UINT len = DragQueryFileW(drop, i, nullptr, 0);
                std::wstring p(len + 1, 0);
                DragQueryFileW(drop, i, p.data(), len + 1);
                p.resize(len);
                paths.push_back(p);
            }
            DragFinish(drop);
            app->import(std::move(paths));
            return 0;
        }
        case App::Progress:
            app->progress = int(w);
            app->total = int(l);
            InvalidateRect(hwnd, nullptr, FALSE);
            return 0;
        case App::JobDone:
            app->completed();
            return 0;
        case WM_APP + 3:
            app->select(int(w));
            return 0;
        case WM_SETTINGCHANGE:
            if (app->theme == 0) {
                app->sceneDirty = true;
                app->loadPrefs();
                BOOL dark = app->dark;
                DwmSetWindowAttribute(hwnd, 20, &dark, sizeof(dark));
                InvalidateRect(hwnd, nullptr, FALSE);
            }
            return 0;
        case WM_CLOSE:
            if (app->editing)
                app->finishEdit(true);
            app->requestClose();
            return 0;
        case WM_DESTROY:
            KillTimer(hwnd, 1);
            PostQuitMessage(0);
            return 0;
        }
    } catch (const std::exception &e) {
        if (app && app->headless) {
            app->jobError = wide(e.what());
            app->busy = false;
            return 0;
        }
        MessageBoxW(hwnd, wide(e.what()).c_str(), L"CatHide", MB_OK | MB_ICONERROR);
    }
    return DefWindowProcW(hwnd, m, w, l);
}
#ifdef CATHIDE_BENCHMARK
#include "../tests/HeadlessTests.h"
#endif
int WINAPI wWinMain(HINSTANCE instance, HINSTANCE, LPWSTR, int show) {
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    HRESULT com = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
    int result = 0;
#ifdef CATHIDE_BENCHMARK
    int diagnosticArgc = 0;
    LPWSTR *diagnosticArgv = CommandLineToArgvW(GetCommandLineW(), &diagnosticArgc);
    if (diagnosticArgc >= 4 && wcscmp(diagnosticArgv[1], L"--diagnostics") == 0) {
        int diagnosticResult = runHeadlessDiagnostics(instance, diagnosticArgv[2], diagnosticArgv[3]);
        LocalFree(diagnosticArgv);
        if (SUCCEEDED(com))
            CoUninitialize();
        return diagnosticResult;
    }
    LocalFree(diagnosticArgv);
#endif
    try {
        App state;
        WNDCLASSEXW wc = {sizeof(wc)};
        wc.style = CS_HREDRAW | CS_VREDRAW;
        wc.lpfnWndProc = MainProc;
        wc.hInstance = instance;
        wc.hCursor = LoadCursorW(nullptr, IDC_ARROW);
        wc.hIcon = LoadIconW(instance, MAKEINTRESOURCEW(1));
        wc.hIconSm = wc.hIcon;
        wc.lpszClassName = L"CatHideWindows";
        RegisterClassExW(&wc);
        UINT dpi = GetDpiForSystem();
        RECT work;
        SystemParametersInfoW(SPI_GETWORKAREA, 0, &work, 0);
        int w = int(1060 * dpi / 96), h = int(780 * dpi / 96);
        w = std::min(w, int(work.right - work.left - 40));
        h = std::min(h, int(work.bottom - work.top - 40));
        HWND hwnd =
            CreateWindowExW(WS_EX_APPWINDOW, wc.lpszClassName, L"猫猫藏藏 · CatHide", WS_OVERLAPPEDWINDOW,
                            (work.left + work.right - w) / 2, (work.top + work.bottom - h) / 2, w, h, nullptr,
                            nullptr, instance, &state);
        if (!hwnd)
            throw std::runtime_error("Cannot create application window");
        SetWindowPos(hwnd, nullptr, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED);
        ShowWindow(hwnd, show);
        UpdateWindow(hwnd);
        int argc = 0;
        LPWSTR *argv = CommandLineToArgvW(GetCommandLineW(), &argc);
        bool ranBenchmark = false;
#ifdef CATHIDE_BENCHMARK
#endif
        std::vector<std::wstring> paths;
        for (int i = 1; !ranBenchmark && i < argc; i++)
            paths.push_back(argv[i]);
        LocalFree(argv);
        if (!paths.empty())
            state.import(std::move(paths));
        MSG msg = {};
        bool quit = false;
        while (!quit) {
            for (int batch = 0; batch < 128 && PeekMessageW(&msg, nullptr, 0, 0, PM_REMOVE); batch++) {
                if (msg.message == WM_QUIT) {
                    quit = true;
                    break;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if (quit)
                break;
            if ((state.needsPaint || state.animationActive) && !IsIconic(hwnd)) {
                if (state.frameReady)
                    MsgWaitForMultipleObjectsEx(1, &state.frameReady, 16, QS_ALLINPUT, 0);
                else
                    MsgWaitForMultipleObjectsEx(0, nullptr, 8, QS_ALLINPUT, 0);
                for (int batch = 0; batch < 64 && PeekMessageW(&msg, nullptr, 0, 0, PM_REMOVE); batch++) {
                    if (msg.message == WM_QUIT) {
                        quit = true;
                        break;
                    }
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                if (quit)
                    break;
                state.isAnimated();
                try {
                    state.paint();
                } catch (const std::exception &e) {
                    state.needsPaint = false;
                    MessageBoxW(hwnd, wide(e.what()).c_str(), L"CatHide", MB_OK | MB_ICONERROR);
                    quit = true;
                    continue;
                }
                state.needsPaint = false;
            } else if (state.isAnimated() && !IsIconic(hwnd)) {
                try {
                    state.paint();
                } catch (const std::exception &e) {
                    state.needsPaint = false;
                    MessageBoxW(hwnd, wide(e.what()).c_str(), L"CatHide", MB_OK | MB_ICONERROR);
                    quit = true;
                    continue;
                }
            } else {
                if (IsIconic(hwnd))
                    state.needsPaint = false;
                MsgWaitForMultipleObjectsEx(0, nullptr, 100, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            }
        }
        result = int(msg.wParam);
    } catch (const std::exception &e) {
        MessageBoxW(nullptr, wide(e.what()).c_str(), L"CatHide · 启动失败", MB_OK | MB_ICONERROR);
        result = 1;
    }
    if (SUCCEEDED(com))
        CoUninitialize();
    return result;
}
