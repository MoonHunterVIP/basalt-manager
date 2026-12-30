<div align="center">

<img src="basalt-mark.svg" alt="Basalt Manager" width="110">

# Basalt Manager

### 简单地运行 Basalt。

在你的 NVIDIA 显卡上跑本地大模型——在窗口里、浏览器里，或从终端。

[界面](#界面) · [**安装**](#安装) · [功能](#功能) · [显卡](#如何识别显卡) · [终端](#终端-basalt) · [帮助](#帮助与链接)

[![下载](https://img.shields.io/badge/%E4%B8%8B%E8%BD%BD-latest-0ab887)](https://github.com/MoonHunterVIP/basalt-manager/releases/latest)
![Version](https://img.shields.io/badge/version-2.0-orange)
![Platforms](https://img.shields.io/badge/platforms-Linux%20%C2%B7%20Windows-lightgrey)
![Rust](https://img.shields.io/badge/Rust-single%20binary-blue)
![GPU](https://img.shields.io/badge/GPU-RTX%203000%20%C2%B7%204000%20%C2%B7%205000-green)
![UI](https://img.shields.io/badge/UI-7%20%E8%AF%AD%E8%A8%80-green)
![License](https://img.shields.io/badge/license-MIT-yellow)

[🇷🇺 Русский](README.ru.md) | [🇬🇧 English](README.md) | 🇨🇳 简体中文

</div>

<p align="center">
  <img src="docs/screenshots/zh/home-dark.png" alt="Basalt Manager——带实时监控的启动面板" width="100%">
</p>

<p align="center"><sub><i>«主页»标签——选择模型和上下文，按下«启动»：启动卡片、专家图谱和硬件监控在同一屏幕。</i></sub></p>

---

<details open>
<summary><b>2.0 新版——实时专家图谱、真正的终端应用、七种语言</b></summary>

* **专家图谱。**«主页»标签上 MoE 模型全部 24 576 个专家的实时热图：每个专家住在哪里
  （显存、PCIe、内存、SSD），以及引擎此刻多频繁地使用它。看着你的模型思考。
* **`basalt`——完整的终端应用。**与管理面板同一个内核，只是没有窗口：启动、六视图
  TUI 监控器（含图表）、模型目录、客户端配置、诊断——一条命令全搞定。
* **五步首次启动向导。**显卡、引擎构建、文件夹、模型、启动——从空文件夹到运行中的
  服务器的引导之路；向导之后随时可以再打开。
* **七种界面语言。**俄语、英语、西班牙语、意大利语、韩语、土耳其语和中文——整个面板，
  包括目录里的模型描述；终端说俄语和英语。
* **一个按钮，不用再想。**«启动»加载的正是卡片上选的模型；模型真正进入内存后，按钮
  变成«卸载»。若参数有未保存的修改，它变成«应用并重启»——没有第三个按钮要找。
* **Windows：真正的安装器和卸载器**（Inno Setup）：快捷方式、图标，以及删除后什么都不
  留下的干净卸载。

</details>

## 简介

**Basalt Manager** 是本地大语言模型推理服务器（[Basalt](https://basaltllm.com)
引擎）的单用户控制面板。它覆盖从干净电脑到运行服务器的完整流程：

* **检测 NVIDIA 显卡世代**并选择匹配的引擎分支（Ampere / Ada / Blackwell）——
  从分支的 Release 下载、解压并生成启动脚本；
* **从 Hugging Face 下载模型**——63 个模型包（11 个模型家族，含来自额外仓库的
  社区模型包）的目录；断点续传，支持暂停 / 继续；
* **启动和停止服务器**并实时显示监控：生成和读取速度、显存、GPU 负载、CPU、
  内存和磁盘——本机与引擎；
* **配置客户端应用**——一键为 10 个程序（OpenCode、Zed、Cline、Continue 等）
  生成配置；
* **在独立窗口中运行**（Linux 用 GTK + WebKit，Windows 用 WebView2）或在浏览器
  中运行；托盘图标、开机自启和七种界面语言。

一切都在用户主目录中：无需管理员权限，不触碰系统目录，卸载就是删除文件夹。
管理器是**单个二进制文件**（Rust）：无需系统 Python，所有页面、目录和图标在
构建时嵌入二进制文件。

### 功能

- **显卡匹配。** 引擎为特定 GPU 世代构建，因此管理器根据 `nvidia-smi` 的
  `compute capability` 选择分支，拒绝安装或运行其他显卡的构建。检查在首次
  启动、每次管理器启动以及每次安装引擎前进行。
- **首次运行向导。** 引擎安装、引擎和模型文件夹（Windows 和 Linux 的合理
  默认值）、模型连接。
- **从适配显卡的分支 Release 获取引擎。** 管理器下载版本归档、解压并生成
  `run.sh` / `run.bat`。版本归档保留在磁盘上（回滚和清理）；切换版本或分支
  不影响模型和设置——模型文件夹是独立的。
- **更新。** 引擎和面板本身都会与 GitHub Release 核对：面板下载适配其系统和
  架构的文件并可自我更新。
- **模型仅来自 Hugging Face。** 63 个 `.basalt` 模型包（11 个模型家族，含来自
  额外仓库的社区模型包）的目录，含七种语言的描述和要求；「VRAM+RAM」列显示
  模型包的专家大小——如果 VRAM+RAM 更小，专家将从 SSD 读取；
  通过 `BASALTMF` 头校验已下载包的完整性并与仓库比对。
- **断点续传下载。** 连接中断不会从头开始：文件从同一字节继续（HTTP
  `Range`）；下载可暂停和继续；模型队列、取消和暂停——从面板操作。
- **监控。** Token 生成（tok/s）、提示词读取、VRAM 和 RAM 专家、GPU 负载、
  CPU、内存和磁盘；实时数值和图表。
- **启动预留资源。** 两种资源模式——«最大性能»或«给其他程序留空间»：
  预留显存/内存并分配 CPU 线程，保持系统流畅。
- **按模型思考的启动卡片。**它记住每个模型上次启动用的上下文和 KV 格式，只显示该模型支持的尺寸（8K…1M），并写明每个尺寸的内存代价（«128K ≈ +0.7 ГБ KV 缓存»）。「启动»加载的正是卡片上选的模型——只有当模型真正加载就绪后，按钮才变成«卸载»。
- **七种界面语言。** 俄语、英语、西班牙语、意大利语、韩语、土耳其语、中文；
  深色和浅色主题。
- **API 服务器。** OpenAI 兼容和 Anthropic 兼容模式、访问密钥、请求日志、
  10 个客户端应用的现成配置。
- **系统集成。** 独立窗口或浏览器、带菜单的托盘、开机自启、应用菜单快捷方式、
  模型文件夹迁移、单实例（重复启动不会启动第二个副本）。

### 界面

全程深色主题（也有浅色，一键切换）。实时专家图谱——专家居住热图和生成图表——就在启动卡片下方：

![专家图谱与生成图表](docs/screenshots/zh/monitor-dark.png)

*覆盖全部 24 576 个专家的 576 个格子：颜色显示专家住在哪里，光亮显示引擎此刻使用它的频率。
旁边：token 生成、提示词读取和专家分布。*

![模型目录与适配徽章](docs/screenshots/zh/models.png)

*«模型»标签——11 个家族共 63 个模型包，每个徽章都按你的硬件计算；下载可暂停、继续，并按校验和验证。*

![API 标签：服务器访问与客户端配置](docs/screenshots/zh/api.png)

*«API»标签——OpenAI 兼容和 Anthropic 兼容访问、密钥，以及十个客户端应用的一键配置。*

标签页：**主页**（模型启动与预留资源、专家图谱、监控）、**模型**（目录和下载）、
**API**（访问、密钥、客户端配置）、**日志**（服务器请求）、**设置**（存储、引擎、
语言、主题、更新）。

## 如何识别显卡

关键是 `nvidia-smi` 的 `compute capability`；显卡名称仅作备用。

| 显卡 | 架构 | 引擎分支 |
| --- | --- | --- |
| RTX 3000 (3090, 3080, 3070, 3060)、RTX A6000/A5000 | `sm_86` | [dunkman/Basalt-Ampere](https://github.com/dunkman/Basalt-Ampere) |
| RTX 4000 (4090, 4080, 4070, 4060)、RTX 6000 Ada、L4 | `sm_89` | [KurrynDev13/Basalt-Ada](https://github.com/KurrynDev13/Basalt-Ada) |
| RTX 5000 (5090, 5080, 5070, 5060)、RTX PRO Blackwell、DGX Spark | `sm_120`、`sm_121` | [jesdga95/basalt](https://github.com/jesdga95/basalt) |
| Turing / 数据中心 Ampere / Hopper / Blackwell B100 (`sm_75`、`sm_80`、`sm_90`、`sm_100`) | — | 无现成构建：禁止安装和启动 |
| 显卡无法读取 | — | «无法检测显卡»：禁止安装和启动 |

实际意味着：

- **检查不是一次性的。** 首次安装、每次管理器启动以及每次安装或启动引擎前
  都会验证显卡。
- **引擎文件夹只能整体迁移。** Linux 上所有构建位于 `~/Basalt`；Windows 上位于
  `%LOCALAPPDATA%\Programs\Basalt\engine`；模型文件夹（`%LOCALAPPDATA%\Programs\Basalt\models`）是独立的——切换版本或分支不影响模型
  和设置。
- **如果更换了显卡**，管理器显示文件夹中保存的是其他架构的构建，«运行»按钮
  变为不可用，并提议安装适配您显卡的引擎。«跳过»按钮只是关闭警告——启动仍然
  被阻止，直到不匹配解决；«重新检查»会再次询问显卡。

## 系统要求

* **操作系统：** Linux x64（Ubuntu 22.04+、Fedora 38+、Arch 及任何新鲜发行版；
  不可变系统也可用——Bazzite、Silverblue）或 Windows 10/11 x64。
* **无需系统 Python。** 面板是纯 Rust 二进制文件（页面和目录嵌入其中）。
  Basalt 引擎是 Python 服务器，但管理器会在其自己的文件夹内设置其本地环境
  （uv + Python 3.12 + cuBLAS）；用户无需安装任何内容。
* **显卡：** NVIDIA 三个世代之一——RTX 30xx (`sm_86`)、RTX 40xx (`sm_89`) 或
  RTX 50xx (`sm_120`/`sm_121`)；驱动 R580 或更新。其他世代不提供安装和启动。
* **Windows：** WebView2 Runtime（通常已安装——Edge/Office 会安装它；面板会
  检查并在缺失时提示）。
* **Linux（独立窗口）：** 系统 GTK 3 和 WebKit2GTK 库（带图形环境的发行版
  都有；缺失时面板会诚实地在浏览器中运行）。
* **互联网：** 引擎从 GitHub 下载（适配您显卡的分支 Release），模型从
  Hugging Face 下载。
* **端口：** 面板——8090，引擎——8080（通过标志/设置指定）。

## 安装

桌面面板和 `basalt` 终端是**分开安装**的——但它们共用相同的文件夹、设置和引擎
构建，所以你可以只装一个、两个都装，或并排使用。

### 桌面应用（面板）

**[下载适用于 Windows 或 Linux 的 Basalt Manager →](https://github.com/MoonHunterVIP/basalt-manager/releases/latest)**

运行适配你系统的安装程序。首次运行向导会检测你的 GPU、安装匹配的引擎构建并
连接模型。面板是单个二进制文件——无需系统 Python。

<sub>文件：`Basalt-Manager-2.0-Windows-Setup.exe` · `Basalt-Manager-2.0-Linux-x86_64.AppImage` · `Basalt-Manager-2.0-Linux-x86_64.tar.gz`</sub>

[完整安装指南](docs/INSTALL.md)——AppImage、便携 tar.gz、系统副本、卸载。

### 终端应用（`basalt`）

相同的服务器功能，无需窗口：启动、监控、模型和客户端连接——通过于面板相同的
核心。一键脚本**只安装终端**（面板单独安装，如上）：

**Linux (x86_64)**

```bash
curl -fsSL --connect-timeout 15 --max-time 120 https://github.com/MoonHunterVIP/basalt-manager/releases/latest/download/install.sh -o install.sh && sh install.sh
```

**Windows (PowerShell)**

```powershell
irm -TimeoutSec 120 https://github.com/MoonHunterVIP/basalt-manager/releases/latest/download/install.ps1 | iex
```

在 Windows 上安装后，请打开新终端，然后运行 `basalt launch`。安装程序会询问
是否将终端添加到 PATH。详细信息——见[安装指南](docs/INSTALL.md)。

## 快速开始

1. **启动面板**——打开首次运行向导。
2. **安装引擎**——管理器检测您的显卡并下载匹配的分支；选择引擎和模型文件夹
   （或保留默认值）。
3. **下载模型**——«模型»标签页：含描述和内存占用的目录；«下载»按钮——带进度、
   暂停和续传的下载。
4. **启动**——«主页»标签页：选择模型和上下文，按«启动»；模型加载后按钮
   变成«卸载»；卡片下方是实时监控。
5. **连接客户端**——«设置»→ 10 个客户端应用的配置；API 密钥在«API»标签页。

详情——见[用户指南](docs/РУКОВОДСТВО-ПОЛЬЗОВАТЕЛЯ.md)。

## 命令行标志

```
basalt-manager-panel [--port PORT] [--lang LANG] [--no-browser] [--no-tray]
                     [--install] [--uninstall] [--launch] [--autostart]
                     [--purge] [--models] [--engine] [--full] [-h | --help]
```

| 标志 | 用途 |
| --- | --- |
| `--port PORT` | 面板端口（默认 8090） |
| `--lang LANG` | 界面语言：ru、en、es、it、ko、tr、zh |
| `--no-browser` | 不自动打开浏览器（不创建独立窗口） |
| `--no-tray` | 不创建托盘图标 |
| `--install` | 在系统中安装副本（~/.local：快捷方式、启动器） |
| `--install --autostart` | 安装 + 登录时启动（托盘） |
| `--install --launch` | 安装 + 立即启动面板 |
| `--uninstall` | 移除已安装的副本（保留引擎和模型；日志始终删除） |
| `--uninstall --purge` | 同时删除设置 |
| `--uninstall --models` | 同时删除模型文件夹 |
| `--uninstall --engine` | 同时删除引擎文件夹及其全部内容（+%TEMP% 中的 vision 缓存） |
| `--uninstall --full` | 彻底清除（设置、模型、引擎；日志始终删除），无需确认 |

如果端口被另一个管理器实例占用——打开运行中的面板；如果被其他程序占用——
管理器报告并退出。

## 终端 `basalt`

无需窗口的相同服务器功能：启动、监控、模型和客户端连接——通过与管理面板相同
的核心（相同的文件夹、设置、目录和引擎分支），因此面板和终端可以同时使用。
它是单个无依赖的二进制文件。

<p align="center">
  <img src="docs/media/terminal-monitor.png" alt="basalt 监控器——带六个实时视图的 TUI" width="820">
</p>

*`basalt monitor`——六个实时视图：概览、服务、请求、硬件、日志和连接。终端界面提供
俄文与英文两种语言，按 `l` 切换。*

用[安装](#安装)部分的单行命令安装——它会询问是否将 `basalt` 添加到 PATH——
或从源码构建。**如何使用**（所有命令、标志和示例）——见
[终端指南](docs/TERMINAL_GUIDE.md)。

## 数据和路径

| 内容 | Linux | Windows |
| --- | --- | --- |
| 面板程序 | `~/.local/lib/basalt-manager`（已安装副本） | `%LOCALAPPDATA%\Programs\Basalt\manager` |
| 面板状态（设置、日志、缓存） | `~/.local/share/basalt-manager` | `%LOCALAPPDATA%\Programs\Basalt\state` |
| 引擎（构建、启动脚本） | `~/Basalt` | `%LOCALAPPDATA%\Programs\Basalt\engine` |
| 模型（默认） | `~/Basalt/models` | `%LOCALAPPDATA%\Programs\Basalt\models` |
| 引擎版本归档 | 面板状态中 | 面板状态中 |

在 Windows 上，所有内容都位于同一个文件夹，默认为 `%LOCALAPPDATA%\Programs\Basalt`（`manager` 程序、`engine` 引擎、`models` 模型、`state` 设置与日志）。安装向导会询问该根目录，程序也能自己找到它：exe 位于 `manager` 子文件夹时，其上级目录即为根目录。1.2 版安装到 `%LOCALAPPDATA%\Basalt` 的副本继续使用原有数据 —— 2.0 安装程序识别该根目录并把程序安装到同一处。引擎和模型文件夹可在设置中（«存储»）迁移：迁移模型会将文件复制到新磁盘并检查完整性。面板状态由二进制文件、已安装副本和 AppImage 共享。

> **1.0/1.1 与 1.2 版的 Windows 安装。** 1.2 版安装保留原有根目录：程序由自身位置（所在 `manager` 文件夹的上级）推导根目录，因此它的 `engine`、`models`、`state` 都在原处，2.0 安装向导也会建议同一个目录。1.0/1.1 版（设置在 `%LOCALAPPDATA%\basalt-manager`，引擎文件散放在 `Basalt` 根目录）不会自动迁移：若希望该 `models` 文件夹继续作为模型目录，请在向导中把根目录指向 `%LOCALAPPDATA%\Basalt`，并重新安装引擎（根目录中的旧文件随后可删除）；或者自行把模型复制到新根目录的 `<root>\models`。不再需要的 `%LOCALAPPDATA%\basalt-manager` 请手动删除。Linux 路径未变。
## 更新

* **引擎**——«主页»标签页：检查适配您显卡的分支 Release、磁盘上的版本列表、
  安装新版本、回滚、清理旧归档。切换版本时模型和设置不受影响。
* **面板**——«设置»→«更新»：检查 GitHub Release，面板下载适配其系统和架构的
  文件并自我更新；新版本在下次启动时应用。可启用/禁用自动更新。

## 故障排除

* **端口被占用。** 如果 8090 被另一个管理器实例占用——打开运行中的面板。如果
  被其他程序占用——请选择自己的端口：`--port 8095`。
* **没有独立窗口（Linux）。** 如果系统 GTK/WebKit 库缺失或没有显示——面板自动
  在浏览器中运行。这对服务器和最小环境是正常的。
* **未找到 WebView2（Windows）。** 面板会在注册表中检查运行时并在缺失时提示：
  安装 WebView2 Runtime（Edge 会安装它，或单独的 Microsoft 包）。在此之前面板
  在浏览器中运行。
* **AppImage 无法挂载。** 用 `APPIMAGE_EXTRACT_AND_RUN=1` 运行（见上文）。
* **模型无法启动 / «损坏»。** 面板比对已下载包的大小和 `BASALTMF` 头；不匹配
  时提议重新下载。可以用«模型»标签页上的«检查»按钮检查完整性。
* **更换显卡后引擎无法启动。** 文件夹中保存的是其他架构的构建——安装适配您
  显卡的引擎（面板中的按钮）。
* **日志。** «日志»标签页——服务器请求（状态目录中的 `server.log` 文件，带轮换）；
  面板自身的输出进入控制台（stdout/stderr）。

## 从源码构建

简要（完整指南——[docs/РУКОВОДСТВО-РАЗРАБОТЧИКА.md](docs/РУКОВОДСТВО-РАЗРАБОТЧИКА.md)）：

```bash
cd rust
cargo build --release -j 2                          # Linux: target/release/basalt-manager-panel
cargo build --release -j 2 --target x86_64-pc-windows-gnu   # Windows（交叉，需要 mingw）
cargo test --release -j 2                           # 单元测试
bash tests/run_all.sh                               # 测试电池
```

构建套件：`tools/build-appimage-rust.sh`（AppImage）、
`tools/build-tarball-rust.sh`（tar.gz）、`tools/build-installer-windows.sh`
（Windows 安装程序 + 便携版 + zip，在 Wine 下交叉构建）。

## 测试

```bash
bash tests/run_all.sh
```

测试电池启动沙箱目录和端口（8091+），绝不触碰实时管理器的设置或模型：面板
HTTP 契约与 7 种语言的页面（`rusttest`）、生命周期、带续传的下载器、客户端配置、安装/卸载、
托盘、更新。手动窗口测试——`tests/rustwindtest.py`（打开真实窗口）。

## 许可证

管理器代码为 MIT（见 [LICENSE](LICENSE)）。Basalt 引擎和模型按其作者条款和
许可证分发。版权通告见 [NOTICES.md](NOTICES.md)。

## 帮助与链接

**文档：**

- 用户指南：[English](docs/USER_GUIDE.md) · [Русский](docs/РУКОВОДСТВО-ПОЛЬЗОВАТЕЛЯ.md)
- 安装：[English](docs/INSTALL.md)（上方[安装](#安装)一节）
- 终端 `basalt`：[English](docs/TERMINAL_GUIDE.md) · [Русский](docs/РУКОВОДСТВО-ТЕРМИНАЛА.md)
- 开发者：[English](docs/DEVELOPER_GUIDE.md) · [Русский](docs/РУКОВОДСТВО-РАЗРАБОТЧИКА.md)
- [全部文档](docs) · [更新日志](CHANGELOG.md) ·
  [提交问题](https://github.com/MoonHunterVIP/basalt-manager/issues/new/choose)

**引擎：**

- 引擎分支：[Basalt-Ampere](https://github.com/dunkman/Basalt-Ampere) ·
  [Basalt-Ada](https://github.com/KurrynDev13/Basalt-Ada) ·
  [basalt](https://github.com/jesdga95/basalt)
- 引擎上游：[basaltllm.com](https://basaltllm.com)
- 错误与建议——见 [issues](https://github.com/MoonHunterVIP/basalt-manager/issues)