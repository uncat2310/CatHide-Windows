# 猫猫藏藏 CatHide · Windows 版

[macOS 版](https://github.com/uncat2310/CatHide)（Swift + SwiftUI，系统 Liquid Glass）的 Windows 移植，基于 **Tauri 2 + React + TypeScript**。

Windows 没有系统级的液态玻璃，所以玻璃效果是用 **WebGL2 着色器**自己画的：圆角矩形距离场、边缘折射、色散、边缘高光，控件拖动时还有放大镜透镜。动画用的弹簧参数和 Mac 版的 `.spring(response:dampingFraction:)` 一一对应。打码同样在 GPU 上完成。

## 功能

- **打码**：涂抹画笔、框选、橡皮擦；马赛克 / 高斯模糊 / 纯色遮挡（黑 · 灰 · 白），小 / 中 / 大三档强度。每一笔保留自己的样式，同一张图可以混用。
- **编辑**：撤销 / 重做 / 清空，按住眼睛按钮或 `\` 键对比原图。
- **裁剪与旋转**：顺时针 90° 旋转，自由 / 原图 / 1:1 / 4:3 / 16:9 比例框，拖动边角调整，Enter 完成、Esc 取消。裁剪不破坏原图，打码笔触仍按原图坐标保存，可随时重新调整。
- **导出**：PNG 或 JPEG，默认清除 EXIF / GPS 等元数据，可在设置里关掉以保留原图的相机、时间和位置信息（方向会自动校正）；导出后自动切到下一张未导出的图；批量导出所有已打码的图片，同名文件不会被覆盖。
- **多图**：打开 / 拖入 / 粘贴图片或整个文件夹，也支持"打开方式"。底部玻璃 Dock 悬停时拱形放大，按住左右划可以快速切图，右键可从列表移除；放大图片后 Dock 收成"1/5"胶囊。
- **界面**：Windows 11 风格标题栏，浅色 / 深色 / 跟随系统。

快捷键沿用 Mac 版（⌘ 换成 Ctrl）：Ctrl+O 打开，Ctrl+V 粘贴，Ctrl+C 复制结果，Ctrl+S 导出，Ctrl+Shift+S 批量导出，Ctrl+Z / Ctrl+Y 撤销重做，Ctrl+Shift+K 清空，Ctrl+← / → 切图，Ctrl+= / − / 0 / 1 缩放；B / R / E 切换工具，C 裁剪，[ / ] 调笔刷，右键拖或按住空格拖动平移。全部 22 个快捷键都能在**设置**（Ctrl+, 或标题栏齿轮）里改，冲突时原来的动作自动退回默认键。

## 构建（在 Windows 上）

需要 Node.js 20+、[Rust](https://www.rust-lang.org/tools/install)（MSVC 工具链，带 Visual Studio C++ Build Tools）。Windows 10/11 自带 WebView2。

```bash
npm install
npm run tauri dev                    # 开发：启动窗口，前端热更新
npx tauri build --no-bundle          # 只生成 src-tauri/target/release/cathide.exe
npm run tauri build                  # 生成安装包：src-tauri/target/release/bundle/
```

只调界面时可以单独跑 `npm run dev`，用浏览器打开 <http://localhost:1420>；加 `?platform=win` 或 `?platform=mac` 可以强制预览某个平台的标题栏。

## 目录结构

```
src/
  engine/          GPU 部分，不依赖 React
    gl.ts          WebGL2 工具：着色器、渲染目标、纹理绑定
    shaders.ts     玻璃渲染的 GLSL（图片 → 模糊 → 玻璃 → 透镜）
    renderer.ts    玻璃渲染管线
    mask.ts        打码合成：笔触遮罩、马赛克 / 模糊 / 纯色、按笔混合
    engine.ts      帧循环、玻璃面板注册、平移缩放、画布输入分发
    spring.ts      SwiftUI 风格的弹簧动画
  controls/        每帧更新的命令式控件：分段控件、滑块、缩放条、Dock、透镜放大层
  components/      React 组件（标题栏、控制条、Dock、弹窗、提示）
  lib/             数据与 IO：图片读取、笔触模型、裁剪几何、EXIF、快捷键、导出
src-tauri/
  src/lib.rs       Rust 命令：读图片、展开文件夹、写文件、避免重名、启动参数
assets-src/        图标原图与生成脚本（make_win_icon.swift → app-icon.png → npx tauri icon）
docs/              液态玻璃网页原型
```

**加一块玻璃**：用 `<Glass radius="capsule" frost={0.2}>` 包住内容（或对元素调用 `useGlassSurface`）。元素本身保持透明，WebGL 层会在它后面画出玻璃。玻璃参数的默认值在 `src/engine/types.ts` 的 `DEFAULT_GLASS`。
