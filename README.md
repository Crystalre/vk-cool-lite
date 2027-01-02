# VK-Cool Lite

超轻量、零 GPU 占用的 **瓦尔基里（Valkyrie）带屏水冷** 开源替代控制软件，基于 **Rust + Tauri v2 + WinUSB + PawnIO** 构建。

告别近 300 MB 的 32 位 Electron 缝合怪与动辄吃掉 10%~40% GPU 的官方控制软件，让水冷真正回归安静与低温。

---

## ✅ 本构建已适配：瓦尔基里 VK V36 AMG（MS9132 / 480×480）

当前这份源码已在上游 `ysyms/vk-cool-lite` 基础上完成 **VK V36 AMG** 的真机适配，不再是原版的 `374A:A005 / Vk-Copl-08` WinUSB 协议：

| 项目 | 本机 V36 AMG 实际值 |
| :--- | :--- |
| USB 硬件 ID | `USB\VID_345F&PID_9132`（MS USB Display，宏晶微 MS9132 桥接） |
| 控制通道 | `MI_00` HID 特征报文（9 字节，Report ID 0），系统自带 `hidusb` |
| 像素通道 | `MI_03` Bulk OUT 端点 `0x04`，驱动必须为 `libusb-win32`（`libusb0.sys`） |
| 物理屏幕 | 3.95 英寸 IPS，`480×480` |
| 面板模式 | `VIC = 143`（官方驱动日志：`display 14526976 set_param, 480 x 480, vic 143!`） |
| 像素格式 | `0x22` = YUV422 / UYVY（官方日志：`set_video_in: 480x480, color=0x22, colSel=0x0`） |
| 整帧长度 | `460816` 字节 = 8 字节帧头 + `480×480×2` 字节 UYVY + 8 字节帧尾 |
| 面板物料码 | `MCVKA05`（由官方驱动日志识别；设备序列号已省略） |

### 下载 v0.6.1

