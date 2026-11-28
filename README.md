<div align="center">

<img src="assets-src/app-icon.png" width="96" alt="猫猫藏藏图标">

# 猫猫藏藏 CatHide · Windows 版

**给截图、照片和 PDF 快速打码的小工具：涂一涂、框一框，手机号、地址、二维码就藏好了。**

带液态玻璃界面的 Windows 应用，完全离线运行，图片不会离开你的电脑。

[macOS 版](https://github.com/uncat2310/CatHide) · Windows 10 / 11 · Tauri 2 + WebGL2 · MIT

<img src="docs/screenshots/light.png" alt="猫猫藏藏主界面：聊天截图里的地址和电话被涂抹打码，二维码被模糊，订单号被黑框遮住">

</div>

## 打码前后

| 打码前 | 打码后 |
| :---: | :---: |
| <img src="docs/screenshots/before.png" alt="原始聊天截图"> | <img src="docs/screenshots/after.png" alt="打码后的聊天截图"> |

上面这张图用了三种效果：地址和电话用**马赛克**涂抹，付款码用**高斯模糊**框选，订单号用**纯色**黑框。每一笔都保留自己的样式，同一张图里可以随意混用。按住标题栏的眼睛按钮或 `\` 键，可以随时对比原图。

## 功能

### 打码

- **三种工具**：涂抹画笔（B）、框选（R）、橡皮擦（E），笔刷大小可以无级调节（`[` / `]`）。
- **三种效果**：高斯模糊（默认）、马赛克、纯色遮挡；强度分小 / 中 / 大三档，纯色可选黑 / 灰 / 白。
- **全部在 GPU 上合成**：大图涂抹也是实时预览，不卡顿。
- 撤销 / 重做 / 清空，每张图有独立的历史记录。

### 自动识别敏感信息

按 A 或标题栏的扫描按钮，自动找出图里的隐私信息，用框标出来，并直接预览打码效果：

| 类别 | 能识别的内容 |
| --- | --- |
| 电话 / 邮箱 | 中国大陆、新加坡和国际格式的手机号、座机，邮箱地址 |
| 证件号 | 身份证、新加坡 NRIC / FIN、香港和台湾身份证、马来西亚 IC、美国 SSN、英国 NI、护照和通行证号 |
| 地址 | 中文省市区街道门牌、小区楼栋单元，新加坡 Blk / #单元 / 邮编，英美街道和邮编 |
| 姓名 | 见下方说明 |
| 银行卡 | 通过校验位检查的卡号，以及 CVV、有效期 |
| 生日 / 车牌 / 社交账号 | 出生日期，中国和新加坡车牌，微信号、QQ、wxid 等 |
| 编号 | 订单号、快递单号、学号、工号、保单号、发票号、IP 地址等 |
| 二维码 | 二维码和条形码（解不出内容的二维码也能定位） |

姓名会从这些地方找："收件人：""患者""签名"等标签后面，表格里"姓名"格子的右边或下面整列，"王先生""李老师"这类称呼，"我是张三"、"@张三"，单独成行的常见姓氏人名，以及 Mr / Mdm / Dr 开头的英文名。

识别结果只是**建议**：点一下框就能取消这一处，底部可以按类别整组取消、切换效果，确认后再一次打码；按一次撤销即可全部还原。

识别完全在本机进行：文字用 Windows 自带的 OCR（有中文语言包时识别中文，否则用系统语言），二维码和条形码用 [rxing](https://github.com/rxing-core/rxing) 检测，图片不会上传到任何地方。

**增强识别（支持手写）**：Windows 自带的 OCR 主要针对印刷体，手写字基本认不出。在设置里打开"增强识别"后，软件会再用 [PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR) PP-OCRv6 模型读一遍，手写的姓名、日期、地址也能找出来。这个组件约 51 MB（微软 ONNX Runtime 运行库 + 模型），第一次开启时才从本仓库的 [ocr-v1](https://github.com/uncat2310/CatHide-Windows/releases/tag/ocr-v1) 下载，并逐个校验 SHA-256；同样只在本机运行。开启后每张图的识别会多花 2 秒左右，不需要时可以在设置里删除组件。规则覆盖中国大陆和新加坡常见的号码与地址格式，漏掉的地方可以再用画笔补上。

<img src="docs/screenshots/dark.png" alt="深色模式：快递面单上的收件人、寄件人被黑框遮住，地址被马赛克，条形码被模糊">

### PDF 文档

打开或拖入 PDF（带密码的也可以，密码只在本机使用），每一页都能像图片一样打码、裁剪和自动识别。

- **页面散开在 Dock 里**：每一页都是一个带页码的缩略图，不同文件之间有分隔线；放不下时两端出现箭头，可以一组组翻看。也可以用标题栏文件名旁的 ‹ ›、PageUp / PageDown，或者直接输入页码跳转。
- **按需加载**：缩略图只在出现在 Dock 里时才渲染；大图只渲染正在看的页和前后相邻的页，翻远了会自动释放，几百页的扫描件也不会占满显存；打码记录一直保留。
- **整份识别**：自动识别时勾上"全部 N 页"，其余页面会按相同的类别一起打码（在当前页关掉的类别不会打），之后可以逐页检查，每页都能单独撤销。
- **真正去除内容**：导出时每一页都会变成图片，再合成一个新的 PDF。被打码的文字在新文件里**彻底不存在**，无法通过复制、搜索或删掉遮挡框来还原。代价是导出的 PDF 不能再选中文字，文件也会大一些（每页约 200 KB）。纸张大小保持不变。
- **导出**：`Ctrl+S` 默认导出整个 PDF，也可以在保存类型里选择只把当前页存成 PNG / JPEG。批量导出时图片导出为图片，每个改过的 PDF 各自导出为一个 PDF。

Word、Excel、PPT 请先在 Office 里"另存为 PDF"再打开。

### 裁剪与旋转

按 C 或标题栏的裁剪按钮进入。可以顺时针旋转 90°，比例有自由、原比例、1:1、4:3、16:9 五种。拖动边角调整大小，拖动框内移动，Enter 完成，Esc 取消。

裁剪**不会破坏原图**：已经画好的打码仍按原图坐标保存，随时可以回来重新调整裁剪范围，打码位置不会跑偏。

<img src="docs/screenshots/crop.png" alt="裁剪模式：4:3 比例裁剪框框住快递面单，底部是比例选择和旋转按钮">

### 多张图片

- 打开、拖入或粘贴图片和 PDF，也可以直接拖入整个文件夹；支持右键"打开方式"。
- 底部的玻璃 Dock 鼠标悬停时会拱起放大，按住左右划能快速切图，右键可以把图片移出列表。
- 放大图片后 Dock 会收成一个"1/5"小胶囊，不挡视线。

### 导出

- PNG 或 JPEG。导出后自动跳到下一张还没导出的图。
- **批量导出**所有已打码的图片，同名文件自动改名，不会覆盖原图。
- `Ctrl+C` 可以直接复制打码结果，粘贴到聊天软件里。
- **默认清除 EXIF / GPS 等元数据**，防止照片泄露拍摄位置。如果需要保留相机和拍摄时间，可以在设置里关掉（方向信息会自动校正）。

### 设置与快捷键

`Ctrl+,` 或标题栏的齿轮按钮打开设置。全部 23 个快捷键都能改：点一下按键，再按下新的组合键就行。如果新按键已经被别的功能占用，那个功能会自动退回默认按键，设置里会提示具体变化。

<img src="docs/screenshots/settings.png" alt="设置窗口：导出元数据开关和按工具、文件、编辑、视图分组的快捷键列表">

<details>
<summary><b>默认快捷键</b></summary>

| 功能 | 按键 | 功能 | 按键 |
| --- | --- | --- | --- |
| 涂抹打码 | `B` | 打开文件 | `Ctrl+O` |
| 框选打码 | `R` | 粘贴图片 | `Ctrl+V` |
| 橡皮擦 | `E` | 复制结果 | `Ctrl+C` |
| 裁剪图片 | `C` | 导出当前文件 | `Ctrl+S` |
| 自动识别敏感信息 | `A` | PDF 上一页 / 下一页 | `PageUp` / `PageDown` |
| 减小 / 增大笔刷 | `[` / `]` | 批量导出 | `Ctrl+Shift+S` |
| 撤销 / 重做 | `Ctrl+Z` / `Ctrl+Y` | 移除当前图片或页 | `Ctrl+Delete` |
| 清空打码 | `Ctrl+Shift+K` | 返回主界面（关闭全部） | `Ctrl+Shift+W` |
| 上一张 / 下一张 | `Ctrl+←` / `Ctrl+→` | 放大 / 缩小 | `Ctrl+=` / `Ctrl+-` |
| 适应窗口 | `Ctrl+0` | 实际大小 | `Ctrl+1` |
| 对比原图 | 按住 `\` | 平移 | 右键拖动，或按住空格拖动 |

</details>

### 界面

- Windows 11 风格的标题栏，三组玻璃工具栏居中排布。
- 浅色 / 深色 / 跟随系统；窗口带亚克力（Acrylic）半透明背景，能隐约透出桌面壁纸的颜色和光影。

<img src="docs/screenshots/home.png" alt="主界面空状态：猫猫图标、拖放提示和打开文件、粘贴剪贴板两个按钮">

## 隐私与联网

- **没有任何遥测、统计或崩溃上报**，也没有账号和更新检查。图片、PDF 和识别结果都只在本机处理，不会上传。
- 软件唯一会联网的地方，是你在设置里**主动打开"增强识别"**时下载组件：只访问本仓库 [ocr-v1](https://github.com/uncat2310/CatHide-Windows/releases/tag/ocr-v1) 里的 3 个固定文件，并逐个校验 SHA-256。组件里 ONNX Runtime 自带的遥测在代码里已关闭。
- 界面层设置了严格的内容安全策略（CSP）：除了与本机 Rust 端通信，不能访问任何网址。
- 设置（主题、快捷键、EXIF 选项）保存在 `%LOCALAPPDATA%\com.local.cathide`，增强识别组件在其中的 `ocr` 文件夹。
- 界面由系统自带的 Microsoft Edge WebView2 显示；WebView2 本身按 Windows 的隐私设置处理诊断数据，与本软件无关。

## 液态玻璃是怎么做的

Windows 没有系统级的液态玻璃，所以这里用 **WebGL2 着色器**自己画：每块玻璃是一个圆角矩形距离场，在边缘做折射、色散和高光，背后再叠一层模糊和磨砂。拖动滑块或分段控件时，手指下方会出现一个会放大内容的透镜。

页面里的工具栏、按钮其实都是透明的 DOM 元素，WebGL 画布在它们背后实时画出对应形状的玻璃。动画用的弹簧参数和 Mac 版 SwiftUI 的 `.spring(response:dampingFraction:)` 一一对应，所以两个版本的手感一致。

## 从源码构建

需要 Node.js 20+ 和 [Rust](https://www.rust-lang.org/tools/install)（MSVC 工具链，需要 Visual Studio C++ Build Tools）。Windows 10 / 11 自带 WebView2。

```bash
npm install
npm run tauri dev                    # 开发：打开窗口，前端热更新
npx tauri build --no-bundle          # 只生成 src-tauri/target/release/cathide.exe
npm run tauri build                  # 生成安装包：src-tauri/target/release/bundle/
```

只调界面时可以单独运行 `npm run dev`，然后用浏览器打开 <http://localhost:1420>。加上 `?platform=win` 或 `?platform=mac` 可以强制预览对应平台的标题栏。

<details>
<summary><b>目录结构</b></summary>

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
  components/      React 组件（标题栏、控制条、Dock、裁剪、设置、弹窗、提示）
  lib/             数据与 IO：图片与 PDF 读取、笔触模型、裁剪几何、EXIF、快捷键、导出、敏感信息规则
src-tauri/
  src/lib.rs       Rust 命令：读图片、展开文件夹、写文件、避免重名、启动参数
  src/detect.rs    自动识别：Windows OCR 与二维码 / 条形码检测
  src/paddle.rs    增强识别：PaddleOCR 文字检测与识别（ONNX Runtime，可选下载）
  src/pdf.rs       PDF：用 Windows 自带的 Windows.Data.Pdf 渲染页面，写出只含图片的 PDF
assets-src/        图标原图与生成脚本（make_win_icon.swift → app-icon.png → npx tauri icon）
docs/              液态玻璃网页原型、README 截图
```

**加一块玻璃**：用 `<Glass radius="capsule" frost={0.2}>` 包住内容（或对元素调用 `useGlassSurface`）。元素本身保持透明，WebGL 层会在它后面画出玻璃。玻璃参数的默认值在 `src/engine/types.ts` 的 `DEFAULT_GLASS`。

</details>

## 许可

[MIT](LICENSE)。截图里的聊天记录和快递面单都是虚构的演示内容。
