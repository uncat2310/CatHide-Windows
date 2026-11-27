#pragma once
#include "Core.h"
#include <windows.h>
#include <wincodec.h>
#include <wrl/client.h>
namespace cat {
using Microsoft::WRL::ComPtr;
void check(HRESULT, const char *);
uint64_t imageDecodeCount();
ComPtr<IWICImagingFactory> factory();
Image loadImage(const std::wstring &, int maxSide = 0, int *pixelW = nullptr, int *pixelH = nullptr);
Image decodeStream(IStream *, int maxSide = 0);
void saveImage(const Image &, const std::wstring &, bool jpeg);
Image pasteImage(HWND);
void copyImage(HWND, const Image &);
std::vector<std::wstring> expandPaths(const std::vector<std::wstring> &);
} // namespace cat