Windows x64 便携包与独立可执行文件发布在 [GitHub Releases](https://github.com/Crystalre/vk-cool-lite/releases/latest)。直接双击 exe 会自动请求管理员权限，也可继续使用 `run-vk-cool-admin.cmd`；详细说明与已知限制见 [v0.6.1 发布说明](docs/release-v0.6.1.md)。

### 适配实现要点

- 新增独立零依赖驱动 crate：`src-tauri/ms9132-driver/`
  - `src/lib.rs`：76 条 HID 冷启动初始化序列（几何命令按 V36 AMG 的 480×480 / VIC 143 / 0x22 生成）、首帧后解除 mem-freeze 的 4 条命令、每 30 帧一次 `B5 00 32` 保活；整帧 64 KiB 分块 bulk 推送与失败重试。
  - `src/uyvy.rs`：RGB565 → BT.601 studio-swing UYVY（`U Y0 V Y1`，水平两像素共享 U/V）查表转换，复用缓冲区零逐帧分配。
  - `src/win.rs`：HID 通过 `hid.dll` / `setupapi.dll` 枚举打开；像素通道动态加载系统 `libusb0.dll` 的 `libusb0.sys` 后端。**全程不调用 `usb_reset`**（MS9132 复位会固件挂死）。
  - `src/bin/msdiag.rs`：独立硬件诊断程序，可推送四色象限 + 移动黄条的 480×480 测试卡。
- 应用侧 `src-tauri/src/usb_display.rs` 改为调用 `ms9132_driver::Ms9132Display`；合成器继续输出逻辑 RGB565，不再做原 WinUSB 专用的 R/B 交换（旧配置字段保留反序列化兼容，但界面已移除无效开关）。
- CPU 监控沿用上游 PawnIO（AMD Zen 1~5）；GPU 监控沿用上游 AMD ADL2 PMLog / NVIDIA NVML，二者与屏幕协议无关。v0.4.0 起，GPU 热点 / 显存 / 风扇通过 AMD ADL2 PMLog 传感器 `27 / 9 / 14` 读取，CPU 风扇通过 PawnIO `LpcIO` 只读访问主板 Nuvoton NCT6799D。

### 自由布局模式（Free Layout）

界面顶部新增「经典表盘 / 自由布局」切换。经典模式保持原有 6 套表盘与固定 HUD；自由布局把 480×480 屏幕变成可自由编排的画布，设计参考 [aie1123/vk-cool-lite](https://github.com/aie1123/vk-cool-lite) 的方屏工作台思路（MIT），后端渲染器与编辑器为本项目独立实现，并直接复用现有 MS9132 推帧链路，不包含其 VK03 驱动或 VDS 组件。

- **后端渲染** `src-tauri/src/free_layout.rs`：控件支持 `text`（文字）、`bar`（进度条）、`gauge`（环形仪表）三种样式；指标包括 CPU 占用/温度/功耗/频率/风扇、GPU 占用/温度/功耗/频率/热点/显存/风扇、内存占用、含秒时钟、时:分时钟、日期、自定义文本。文字使用微软雅黑粗体以正确显示中文，经典表盘仍用原 Segoe UI 字体。
- **背景**：内置午夜深蓝、极光、深海、暖霞、冰川白、石墨灰 6 套渐变；也可在自由布局中直接选择 PNG/JPEG/WebP/BMP/GIF/视频作为背景并叠加实时控件（视频仍依赖 ffmpeg）。
- **编辑器** `src/free-layout.js`：在实时预览上拖动控件移动、拖动右下角手柄缩放（4px 网格吸附，按住 Alt 临时关闭）；支持添加、复制、删除、上移/下移图层、恢复默认、撤销/重做（Ctrl+Z / Ctrl+Y）、方向键 1px / Shift+方向键 10px 微调；按住 **Shift** 点击预览或图层标签可多选，并整体移动、批量复制 / 删除 / 调层。
- **属性面板**：可修改指标、样式、标题/自定义文本、是否显示标题、X/Y/宽/高、字号、满量程、底板不透明度、文字颜色、进度/仪表颜色。
- **实时与持久化**：背景与控件在后端以 RGB565 合成后经 MS9132 推送；编辑预览直接读取后端合成帧（480×480 RGBA），保持正向用于编辑；冷头输出可单独按屏幕旋转角度旋转。`layout_mode` 与 `free_layout` 保存在 `%LOCALAPPDATA%\VK-Cool-Lite\config.json`，加载和提交时会裁剪非法尺寸/坐标/数量并保留旧配置兼容。

### 屏幕旋转（v0.5.0）

- 左侧输出控制支持 **0° / 90° / 180° / 270°** 顺时针旋转。
- **旋转仅作用于冷头实屏输出，界面预览保持正向**；自由布局选框、图层和拖拽方向也保持正向。
- 旋转在 Rust 合成器的最终 RGB565 编码阶段统一处理，经典表盘、自定义媒体、HUD 和自由布局控件都会生效。
- 旋转角度保存在配置的 `rotation` 字段，重启自动恢复，非法角度会归一化为 0°。

### 界面外观（v0.6.0）

- 顶栏右上角的外观按钮提供 **跟随系统 / 浅色 / 深色** 三个选项，选择保存在本机 WebView 存储中，重启后自动恢复。
- 「跟随系统」会监听 Windows 的浅色 / 深色设置并实时切换；选择深色或浅色时，也会同步原生窗口标题栏主题。
- 外观设置只影响前台控制界面和原生窗口，不会改变 480×480 冷头输出；经典表盘与自由布局的背景、配色仍由各自配置决定。

### 画质与经典主题修复（v0.6.1）

- **RGB565 色彩抖动**：自由布局的 6 套渐变背景、6 套经典表盘背景以及图片 / GIF 转换在量化到 RGB565 时使用 4×4 Bayer 有序抖动，用细微纹理打散大面积色带，同时保持局部平均颜色不变。
- **预览采样**：经典模式 240×240 预览从隔点取样改为 2×2 区块平均，避免抖动纹路、细线和渐变在缩略预览中产生抽样偏差。
- **极光扫秒预览一致性**：前端新增与 Rust 合成器相同的两段波形极光背景公式，并复现 RGB565 抖动；背景按 480×480 缓存，表盘、刻度、秒弧和时钟保持矢量重绘。修复了旧预览使用径向光晕、与冷头极光带背景不一致的问题。

### 本机验证结果（AMD Ryzen 9 7950X + Radeon RX 7900 XTX + Windows 11 x64）

- 驱动单元测试 4 项全部通过（初始化序列 76 条与几何字节、官方帧长 460816、纯色 BT.601 数值、色度两像素平均）。
- 真机 `msdiag`：`CONNECTED (HID init command warnings: 0)`，连续推送 150 帧全部成功（稳定约 12 ms/帧，实测 20 fps 推流约 7.5 秒）。
- 肉眼验收：左上红、右上绿、左下蓝、右下白四色象限方向与颜色均正确，黄色竖条从左向右正常移动，中央黑色十字位置正确。
- 完整应用以管理员身份启动验证通过：窗口显示 `VK V36 AMG · MS USB Display 已连接`、`480×480` 与 `已同步`；界面预览为冰川指针时钟；实测遥测读数包含 CPU 温度 59°C / 占用 10% / 功耗 62W / 频率 4.37GHz、GPU 温度 25°C / 占用 1% / 功耗 97W、内存 17%；冷头实屏显示冰川主题表盘。
- Rust release 库测试 13 项通过：自由布局 7 项、AMD PMLog 传感器单位/范围 2 项、NCT6799D 风扇计数换算与模块完整性 2 项、屏幕旋转角度归一化与 90°/180°/270° 像素映射 2 项。
- 自由布局真机/界面验收：经典模式切换自由布局成功；默认午夜深蓝背景上显示含秒时钟、CPU/GPU 环形仪表、内存进度条；实测拖动紫色内存条从 y=361 到 y=332，并在默认下拉指标「CPU 温度」点击添加后拖到 (208,396)，`config.json` 实时落盘为 5 个控件且预览/冷头实屏同步更新；点击「恢复默认」后恢复为默认 4 个控件并持久化。界面截图为 `docs/free-layout.png`。
- v0.4.0 真机验证：GPU 核心 29°C、热点 35–36°C、显存 56–58°C、GPU 风扇 896–899 RPM、CPU 风扇 931–934 RPM；经典 HUD 合并胶囊、右侧栏完整显示、自由布局 Shift 多选（27 项前端交互断言）均通过。
- v0.5.0 真机验证：依次测试 90°、180°、270° 冷头输出旋转，界面预览保持正向；960×640 四角度预检无溢出，自由布局在旋转状态下选框与拖拽方向保持正向。
- v0.6.0 界面验证：无头 Edge 验证浅色 / 深色 / 跟随系统切换、重启持久化、系统主题实时变化、键盘导航与点击外部关闭；900×600、960×640、1440×900 布局均无重叠或横向溢出，冷头预览配色不受界面主题影响。本版未改动冷头合成与推流链路，也未新增冷头实机验证。
- v0.6.1 修复验证：Rust release 库测试 16 项通过，新增有序抖动无偏性、自由布局背景去色带与预览 2×2 平均采样测试；极光扫秒后端主题与前端预览背景在表盘外 137,491 个像素完全一致；无头 Edge 切换主题、缓存复用与页面渲染无运行时错误。本版未新增冷头实机验证。

### 使用注意

1. **需要管理员权限**：v0.3.1 起应用会在创建托盘/推流引擎前自动请求 UAC 提权；直接双击 exe 也可以，点“是”即可。仍可双击项目根目录的 `run-vk-cool-admin.cmd`。本机 Windows 11 Insider Preview（Build 29728）自带的 WebView2 159.0.4402.78 在非管理员令牌下启动即于 `msedge_elf.dll` 崩溃（异常 `0x80000003`）；对照测试过微软固定版 158.0.4370.61，同样在非管理员下崩溃，且不随应用分发。管理员 + 系统 WebView2 159 的组合已实机验证窗口与推流均正常。应用使用独立的 `%LOCALAPPDATA%\VK-Cool-Lite\WebView_Admin_V36` 数据目录，不碰旧版的 `WebView_Admin`。
2. 使用前必须彻底退出官方 `Myth.Cool`（包括托盘图标），否则独占的 HID / bulk 句柄会导致连接失败。
3. `MI_03` 必须已绑定 `libusb-win32`（本机由官方 Myth.Cool 驱动安装器绑定，`libusb0.dll` 位于 `C:\Windows\System32`）。不要用 Zadig 改成 WinUSB；卸载官方软件不影响已绑定的驱动。本交付在 exe 同目录附带了 `libusb0.dll` 作为后备。
4. 构建需要 Rust stable（MSVC 工具链）、Node.js 18+、Visual Studio Build Tools（MSVC + Windows SDK）。命令与上游一致：`npm install` 后执行 `npm run tauri build -- --no-bundle`，产物在 `src-tauri/target/release/vk-cool-lite.exe`。本机验证使用 Rust 1.101.0、Node.js 22.24.0、MSVC 14.44 与 Windows SDK 10.0.26100。
5. 仓库根目录的 `run-vk-cool-admin.cmd` 会用管理员身份启动构建产物，用于规避上述本机非管理员 WebView2 崩溃。视频转码可选依赖系统中的 `ffmpeg`；内置表盘、图片、GIF 等无需 ffmpeg。

> 以下为上游原始说明，其中关于 B360-LCD / WinUSB / `374A:A005` 的描述仅适用于原版代码；本构建的实际协议以上方适配说明为准。

> [!IMPORTANT]
> 以下为上游原始说明：**上游仅提供源码，不发布预编译 Release**。本 Fork 已发布 Windows 预编译版本，请使用上方「下载 v0.6.1」中的 GitHub Releases 资产。

---

## 本机实测配置与硬件兼容说明（请先阅读）

本项目完全基于作者个人主机逆向与开发，**仅在以下唯一硬件环境中完成实机验证**：

| 部件 | 本机实际型号 / 参数 |
| :--- | :--- |
| **水冷型号** | **瓦尔基里 VK B360-LCD**（USB 屏幕设备名 `Vk-Copl-08`，`USB\VID_374A&PID_A005`，`480×480` 方形屏，宏晶微 MSDisplay v2 协议） |
| **CPU** | **AMD Ryzen 7 9800X3D**（Zen 5） |
| **主板** | **技嘉 GIGABYTE X870E AORUS PRO ICE** |
| **内存** | **48GB DDR5** |
| **显卡** | **NVIDIA GeForce RTX 4080 SUPER** |
| **操作系统** | Windows 11 x64 |

### ⚠️ 无法直接适配其他型号 — 需自行修改源码

由于作者手上没有其他型号的水冷及其他平台硬件，**本项目无法保证开箱适配其他水冷型号、屏幕分辨率或非 AMD+NVIDIA 组合**；如果你使用其他设备，需要按实际情况自行修改源码并重新编译：

1. **其他水冷型号 / 不同屏幕分辨率**：
   - 请先用 USB 抓包工具确认自己设备的 `VID / PID`、分辨率及通信协议，修改 [src-tauri/src/usb_display.rs](src-tauri/src/usb_display.rs) 中的 `VK_VID`、`VK_PID`、`FRAME_WIDTH`、`FRAME_HEIGHT` 与握手/分包逻辑，并同步调整 [src-tauri/src/compositor.rs](src-tauri/src/compositor.rs) 中的画面尺寸与 HUD 坐标。
2. **Intel CPU 用户**：
   - 目前的 **CPU 温度** 与 **CPU 功耗** 通过内置的微软签名 `PawnIO` + `AMDFamily17.bin`（SMN `0x00059800` 与 AMD RAPL MSR `0xC0010299 / 0xC001029B`）直读，适用于 AMD Zen 1 ~ Zen 5 处理器。
   - Intel CPU 用户需自行在 [src-tauri/src/pawnio.rs](src-tauri/src/pawnio.rs) 与 [src-tauri/src/telemetry.rs](src-tauri/src/telemetry.rs) 中补充 Intel MSR 读取模块（或自行开启 HWiNFO64 共享内存作为温度兜底）。
3. **显卡支持说明**：
   - **NVIDIA 显卡**通过 `NVML`、**AMD 显卡**通过 `ADL2 PMLog` 原生直读温度、功耗与频率；**Intel 显卡**用户需自行在 [src-tauri/src/telemetry.rs](src-tauri/src/telemetry.rs) 中扩展。
   - **CPU 占用率、CPU 频率、GPU 占用率（Windows PDH 同任务管理器口径）、内存占用率** 均走 Windows 原生 API，AMD / Intel / NVIDIA 全平台通用。

### 社区衍生适配（第三方 Fork）

如果你使用的是其他型号的瓦尔基里屏幕，可优先查看社区维护的适配分支：

* **[txjyt0599-cell/vk-cool-lite](https://github.com/txjyt0599-cell/vk-cool-lite)**（`feat/al125-amd-moontide-admin-startup` 分支）：适配 **VK AL125（240×240 风冷屏）**、新增 **月潮（Moontide）** 主题与 AMD 热点监控。

*(欢迎有其他水冷或硬件平台的朋友 Fork 自行适配，或提 Issue 将你的适配仓库登记到上方列表。)*

---

## 实测性能对比（本机任务管理器口径）

> 测试条件：同步播放 60 FPS 本地视频 + 全部实时监控开启

| 对比指标 | 官方 `Myth.Cool`（后台） | 官方 `Myth.Cool`（前台） | **`VK-Cool Lite`（后台 60fps）** |
| :--- | :--- | :--- | :--- |
| **磁盘占用** | `297.3 MB` | `297.3 MB` | **`~14.6 MB`**（单文件 `.exe`） |
| **进程数** | `7 ~ 8 个` | `8 ~ 9 个` | **`1 个`**（关窗即销毁 WebView2） |
| **CPU 占用** | `4.9%`（含 HwMonitor） | `5.7% ~ 7.2%` | **`0.2% ~ 0.4%`** |
| **GPU 占用** | `11.5%` | **`40.5%`** | **`0.0%`** |
| **内存（专用工作集）** | `388.9 MB` | `500.3 ~ 576.3 MB` | **`~192 MB`**（含 360 帧 60fps 缓存；静态/表盘主题仅 ~25 MB） |

---

## 核心特性

* **物理级 0% GPU 占用**：选择视频时通过 `FFmpeg` 一次性预解码为屏幕原生 `480×480 BGR565/RGB565` 裸帧缓存在内存，后台循环推屏零视频解码、零图形上下文；前台预览框同样直接复用内存帧（零 `<video>` 硬解），窗口失焦或最小化瞬间自动停帧。
* **关窗即销毁前端进程 & 可靠前台唤醒**：关闭窗口彻底销毁全部 `WebView2` 进程，仅留单个原生 Rust 后台线程与托盘图标；后台状态下点击托盘图标、桌面快捷方式或再次启动 `.exe` 会毫秒级唤醒并将窗口拉回最前台。
* **原生直读 14 项硬件监控（零第三方常驻软件）**：
  - `CPU 温度 (°C)` / `CPU 功耗 (W)`（AMD PawnIO SMN + RAPL MSR）
  - `CPU 占用 (%)` / `CPU 频率 (GHz)`（Windows 原生 `GetSystemTimes` + `CallNtPowerInformation` + PDH）
  - `CPU 风扇转速 (RPM)`（主板 Nuvoton NCT6799D / PawnIO LpcIO 只读）
  - `GPU 温度 (°C)` / `GPU 功耗 (W)` / `GPU 频率 (MHz)`（NVIDIA `NVML` & AMD `ADL2` 原生直读）
  - `GPU 热点温度 (°C)` / `GPU 显存温度 (°C)` / `GPU 风扇转速 (RPM)`（AMD ADL2 PMLog）
  - `GPU 占用 (%)`（Windows PDH `GPU Engine` 聚合，与任务管理器完全同口径）
  - `内存占用 (%)`（Windows 原生 `GlobalMemoryStatusEx`）
  - `时钟与日期`
* **6 套高清晰 480×480 内置秒针主题（4 亮色 + 2 深色）**：**冰川指针** / **晨曦极简** / **晴空仪表** / **薄荷青瓷** / **极光扫秒** / **机械表盘**，全部自带 1 FPS 实时走动机械秒针或 60 秒扫秒弧；同时支持拖入/选择 `MP4 / MOV / MKV / WebM / GIF / PNG / JPG / WebP`。
* **4K 全屏自适应 UI**：高分屏对称双列界面，支持浅色 / 深色 / 跟随系统三种外观，默认紧凑小窗与 2K/4K 最大化全屏均可矢量清晰铺满。
* **冷头屏幕旋转**：支持 0° / 90° / 180° / 270° 顺时针旋转，仅影响冷头实际输出，界面预览保持正向。

---

## 从源码构建与使用

### 环境要求
* Rust (`stable`, `x86_64-pc-windows-msvc`)
* Node.js 18+ & npm
* Windows 10/11（自带 Edge WebView2）
* 可选（如需视频转码）：安装 `ffmpeg`（位于系统 `PATH` 或 `C:\tools\ffmpeg\bin\ffmpeg.exe`）

### 构建步骤
```powershell
git clone https://github.com/ysyms/vk-cool-lite.git
cd vk-cool-lite
npm install
npm run tauri build -- --no-bundle
```
编译产物位于：`src-tauri/target/release/vk-cool-lite.exe`。

### 运行步骤
1. **先彻底退出官方 `Myth.Cool`**（WinUSB 为独占接口，避免同时占用）。
2. 双击运行编译好的 `vk-cool-lite.exe`（支持命令行参数 `--silent` 静默启动至托盘）。
3. **启用 AMD CPU 温度与功耗**：在界面「CPU 温度」旁点击 **「装驱动」** 安装内置微软签名的 `PawnIO` 驱动，随后点击 **「提权」** 以管理员运行。
4. **免 UAC 桌面快捷方式 + 开机自启（可选）**：直接双击仓库根目录的 `一键安装桌面快捷方式.bat` 授权一次即可在桌面生成免弹窗快捷方式。
5. **一键关闭自启与彻底卸载**：双击仓库根目录的 `一键卸载.bat`（对应 `uninstall.ps1`），自动停止运行中进程、注销开机自启计划任务 `VK-Cool-Lite`、移除桌面快捷方式并清理 `%LOCALAPPDATA%\VK-Cool-Lite`。

---

## 架构概览

```text
vk-cool-lite/
├── index.html                  # 4K 自适应双列控制界面（浅色 / 深色 / 跟随系统）
├── src/main.js                 # 即改即生效交互、外观切换、rAF 同频内存帧预览与拖拽支持
├── src/appearance.js           # 外观偏好校验、系统主题解析与持久化
├── install_shortcut.ps1        # 计划任务免 UAC 快捷方式与开机自启脚本
├── uninstall.ps1               # 一键停用自启与彻底卸载脚本
└── src-tauri/src/
    ├── usb_display.rs          # WinUSB / MSDisplay v2 协议直推与容错重连（改型号入口）
    ├── compositor.rs           # RGB565 零分配渲染、6 套带秒针表盘、自适应多行 HUD
    ├── board_fans.rs           # PawnIO LpcIO 只读访问 NCT6799D CPU 风扇计数
    ├── pawnio.rs               # PawnIO 驱动通信 & AMD SMN 温度 / RAPL 功耗直读
    ├── telemetry.rs            # Windows PDH CPU 频率与 GPU 占用、NVML/ADL2、单实例唤醒置顶
    ├── telemetry/amd.rs        # AMD 显卡 ADL2 PMLog 只读监控模块
    └── lib.rs                  # Tauri v2 生命周期、异步解码、配置持久化与托盘管理
```

---

## 致谢与许可

* 本项目采用 [MIT License](./LICENSE) 开源。
* 内置驱动安装器与传感器模块来源于开源项目 [PawnIO](https://github.com/namazso/PawnIO) 与 [LibreHardwareMonitor](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor)，遵循各自原始许可协议。
