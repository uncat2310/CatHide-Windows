# 猫猫藏藏 · Windows 开发与致谢

[返回首页](../README.md)

## 从源码构建

Windows 后端使用 Rust，桌面框架为 Tauri 2，界面使用 React 和 TypeScript。PaddleOCR 模型由 ONNX Runtime 在本机推理，用户无需安装 Python。

Windows 11 的截图工具栏使用 Windows Composition、Direct2D 和 DirectWrite。按钮悬停时只更新高亮，磨砂背景跟随系统透明效果。窗口和快捷键仍由 Win32 管理。Windows 10 或合成不可用时自动回退到兼容绘制。

准备 Node.js 24、[Rust MSVC 工具链](https://www.rust-lang.org/tools/install)、Visual Studio C++ Build Tools 和 WebView2。在项目根目录运行以下命令。

```powershell
npm ci
npm run tauri dev
```

退出开发模式后，运行 `npm run tauri build -- --no-bundle` 生成 `src-tauri/target/release/cathide.exe`。Windows 版只链接 Rust 库，默认不再生成额外的静态库和动态库。

<details>
<summary>离线构建、测试与 OCR 基准</summary>

首次构建优先复用本机已校验的组件，缺少时从 [ocr-v1](https://github.com/uncat2310/CatHide-Windows/releases/tag/ocr-v1) 下载并核对 SHA-256。离线构建前请先准备 npm 和 Cargo 依赖，将 `CATHIDE_OCR_DIR` 指向包含 `onnxruntime.dll`、`det.onnx`、`rec.onnx`、`ko.onnx` 的目录。参见[组件清单](../src-tauri/ocr.json)和[许可文件](../src-tauri/ocr-licenses)。

```powershell
npm run typecheck
npm run build
node --test tests/*.test.mjs
cargo clippy --manifest-path src-tauri/Cargo.toml --locked --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml --locked --all-targets
```

安装中文 OCR 语言包并准备好本机模型后，可以运行识别基准和表格样本测试。两项测试默认读取 `%LOCALAPPDATA%\com.local.cathide\ocr`，也可用 `CATHIDE_OCR_DIR` 指向包含 `det.onnx` 的目录。

```powershell
cargo test --manifest-path src-tauri/Cargo.toml --locked --release --lib -- --ignored --test-threads=1 --nocapture
```

识别基准使用 [OCR 样本](../tests/ocr)，耗时单位为微秒，包含首次模型加载。快捷打码统计到返回遮挡框为止，不含窗口绘制和剪贴板写入。[表格样本](../tests/ocr-table)覆盖斜拍、无框表格和混合编号等情况。

</details>

## 发布版本

当天首版使用 `v2027.1.3` 这样的日期标签。同日修订依次用 `v2027.1.3.1`、`v2027.1.3.2`，次日从 `v2027.1.4` 开始。各段不补零，修订号范围为 1 到 65535。

用 `npm run version:set -- 2027.1.3.1` 同步清单和锁文件，再运行 `npm run tauri build -- --no-bundle`。内部版本 `2027.1.3+1` 的数字会写入 EXE 文件版本的第四段。设置、更新器、GitHub 标签和 ZIP 文件名统一用点分隔。

先在 GitHub 草稿里上传 `CatHide.exe`、ZIP 和 `SHA256SUMS.txt`，再发布正式版。当天首版标为 Latest，同日修订取消 Latest，保留三段号供旧版升级。新版从最近 5 条发布中选择版本号最高的正式版，自动安装后会再检查一次。

## 致谢与许可

- 桌面与界面使用 [Tauri](https://tauri.app/)、[React](https://react.dev/)、[Vite](https://vite.dev/)、[TypeScript](https://www.typescriptlang.org/)、[Lucide](https://lucide.dev/) 和 [glisse](https://glisse.kelvinzhang.com)。
- 文字与条码识别使用 Windows OCR、[PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR)、[ONNX Runtime](https://onnxruntime.ai/) 和 [rxing](https://github.com/rxing-core/rxing)。感谢 [RapidOCR](https://github.com/RapidAI/RapidOCR) 提供的 ONNX 模型与处理流程参考。
- [QuickJS](https://github.com/quickjs-ng/quickjs) 和 [rquickjs](https://github.com/DelSkayn/rquickjs) 让截图与精修能在本机共用敏感信息识别规则。
- 图片、PDF 和系统集成使用 [exrs](https://github.com/johannesvollmer/exrs)、Windows.Data.Pdf、[windows-rs](https://github.com/microsoft/windows-rs)、[webview2-com](https://github.com/wravery/webview2-rs) 和 Microsoft Edge WebView2。
- XLSX 导出使用 [rust_xlsxwriter](https://github.com/jmcnamara/rust_xlsxwriter)。默认翻译服务为[哔哩哔哩 Index-Translate](https://github.com/bilibili/Index-Translate)。

本项目采用 [MITNC-1.0](../LICENSE)。船票、行程和时刻表均为虚构示例。
