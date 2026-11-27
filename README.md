# 猫猫藏藏 (CatHide) Windows 版

轻量、纯净的 Windows 原生图片打码与隐私遮挡工具（C++17 + Direct3D 11 + Direct2D + DirectWrite + WIC），单文件免安装、零运行时依赖，界面与交互对标 macOS 原版 [uncat2310/CatHide](https://github.com/uncat2310/CatHide)。

## 核心特性

- **多种遮挡风格与工具（互不干扰混合使用）**：支持**马赛克**、**高斯模糊**、**纯色遮挡**（黑 / 灰 / 白）三种效果与细 / 中 / 粗强度调节，可在同一张图片的不同区域自由混用不同效果与强度，各笔划独立保留各自效果；提供**涂抹画笔**（支持 8–120 滑块调节及点击精确数值输入）、**框选矩形**与**橡皮擦**，并支持撤销 / 重做与清空。
- **非破坏性裁剪与旋转**：支持自由比例、原图比例、1:1、4:3、16:9 裁剪与顺时针 90° 旋转，随时还原，导出时基于原图全分辨率无损合成。
- **原生多图工作流与 Dock 预览栏**：支持拖放单图、多图或文件夹以及剪贴板粘贴；右键缩略图可快速导出当前图片或移出列表；底部预览条支持悬停放大与拖动切换，放大视图后自动收起为计数胶囊并可平滑展开为玻璃 Dock。
- **精准交互体验**：支持鼠标滚轮平滑缩放（锚定光标位置）、空格/右键拖动画布、方向键微调，以及按住 `\` 键或顶部眼睛图标实时对比原图。
- **隐私元数据清理与灵活命名**：导出 PNG / JPEG 时自动清理 EXIF / GPS 等隐私元数据；手动重命名后的图片按自定义名称直接导出，未重命名的图片自动附加 `_cathide` 后缀；单张导出后自动推进到下一张未处理图片，并支持一键批量导出。
- **自适应外观与自定义快捷键**：支持浅色 / 深色 / 跟随系统主题一键循环切换；点击重命名可直接原位修改文件名；打开设置（`Ctrl+,`）可自由重设应用内所有快捷键，配置保存在 `%LocalAppData%\CatHide\settings.ini`。

## 下载与使用

1. 前往 [Releases](https://github.com/uncat2310/CatHide-Windows/releases) 下载便携压缩包 `CatHide-v1.0.0-Windows-x64.zip` 或独立可执行文件 `CatHide.exe`。
2. 支持 **Windows 10 (1809+) / Windows 11 x64**，无需安装 .NET、WebView2 或额外运行库，双击 `CatHide.exe` 即可使用。

## 默认快捷键

| 操作 | 默认快捷键 |
| --- | --- |
| 打开图片 / 粘贴 | `Ctrl+O` / `Ctrl+V` |
| 涂抹 / 框选 / 橡皮 | `B` / `R` / `E` |
| 撤销 / 重做 | `Ctrl+Z` / `Ctrl+Shift+Z` |
| 清空所有打码 | `Ctrl+Shift+K` |
| 裁剪 / 确认 / 取消 | `C` / `Enter` / `Esc` |
| 导出当前 / 批量导出 | `Ctrl+S` / `Ctrl+Shift+S` |
| 复制结果到剪贴板 | `Ctrl+C` |
| 上一张 / 下一张 | `Ctrl+←` / `Ctrl+→` |
| 适应窗口 / 原图大小 | `Ctrl+0` / `Ctrl+1` |
| 设置 / 帮助 | `Ctrl+,` / `F1` |

## 从源码构建与测试

需安装 Visual Studio（MSVC C++17）与 Windows SDK。

### 使用 `build.ps1` 构建并运行测试

```powershell
# 构建发布版并运行核心单元测试（4869 项断言）
.\build.ps1 -Test

# 构建诊断版并运行端到端 UI / 渲染回归测试
.\build.ps1 -Test -Diagnostics -Output "$PWD\build\CatHide-diagnostics.exe"
.\build\CatHide-diagnostics.exe --diagnostics "$PWD\build\qa" "$PWD\tests\fixtures"
```

### 使用 CMake + Ninja 构建

```powershell
cmake -B build\cm -DBUILD_TESTING=ON
cmake --build build\cm --config Release
ctest --test-dir build\cm -C Release --output-on-failure
```

## 关联项目

- macOS 版：[uncat2310/CatHide](https://github.com/uncat2310/CatHide)

## 开源协议

本项目基于 [MIT License](LICENSE) 开源，保留原项目版权声明。
