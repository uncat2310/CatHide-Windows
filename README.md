<div align="center">

<img src="assets-src/app-icon.png" width="80" alt="猫猫藏藏">

# 猫猫藏藏 CatHide · Windows

截图后直接打码、标注、提取文字或查看译文。也能截长图、录屏和处理 PDF。

[**下载 CatHide.exe**](https://github.com/uncat2310/CatHide-Windows/releases/latest/download/CatHide.exe) · [ZIP 压缩包](https://github.com/uncat2310/CatHide-Windows/releases/latest) · [macOS 版](https://github.com/uncat2310/CatHide)

Windows 10 / 11 · x64 · 免安装

<img src="docs/screenshots/editor.png" width="760" alt="在精修窗口中遮住聊天记录里的地址、订单号和二维码">

</div>

## 截图并打码

双击 `CatHide.exe` 即可使用。关闭主窗口后，仍可从系统托盘打开。

1. 按 `F1`，拖出选区或单击一个窗口。
2. 按 `A` 自动遮住电话、邮箱、二维码等信息。分享前检查有无遗漏。
3. 按 `Enter` 复制，或按 `Ctrl+S` 保存为无损 PNG。按 `Esc` 取消。

## 截图工具

框选后，点击工具栏图标或使用快捷键。按键可在「设置 → 快捷键」中修改。

| 功能 | 默认按键 | 用法 |
| --- | :---: | --- |
| 识别文字和表格 | `O` | 复制文字或表格，也可导出 XLSX |
| 原位翻译 | `T` | 译文逐步填回原图，按住 `\` 对照原文 |
| 长截图 | `L` | 框住要滚动的一栏，拼接后可裁边或剪掉中间一段 |
| 手动打码 | `M` | 选择马赛克、模糊或纯色。按 `X` 局部擦除 |
| 标注 | `B` / `V` | 用画笔或箭头标出重点，按 `[` 或 `]` 调粗细 |
| 取色 | `C` | 提取选区主色。只取一个点时，无需框选 |
| 贴图 | `P` | 把截图固定在屏幕上，滚轮缩放，双击关闭 |
| 精修 | `E` | 逐项选择打码内容、裁剪图片或压缩导出 |

将图片、PDF 或文件夹拖进主窗口，也能直接精修。

**划词翻译**　在其他应用里选中文字，按 `Ctrl+Alt+D` 查看译文。

## 录屏

- **全屏**　按 `F1`，再按 `R`。
- **单个窗口**　按 `F1`，单击目标窗口，再按 `R`。
- **固定区域**　按 `F1`，拖出选区，再按 `R`。

在「设置 → 录屏」里调整画质、声音和保存位置。录制结束后自动保存 MP4 并复制视频文件。

---

打码和默认文字识别在本机完成。在线翻译会发送待译文字，开启「AI 识图」后，识别和截图翻译还会向所选服务发送图片。

[使用指南](docs/guide.md) · [开发与致谢](docs/development.md) · [许可证](LICENSE)
