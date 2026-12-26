<div align="center">

<img src="assets-src/app-icon.png" width="84" alt="猫猫藏藏">

# 猫猫藏藏 CatHide · Windows 版

**按 `F1` 截图，按 `A` 隐去敏感信息，检查后按 `Enter` 复制。**

截长网页、把图片里的表格粘进 Excel，或直接在原图上看译文。<br>免安装，内置本地 OCR，打码和取色无需联网。

[**下载 CatHide.exe**](https://github.com/uncat2310/CatHide-Windows/releases/latest/download/CatHide.exe)　·　[下载 ZIP](https://github.com/uncat2310/CatHide-Windows/releases/download/v3.4.30/CatHide-v3.4.30-Windows-x64.zip)　·　[稳定版 3.4.30](https://github.com/uncat2310/CatHide-Windows/releases/latest)　·　[macOS 版](https://github.com/uncat2310/CatHide)

<img src="docs/screenshots/editor.png" alt="精修窗口，聊天记录中的地址、订单号和二维码已遮挡，右上角的星光方格是自动打码">

</div>

[**3.4.30**](https://github.com/uncat2310/CatHide-Windows/releases/tag/v3.4.30)　改进高帧率录屏和暂停续录，减少编码繁忙时的跳帧。窗口缩小、还原时保持视频尺寸不变。

## 从一次截图开始

在 Windows 10 / 11 x64 上双击 `CatHide.exe`。首页可直接**打开、粘贴、截图**，也能拖入图片、PDF 或文件夹。即使没设全局快捷键，点「截图」也能启动选区。

按 `F1` 定格屏幕，拖出选区或单击选中窗口。**截图默认按原像素保存或复制无损 PNG**，复制时同时提供位图。

<details>
<summary>首次使用和快捷键</summary>

欢迎页可设置截图键、开机启动和常驻托盘。在设置里可重新打开欢迎页。`Tab` 切换控件，`Esc` 关闭。

<img src="docs/screenshots/home.png" width="720" alt="首页提供打开、粘贴和截图三个入口">

<img src="docs/screenshots/welcome.png" width="720" alt="欢迎页显示截图功能键和常用设置">

</details>

<img src="docs/screenshots/capture-toolbar.png" width="740" alt="截图工具栏，撤销右侧的星光方格是自动打码">

| 想做什么 | 默认按键 | 接下来 |
| --- | --- | --- |
| 复制或保存截图 | `Enter` / `Ctrl+S` | 也可双击选区复制，或另存为 PNG |
| [自动打码](#自动打码) | `A` | 核对黑块后复制，`Ctrl+Z` 整批撤销 |
| [识别文字或表格](#从截图到-excel) | `O` | 编辑识别结果，复制到 Excel 或导出 XLSX |
| [原位翻译](#翻译与-ai-识图) | `T` | 按住 `\` 对照原文，再按 `T` 关闭 |
| [取色](#取色与配色) | `C` | 未框选时复制单点色值，框选后提取主色 |
| [长截图](#长截图) | `L` | 自动滚动拼接，拖动四边裁剪，或剪掉中间一段 |
| 贴图 | `P` | 钉在屏幕上，滚轮缩放，`Ctrl` + 滚轮调透明度 |
| [录屏](#录屏与贴图) | `R` | 录选区、窗口或全屏，保存为 MP4 |
| [进入精修](#精修与导出) | `E` | 逐项打码、标注、裁剪或压缩 |

按 `Esc` 取消截图。按 `Ctrl+,` 打开「设置 → 快捷键」。点按键后直接输入新键，按 `Backspace` 或 `Delete` 清空，`Esc` 取消。「恢复默认」重置整页按键。`A`、`O`、`T`、`C` 与精修共用。

<img src="docs/screenshots/shortcuts.png" width="720" alt="点击按键直接修改，恢复默认一次重置全部按键">

### 标注和局部擦除

按 `F1` 框选，选工具后直接调粗细。想画细箭头，按 `V` 选 1 或 2 px 即可。

| 工具 | 截图 | 精修 | 截图预设（px） | 调节范围（px） |
| --- | :---: | :---: | --- | --- |
| 画笔 | `B` | `P` | 1、2、3、5、8 | 1–32 |
| 箭头 | `V` | `L` | 1、2、3、5、8 | 1–32 |
| 打码笔 | `M` | `B` | 8、16、32、64、96 | 1–120 |
| 橡皮擦 | `X` | `E` | 4、8、16、32、64 | 1–120 |

- **调粗细**　按 `[` / `]` 每次调 1 px。截图时也能滚动滚轮或左右拖数字。精修时，打码笔和橡皮擦可拖滑杆或点数字输入。四个工具分别记住粗细。
- **画箭头**　默认直线。选弧形后顺着手势拖动。落笔前按住 `Shift` 可临时切换。截图时也能分两次点击起点和终点。
- **打码**　点网格、水滴或方块，分别选择马赛克、模糊或黑色遮挡。切换只影响下一笔。重要信息建议用纯色完全盖住，发送前检查。
- **滑动选工具**　在精修底部按住工具左右滑动，粗细和配色随手切换。松开选定，按 `Esc` 或拖出工具栏取消。
- **擦一部分**　用橡皮擦划过画笔、箭头或手动打码的局部。按 `Ctrl+Z` 撤销擦除。截图时按 `E` 进入精修，标注仍可逐笔撤销和重做。

![按 M 后在截图下方选择打码效果和笔径。图中用红笔、直箭头和弧形箭头标出重点。](docs/screenshots/annotation.png)

## 自动打码

**发一张截图**　框选后按 `A`，看看有没有漏掉或多盖的地方，再按 `Enter` 复制。识别中、识别失败或未找到敏感信息时，复制和保存会暂时锁定。按 `Ctrl+Z` 可退回普通截图。

**想保留其中几项**　先按 `E` 进入精修，再按 `A`。点击图片上的框可以排除单项，点底部的类别可以整组切换。选好模糊、马赛克或纯色后，再确认打码。预览时先确认或取消打码，再复制、贴图或导出。批量识别中途取消，已完成的页面可逐页撤销。

![深色精修窗口识别出船票上的姓名、电话和编号，底部可按类别勾选并切换打码效果](docs/screenshots/redaction.png)

> 快捷打码的黑块在送入精修时已经写进图片。想逐项选择，先在截图界面按 `Ctrl+Z` 撤销，再按 `E`。分享证件、账号和付款码前，建议用不透明纯色完整遮住，并检查最终图片。

<details>
<summary>可识别的内容和本地识别组件</summary>

- 联系方式和个人信息包括电话、邮箱、验证码、地址、单位名、姓名、生日、车牌、微信号和 QQ 号等。
- 证件与交易信息包括身份证件、护照、银行卡、订单号、运单号、学号、工号、二维码和条形码等。
- 识别结果受清晰度和上下文影响。没有标签的人名、密集小字或特殊排版有可能漏识别或误选。
- 快捷打码和精修共用本地规则，结合 Windows OCR、PaddleOCR 和二维码 / 条码识别。正式版内置识别组件，首次启动自动解包和校验，约占 67 MB 磁盘空间。模型按需加载，闲置约 45–60 秒后释放。

</details>

## 从截图到 Excel

框住一张表，按 `O`。识别出行列后，可以直接在结果里校对，再点**复制表格**，到 Excel 或 WPS 选中起始单元格按 `Ctrl+V`。也可以点**导出 XLSX**，直接保存工作簿。

![左边是轮渡时刻表，右边是本机 PaddleOCR 识别出的 9 行 4 列表格，底部可导出 XLSX 或复制表格](docs/screenshots/table.png)

- **改错字**　单击单元格，`Tab` 移到下一格，`Enter` 向下，`Shift+Enter` 向上。「文字」和「表格」两种视图各自保留修改。
- **看黄角标**　混合编号里容易混淆的 `I` 和 `1` 等字符会在本机复核。黄色角标表示已纠正或仍需确认，选中该格可看提示。请对照原图检查关键数字。
- **提高识别率**　尽量只框一张表，保留完整边框。支持有框、仅横线和列对齐的无框表格。有框表格会尝试校正倾斜、透视和轻微弯曲。复杂合并单元格和严重变形仍需人工核对。

普通段落也用 `O` 识别，可以改字、复制或继续翻译。快捷截图识别到二维码时，还能查看码里的内容。

## 翻译与 AI 识图

框选后按 `T`，译文直接回填到选区。精修中的图片、长截图或 PDF 页面也可按 `T`。按住 `\` 看原文，或在精修里打开「列表」逐段对照。译文逐步显示，完成后才能复制或导出译图。

短时间内重复识别同一选区可复用本机识别结果。哔哩哔哩的整页译文和划词结果只在内存中复用约 45 秒，最多 4 条。切换模型和目标语言会分别处理。缺失的少量行会合并补译。

**划词翻译**　在其他应用里选中文字，按 `Ctrl+Alt+D`。浮窗逐步显示译文，修改原文后按 `Ctrl+Enter` 重译。可切换中文、英语、日语和韩语。

优先用 Windows UI 自动化读取选区。旧控件不提供文字接口时，会尝试复制选区并恢复剪贴板。密码框、空选区或无法安全恢复时，可直接在浮窗粘贴文字。

### 哪些内容会发给服务商？

| 操作 | 默认设置 | 自定义接口开启「AI 识图」后 |
| --- | --- | --- |
| 自动打码、取色 | 本机处理 | 仍在本机处理 |
| `O` 识别文字和表格 | 本机识别 | 图片交给所选模型识别，请求失败或表格数据不完整时回退到本机 |
| `T` 原位翻译 | 本机识字，将文字发给翻译服务 | 可同时发送图片和分段文字，让模型对照画面纠错 |
| 划词翻译 | 发送选中的文字 | 仍只发送文字 |

哔哩哔哩 Index-Translate 默认使用快速 2B，无需 API Key。设置里可切换 9B 或 35B-A3B。原位翻译会保护紧贴文字的分隔线和表格边框。**AI 识图默认关闭**。处理敏感材料时，先确认这个开关已关闭，再用本机识别或打码。即使识图失败后回退到本机，图片也可能已经发给所选服务。

### 接入自己的模型

1. 打开「设置 → 翻译」。选 DeepSeek 等服务商，或选「自定义接口」填写地址。
2. 输入 API 密钥，点模型框右侧的箭头选模型，也可手填。本机免密服务可留空。
3. 点「测试连接」验证文字翻译。开启「AI 识图」后，点「测试识图」会发送一张随机六位数字图，读对才算通过。测试不更改当前配置，点「保存」后生效。

<details>
<summary>查看 AI 识图设置示例与接口要求</summary>

<p align="center"><img src="docs/screenshots/ai.png" width="720" alt="翻译设置中的自定义接口、模型与识图测试"></p>

图中为本机测试接口，地址和模型名按实际服务填写。接口需兼容 OpenAI Chat Completions。外网地址使用 HTTPS，本机或局域网可用 HTTP。获取模型列表和测试时会访问所填接口。密钥保存在 Windows 凭据管理器，按接口隔离。

「思考模式」与「AI 识图」是两个独立开关。支持推理的模型可以在翻译时先思考，通常需要多等一会儿。图文翻译请求遇到接口不接受图片的情况时，软件会尝试仅用文字翻译。

</details>

## 取色与配色

- **取一个像素**　按 `F1`，用放大镜中心对准目标，直接按 `C` 复制 HEX 色值。
- **提取一组颜色**　框选后按 `C`，最多显示 6 种主色。用 `↑` / `↓` 选颜色，`←` / `→` 切换 HEX、RGB、HSL，按 `Enter` 复制。
- **用图片里的颜色标注**　在精修中按 `C`，点击图片取样或点色值复制。点右侧的铅笔可把颜色用于画笔或箭头。主色占比由采样估算，相近颜色会合并。

![精修取色面板列出船票的六种主色、HEX 色值与估算占比，支持 RGB 和 HSL](docs/screenshots/palette.png)

## 长截图

按 `F1` 框住需要滚动的正文，按 `L` 开始。**选区中心决定滚动目标**。网页有左右两栏时，把中心放在要截的那一栏，开始后鼠标可以移开。

滚到底部会自动结束，也可以按 `Esc` 提前收尾。截完后可以直接调整画面。

| 想怎么裁 | 操作 |
| --- | --- |
| 去掉左右空白、侧栏或滚动条 | 左右两侧任意位置都能拖，开启「剪掉一段」时也能裁边 |
| 去掉开头或末尾 | 拖动图片的上边或下边 |
| 去掉中间一段 | 按 `X` 在图内上下拖选，靠近窗口边缘会自动滚动。`Esc` 退出 |

**拖完直接保存、复制或按 `E` 精修。** 底部显示保留的像素尺寸。按 `Ctrl+Z` 撤销，`Ctrl+Y` 或 `Ctrl+Shift+Z` 重做，也可以点接缝上的「恢复」找回那一段。

| 拖动左右边缘，去掉两侧空白 | 剪掉中间一段，保留其余行程 |
| --- | --- |
| ![长截图预览，图片左右两侧有白色拖动提示，底部显示裁后的宽高](docs/screenshots/long.png) | ![开启剪掉一段后，红色虚线标出拼接位置，点击恢复可以找回该段](docs/screenshots/long-cut.png) |

<details>
<summary>长图精修、尺寸上限和拼接建议</summary>

- 按 `E` 从顶部按宽度打开。滚轮上下浏览，`Ctrl` 加滚轮缩放，`Home` / `End` 跳到首尾，`Page Up` / `Page Down` 翻页。
- 精修里按 `Ctrl+Z` 撤销，`Ctrl+Y` 或 `Ctrl+Shift+Z` 重做。裁剪、旋转、打码和标注按操作顺序恢复。
- 避开固定侧栏、视频和浮动按钮。目标被遮住或窗口移位时，软件会停止滚动。重复列表、动画等导致拼接位置不确定时，只保留已匹配的部分。
- 最多 100,000 像素高，总像素不超过 134,217,728。宽 1,920 像素时，最多约 69,905 像素高。
- 预览按原图像素保存。精修中的超长图会分段识别、合并跨段文字。预览可缩小，导出 PNG 和复制译图按裁后的原像素合成，打码部分在识别前已遮挡。请等翻译完成再导出。

</details>

## 精修与导出

拖入图片、PDF 或整个文件夹，或按 `Ctrl+V` 粘贴图片。底部缩略图可以切换文件和页面，每张图片都能单独撤销、重做。支持 PNG、JPEG、WebP、GIF、BMP、TIFF 和 OpenEXR。

| 精修操作 | 默认快捷键 |
| --- | --- |
| 涂抹 / 框选打码 / 橡皮擦 | `B` / `R` / `E` |
| 画笔 / 箭头 | `P` / `L` |
| 调整线条或笔刷粗细 | `[` / `]` |
| 缩放、适应窗口 | 普通图片用滚轮，长图用 `Ctrl` 加滚轮。也可按 `Ctrl+=` / `Ctrl+-`，`Ctrl+0` 复位 |
| 移动画面 | 放大后按住空格拖动、右键拖动或按方向键 |
| 对比原图 | 按住 `\` |
| 撤销 / 重做 | `Ctrl+Z` / `Ctrl+Y` 或 `Ctrl+Shift+Z` |
| 上一张 / 下一张 | `Ctrl+←` / `Ctrl+→` |
| 复制结果 / 导出当前文件 | `Ctrl+C` / `Ctrl+S` |

**想保留截图原始像素？** 框选后按 `Ctrl+S` 直接保存 PNG，或按 `Enter` 复制。剪贴板同时提供 PNG 和位图。截图保留 Windows 提供的 8 位 RGB 像素，不保留 HDR 高位深数据。极大图片超出编辑器或显卡上限时，编辑后可能按较低分辨率导出，请留意导入提示。

### 裁剪与旋转

**长图**　打开裁剪，滚到起点选「裁掉上方」，再滚到终点选「裁掉下方」。只要当前画面就选「只留此屏」。固定比例在「比例」里，从当前画面开始选取。

**普通图片**　自由裁剪时拖边调宽高，拖角同时调整，拖框内移动选区。也可选择原比例、1:1、4:3 或 16:9。

`Enter` 完成，`Esc` 取消。两种模式都能顺时针旋转 90°。

![精修窗口处于自由裁剪，两侧多余的空白被压暗，船票上下内容完整保留](docs/screenshots/crop.png)

<details>
<summary>批量导出和 PDF 打码</summary>

- **批量导出**　可一次导出所有修改过的图片，同名文件自动改名。图片导出支持 PNG 和 JPEG，默认移除 EXIF、GPS 等照片信息。
- **PDF 翻页**　点击底部缩略图，或在左侧输入页码按 `Enter` 跳转。`Page Up` 和 `Page Down` 在当前 PDF 内翻页。移除页面后，页码按导出顺序重排。
- **PDF 导出**　可打开有密码的文件，逐页打码或在自动识别时勾选全部页面。导出的新 PDF 由处理后的页面图片组成，原有文字层不会保留，文字也不能再直接选中。高分屏下导出保留各页原尺寸。带 ICC 色彩配置的 PDF 在 Windows 和 macOS 上可能显示不同。分享前请逐页检查遮挡范围。

</details>

<details>
<summary>智能压缩和文件大小</summary>

在「导出 → 智能压缩」查看预计大小、格式和尺寸。软件会根据截图或照片选择压缩方案，点「复制」可把小文件粘贴到聊天窗口。

<p align="center"><img src="docs/screenshots/compress.png" width="520" alt="智能压缩示例，尺寸从 1728 × 972 缩小到 864 × 486，PNG 从 417 KB 减到 138 KB"></p>

PNG 使用无损编码，JPEG 有损。勾选「尺寸缩小一半」会减少像素，文件不一定更小，保存前可比较实际大小。压缩复制产生的临时文件会在正常退出时清理。

</details>

## 录屏与贴图

- **录屏**　按 `F1` 后直接按 `R` 录鼠标所在的屏幕，拖出选区再按 `R` 录局部，单击窗口再按 `R` 只录这个窗口。移动或调整选框后，录制范围改为选区。录制中仍可按 `F1` 截图。录屏条可暂停、继续，点「完成」保存 MP4 并复制文件。默认保存到「视频」下的「猫猫藏藏」文件夹。
- **画质**　在「设置 → 录屏」中分别选择分辨率（720p、1080p、2K）和帧率（30、60、120 fps）。小选区不放大。实际帧率受屏幕刷新率、画面变化和编码能力限制。
- **编码**　默认使用 H.264。检测到硬件支持时可选 HEVC，编码器启动失败时自动改用 H.264。仅能软件编码时，最高录制 1080p 30 fps，不可用的选项会变灰。
- **窗口兼容模式**　Intel Arc B370（8086:B081）录单个窗口时自动使用软件缩放和 H.264 编码，最高 1080p 30 fps，避开窗口缩放时的显卡视频处理路径。全屏和选区沿用原设置。
- **录制选项**　可选系统声音、麦克风、两者或静音，也能设置指针效果、倒计时和保存位置。画质旁的全屏体积估算会随编码和声音变化，实际大小取决于画面内容。
- **贴图**　框选后按 `P`，或单击精修工具栏的图钉。拖动贴图可以移动，右键可以复制、另存或恢复原始大小，双击或按 `Esc` 关闭。

<p align="center"><img src="docs/screenshots/recording.png" width="500" alt="录屏设置中分开选择分辨率、帧率和编码，右上角显示全屏录制预计体积"></p>

## 安装与后台更新

[最新版](https://github.com/uncat2310/CatHide-Windows/releases/latest) 提供单文件 EXE、附许可证的 ZIP 和 `SHA256SUMS.txt`。运行需要 Microsoft Edge WebView2。可以在 PowerShell 里用 `Get-FileHash .\CatHide.exe` 核对下载文件。

关闭窗口默认回到托盘，右键托盘图标可完全退出。打开「设置 → 常规」可以手动检查更新、设置开机启动或开启后台安装。

<details>
<summary>查看设置界面、更新时机和多屏使用说明</summary>

<p align="center"><img src="docs/screenshots/settings.png" width="720" alt="常规设置中的开机启动、托盘和后台自动安装"></p>

- **自动检查更新**　仅提醒时每天检查一次 GitHub 发布信息。开启「后台自动安装」后，首次自动检查未发现新版，会依次间隔约 75 秒、3 分钟、15 分钟复查，之后每 4 小时检查一次。重启后接着上次的进度检查。
- **后台自动安装**　默认关闭。开启后，自动或手动检查发现新版就会后台下载，校验大小和 SHA-256。下载时可以继续使用。退出截图、长截图、录屏和贴图，处理好未保存内容并收起主窗口后，程序会自动替换并返回托盘。已隐藏的识别和翻译浮窗不会阻止安装。
- **多显示器**　支持跨屏框选。放大镜跟随鼠标所在屏幕的缩放比例，工具栏和取色面板优先显示在选区中心所在的屏幕。
- **管理员窗口**　需要在管理员权限窗口中截图时，可在「设置 → 快捷键」启用相应选项。授权后由后台助手接收快捷键。
- **本地数据**　设置和本地识别组件位于 `%LOCALAPPDATA%\com.local.cathide`。软件不建立截图历史。Windows 剪贴板历史和保存到磁盘的文件由你自行管理。

</details>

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

首次构建优先复用本机已校验的组件，缺少时从 [ocr-v1](https://github.com/uncat2310/CatHide-Windows/releases/tag/ocr-v1) 下载并核对 SHA-256。离线构建前请先准备 npm 和 Cargo 依赖，将 `CATHIDE_OCR_DIR` 指向包含 `onnxruntime.dll`、`det.onnx`、`rec.onnx`、`ko.onnx` 的目录。参见[组件清单](src-tauri/ocr.json)和[许可文件](src-tauri/ocr-licenses)。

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

识别基准使用 [OCR 样本](tests/ocr)，耗时单位为微秒，包含首次模型加载。快捷打码统计到返回遮挡框为止，不含窗口绘制和剪贴板写入。[表格样本](tests/ocr-table)覆盖斜拍、无框表格和混合编号等情况。

</details>

## 致谢与许可

- 桌面与界面使用 [Tauri](https://tauri.app/)、[React](https://react.dev/)、[Vite](https://vite.dev/)、[TypeScript](https://www.typescriptlang.org/)、[Lucide](https://lucide.dev/) 和 [glisse](https://glisse.kelvinzhang.com)。
- 文字与条码识别使用 Windows OCR、[PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR)、[ONNX Runtime](https://onnxruntime.ai/) 和 [rxing](https://github.com/rxing-core/rxing)。感谢 [RapidOCR](https://github.com/RapidAI/RapidOCR) 提供的 ONNX 模型与处理流程参考。
- [QuickJS](https://github.com/quickjs-ng/quickjs) 和 [rquickjs](https://github.com/DelSkayn/rquickjs) 让截图与精修能在本机共用敏感信息识别规则。
- 图片、PDF 和系统集成使用 [exrs](https://github.com/johannesvollmer/exrs)、Windows.Data.Pdf、[windows-rs](https://github.com/microsoft/windows-rs)、[webview2-com](https://github.com/wravery/webview2-rs) 和 Microsoft Edge WebView2。
- XLSX 导出使用 [rust_xlsxwriter](https://github.com/jmcnamara/rust_xlsxwriter)。默认翻译服务为[哔哩哔哩 Index-Translate](https://github.com/bilibili/Index-Translate)。

本项目采用 [MITNC-1.0](LICENSE)。裁剪示例来自 Windows v3.4.17，船票、行程和时刻表均为虚构示例。
