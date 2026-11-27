#include "ImageIO.h"
#include <shlwapi.h>
#include <shellapi.h>
#include <filesystem>
#include <stdexcept>
#include <limits>
#include <atomic>
namespace cat {
static std::atomic<uint64_t> decodeCount{0};
uint64_t imageDecodeCount() {
    return decodeCount.load();
}
void check(HRESULT hr, const char *msg) {
    if (FAILED(hr))
        throw std::runtime_error(std::string(msg) + " (HRESULT " + std::to_string(uint32_t(hr)) + ")");
}
ComPtr<IWICImagingFactory> factory() {
    ComPtr<IWICImagingFactory> f;
    check(CoCreateInstance(CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&f)),
          "WIC initialization");
    return f;
}
static Image decode(IWICBitmapDecoder *decoder, int maxSide, int *pixelW = nullptr, int *pixelH = nullptr) {
    auto f = factory();
    ComPtr<IWICBitmapFrameDecode> frame;
    check(decoder->GetFrame(0, &frame), "Read image frame");
    UINT w, h;
    check(frame->GetSize(&w, &h), "Read dimensions");
    if (!w || !h || w > 60000 || h > 60000 || uint64_t(w) * h > 200000000)
        throw std::runtime_error("Image exceeds the 200 megapixel safety limit");
    unsigned orientation = 1;
    ComPtr<IWICMetadataQueryReader> meta;
    if (SUCCEEDED(frame->GetMetadataQueryReader(&meta))) {
        PROPVARIANT v;
        PropVariantInit(&v);
        if (SUCCEEDED(meta->GetMetadataByName(L"/app1/ifd/{ushort=274}", &v)) ||
            SUCCEEDED(meta->GetMetadataByName(L"/ifd/{ushort=274}", &v))) {
            if (v.vt == VT_UI2)
                orientation = v.uiVal;
        }
        PropVariantClear(&v);
    }
    if (pixelW)
        *pixelW = orientation >= 5 && orientation <= 8 ? int(h) : int(w);
    if (pixelH)
        *pixelH = orientation >= 5 && orientation <= 8 ? int(w) : int(h);
    ComPtr<IWICBitmapSource> source;
    frame.As(&source);
    if (maxSide > 0 && std::max(w, h) > UINT(maxSide)) {
        float s = float(maxSide) / std::max(w, h);
        ComPtr<IWICBitmapScaler> scaler;
        check(f->CreateBitmapScaler(&scaler), "Create scaler");
        w = std::max(1u, UINT(w * s + .5f));
        h = std::max(1u, UINT(h * s + .5f));
        check(scaler->Initialize(source.Get(), w, h, WICBitmapInterpolationModeFant), "Scale image");
        scaler.As(&source);
    }
    ComPtr<IWICFormatConverter> converter;
    check(f->CreateFormatConverter(&converter), "Create pixel converter");
    check(converter->Initialize(source.Get(), GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, nullptr,
                                0, WICBitmapPaletteTypeCustom),
          "Convert pixels");
    Image a(w, h);
    check(converter->CopyPixels(nullptr, w * 4, UINT(a.pixels.size() * 4),
                                reinterpret_cast<BYTE *>(a.pixels.data())),
          "Decode pixels");
    if (orientation < 2 || orientation > 8)
        return a;
    bool swap = orientation >= 5;
    Image b(swap ? h : w, swap ? w : h);
    for (UINT y = 0; y < h; y++)
        for (UINT x = 0; x < w; x++) {
            UINT X = x, Y = y;
            switch (orientation) {
            case 2:
                X = w - 1 - x;
                break;
            case 3:
                X = w - 1 - x;
                Y = h - 1 - y;
                break;
            case 4:
                Y = h - 1 - y;
                break;
            case 5:
                X = y;
                Y = x;
                break;
            case 6:
                X = h - 1 - y;
                Y = x;
                break;
            case 7:
                X = h - 1 - y;
                Y = w - 1 - x;
                break;
            case 8:
                X = y;
                Y = w - 1 - x;
                break;
            }
            b.pixels[size_t(Y) * b.w + X] = a.pixels[size_t(y) * w + x];
        }
    return b;
}
Image loadImage(const std::wstring &path, int maxSide, int *pixelW, int *pixelH) {
    decodeCount++;
    auto f = factory();
    ComPtr<IWICBitmapDecoder> d;
    check(
        f->CreateDecoderFromFilename(path.c_str(), nullptr, GENERIC_READ, WICDecodeMetadataCacheOnDemand, &d),
        "Open image");
    return decode(d.Get(), maxSide, pixelW, pixelH);
}
Image decodeStream(IStream *s, int maxSide) {
    auto f = factory();
    ComPtr<IWICBitmapDecoder> d;
    check(f->CreateDecoderFromStream(s, nullptr, WICDecodeMetadataCacheOnLoad, &d), "Open clipboard image");
    return decode(d.Get(), maxSide);
}
void saveImage(const Image &a, const std::wstring &path, bool jpeg) {
    auto f = factory();
    std::wstring temp = path + L".cathide-" + std::to_wstring(GetCurrentProcessId()) + L".tmp";
    try {
        ComPtr<IWICStream> stream;
        check(f->CreateStream(&stream), "Create output stream");
        check(stream->InitializeFromFilename(temp.c_str(), GENERIC_WRITE), "Open output file");
        ComPtr<IWICBitmapEncoder> encoder;
        check(f->CreateEncoder(jpeg ? GUID_ContainerFormatJpeg : GUID_ContainerFormatPng, nullptr, &encoder),
              "Create encoder");
        check(encoder->Initialize(stream.Get(), WICBitmapEncoderNoCache), "Initialize encoder");
        ComPtr<IWICBitmapFrameEncode> frame;
        ComPtr<IPropertyBag2> bag;
        check(encoder->CreateNewFrame(&frame, &bag), "Create output frame");
        if (jpeg) {
            PROPBAG2 p = {};
            p.pstrName = const_cast<wchar_t *>(L"ImageQuality");
            VARIANT v;
            VariantInit(&v);
            v.vt = VT_R4;
            v.fltVal = .95f;
            check(bag->Write(1, &p, &v), "Set JPEG quality");
        }
        check(frame->Initialize(bag.Get()), "Initialize frame");
        check(frame->SetSize(a.w, a.h), "Set output size");
        check(frame->SetResolution(96, 96), "Set resolution");
        WICPixelFormatGUID format = jpeg ? GUID_WICPixelFormat24bppBGR : GUID_WICPixelFormat32bppBGRA;
        check(frame->SetPixelFormat(&format), "Set output format");
        int bytes = jpeg ? 3 : 4;
        std::vector<BYTE> pixels(a.pixels.size() * bytes);
        for (size_t i = 0; i < a.pixels.size(); i++) {
            uint32_t p = a.pixels[i];
            unsigned alpha = p >> 24;
            for (int c = 0; c < 3; c++) {
                unsigned v = (p >> (c * 8)) & 255;
                pixels[i * bytes + c] =
                    BYTE(jpeg ? std::min(255u, v + 255 - alpha)
                              : (alpha ? std::min(255u, (v * 255 + alpha / 2) / alpha) : 0));
            }
            if (!jpeg)
                pixels[i * 4 + 3] = BYTE(alpha);
        }
        check(frame->WritePixels(a.h, a.w * bytes, UINT(pixels.size()), pixels.data()), "Write image");
        check(frame->Commit(), "Commit frame");
        check(encoder->Commit(), "Commit image");
        frame.Reset();
        encoder.Reset();
        stream.Reset();
        check(MoveFileExW(temp.c_str(), path.c_str(), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)
                  ? S_OK
                  : HRESULT_FROM_WIN32(GetLastError()),
              "Finish saving image");
    } catch (...) {
        DeleteFileW(temp.c_str());
        throw;
    }
}
struct ClipGuard {
    HWND hwnd;
    ClipGuard(HWND w) : hwnd(w) {
        if (!OpenClipboard(w))
            throw std::runtime_error("Clipboard is busy; try again");
    }
    ~ClipGuard() {
        CloseClipboard();
    }
};
Image pasteImage(HWND window) {
    ClipGuard lock(window);
    UINT png = RegisterClipboardFormatW(L"PNG");
    if (auto handle = GetClipboardData(png)) {
        SIZE_T size = GlobalSize(handle);
        void *p = GlobalLock(handle);
        if (p) {
            ComPtr<IStream> s;
            s.Attach(SHCreateMemStream(static_cast<BYTE *>(p), UINT(size)));
            GlobalUnlock(handle);
            if (s)
                return decodeStream(s.Get());
        }
    }
    for (UINT format : {UINT(CF_DIBV5), UINT(CF_DIB)})
        if (auto handle = GetClipboardData(format)) {
            SIZE_T size = GlobalSize(handle);
            if (size < sizeof(BITMAPINFOHEADER) || size > 800000000)
                continue;
            const BYTE *data = static_cast<const BYTE *>(GlobalLock(handle));
            if (!data)
                continue;
            BITMAPINFOHEADER header;
            memcpy(&header, data, sizeof(header));
            size_t offset = header.biSize;
            if (header.biSize >= 40 && header.biSize <= size && header.biWidth > 0 && header.biHeight != 0) {
                if (header.biSize == 40 &&
                    (header.biCompression == BI_BITFIELDS || header.biCompression == 6))
                    offset += header.biCompression == 6 ? 16 : 12;
                offset += size_t(header.biClrUsed         ? header.biClrUsed
                                 : header.biBitCount <= 8 ? (1u << header.biBitCount)
                                                          : 0) *
                          4;
                if (offset <= size) {
                    std::vector<BYTE> bmp(sizeof(BITMAPFILEHEADER) + size);
                    BITMAPFILEHEADER file = {};
                    file.bfType = 0x4d42;
                    file.bfSize = DWORD(bmp.size());
                    file.bfOffBits = DWORD(sizeof(file) + offset);
                    memcpy(bmp.data(), &file, sizeof(file));
                    memcpy(bmp.data() + sizeof(file), data, size);
                    GlobalUnlock(handle);
                    ComPtr<IStream> stream;
                    stream.Attach(SHCreateMemStream(bmp.data(), UINT(bmp.size())));
                    if (stream) {
                        try {
                            return decodeStream(stream.Get());
                        } catch (const std::exception &) {
                        }
                    }
                    continue;
                }
            }
            GlobalUnlock(handle);
        }
    if (auto bitmap = static_cast<HBITMAP>(GetClipboardData(CF_BITMAP))) {
        ComPtr<IWICBitmap> b;
        auto f = factory();
        check(f->CreateBitmapFromHBITMAP(bitmap, nullptr, WICBitmapIgnoreAlpha, &b), "Read clipboard bitmap");
        UINT w, h;
        b->GetSize(&w, &h);
        if (uint64_t(w) * h > 200000000)
            throw std::runtime_error("Clipboard image is too large");
        ComPtr<IWICFormatConverter> c;
        f->CreateFormatConverter(&c);
        check(c->Initialize(b.Get(), GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, nullptr, 0,
                            WICBitmapPaletteTypeCustom),
              "Convert clipboard bitmap");
        Image out(w, h);
        check(c->CopyPixels(nullptr, w * 4, UINT(out.pixels.size() * 4),
                            reinterpret_cast<BYTE *>(out.pixels.data())),
              "Copy clipboard pixels");
        return out;
    }
    throw std::runtime_error("Clipboard does not contain a supported image");
}
void copyImage(HWND hwnd, const Image &a) {
    SIZE_T bytes = sizeof(BITMAPV5HEADER) + a.pixels.size() * 4;
    HGLOBAL block = GlobalAlloc(GMEM_MOVEABLE, bytes);
    if (!block)
        throw std::bad_alloc();
    auto *header = static_cast<BITMAPV5HEADER *>(GlobalLock(block));
    if (!header) {
        GlobalFree(block);
        throw std::bad_alloc();
    }
    ZeroMemory(header, sizeof(*header));
    header->bV5Size = sizeof(*header);
    header->bV5Width = a.w;
    header->bV5Height = -a.h;
    header->bV5Planes = 1;
    header->bV5BitCount = 32;
    header->bV5Compression = BI_BITFIELDS;
    header->bV5RedMask = 0x00ff0000;
    header->bV5GreenMask = 0x0000ff00;
    header->bV5BlueMask = 0x000000ff;
    header->bV5AlphaMask = 0xff000000;
    header->bV5CSType = LCS_sRGB;
    auto *p = reinterpret_cast<uint32_t *>(header + 1);
    for (size_t i = 0; i < a.pixels.size(); i++) {
        unsigned a8 = a.pixels[i] >> 24;
        uint32_t v = a8 << 24;
        for (int c = 0; c < 3; c++)
            v |= (a8 ? std::min(255u, (((a.pixels[i] >> (8 * c)) & 255) * 255 + a8 / 2) / a8) : 0) << (8 * c);
        p[i] = v;
    }
    GlobalUnlock(block);
    try {
        ClipGuard lock(hwnd);
        if (!EmptyClipboard() || !SetClipboardData(CF_DIBV5, block))
            throw std::runtime_error("Cannot copy image");
    } catch (...) {
        GlobalFree(block);
        throw;
    }
}
std::vector<std::wstring> expandPaths(const std::vector<std::wstring> &paths) {
    namespace fs = std::filesystem;
    std::vector<std::wstring> out;
    auto add = [&](const fs::path &p) {
        auto ext = p.extension().wstring();
        std::transform(ext.begin(), ext.end(), ext.begin(), towlower);
        if (ext == L".png" || ext == L".jpg" || ext == L".jpeg" || ext == L".bmp" || ext == L".tif" ||
            ext == L".tiff" || ext == L".gif" || ext == L".webp" || ext == L".heic" || ext == L".heif" ||
            ext == L".jxr")
            out.push_back(p.wstring());
    };
    for (auto &path : paths) {
        std::error_code ec;
        if (fs::is_directory(path, ec)) {
            for (auto &e : fs::directory_iterator(path, fs::directory_options::skip_permission_denied, ec))
                if (e.is_regular_file(ec))
                    add(e.path());
        } else
            add(path);
    }
    std::sort(out.begin(), out.end());
    out.erase(std::unique(out.begin(), out.end()), out.end());
    return out;
}
} // namespace cat
