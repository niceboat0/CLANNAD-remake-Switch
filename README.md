<p align="center">
  <img src="assets/branding/app-icon.png" width="96" height="96" alt="CLANNAD 重制版应用图标">
</p>

<h1 align="center"><img src="assets/branding/clannad-wordmark.png" width="188" alt="CLANNAD" align="middle"> 重制版</h1>

<p align="center"><strong>学园篇 · After Story</strong><br>从樱花坡道上的相遇开始</p>

<p align="center">
  <a href="#switch-版">Switch 版</a>　·　<a href="#开始游玩">开始游玩</a>　·　<a href="#阅读与鉴赏">阅读与鉴赏</a>　·　<a href="#游戏美术">游戏美术</a>　·　<a href="#高清素材">4× 高清素材</a>　·　<a href="#从源码构建">从源码构建</a>
</p>

《CLANNAD》是一部从校园延伸到家庭的视觉小说。本项目用 Rust 重写剧情引擎和游戏界面，以重绘的背景、立绘和事件 CG 呈现原作的故事、选择与配音。**运行 Remake 必须依赖《CLANNAD》原版游戏。**

## Switch 版

本仓库的 `switch_platform` 分支是 **Nintendo Switch 移植版**，采用 slim 架构：安装包（NSP / NRO）不含游戏素材，需另行准备完整数据包放到 SD 卡 `switch/clannad-remake/data/`，NSP 与 NRO 共用同一份数据。

- **NSP**：用 DBI 安装，标题 ID `01004C414E4E0000`，建议 emuMMC + 90DNS；安装即覆盖旧版，存档保留。
- **NRO**：免安装，放到 `sdmc:/switch/clannad-remake.nro`，按住 R 点任意正版游戏进 hbmenu 启动（勿从相册进，内存不够）。
- 构建、打包与排障见 [switch/NSP-BUILD.md](switch/NSP-BUILD.md)。

预编译安装包与完整数据包将通过本仓库的 **GitHub Release** 提供。下文「开始游玩」等桌面 / 移动版说明来自上游 [MuRongxin/CLANNAD-remake](https://github.com/MuRongxin/CLANNAD-remake)，不适用于 Switch。

## 开始游玩

先准备好《CLANNAD》原版游戏。重制版从你的原版游戏目录读取必要的游戏资源。4× 高清美术包可按需安装。

在[游戏发行页][game-release]下载自己平台的全部 7z 分卷，放在同一文件夹，用 7-Zip 打开 `.7z.001` 并解压。如果已拿到完整的游戏包，直接按下表操作。

| 平台 | 安装与启动 |
| --- | --- |
| Linux x86_64 | 完整解压 `.tar.gz`，保留目录结构，在解压目录运行 `./clannad-remake`。片头音轨读取工具已随包提供。若提示没有执行权限，运行 `chmod +x clannad-remake tools/ffmpeg`。[Linux 使用说明](packaging/linux/README.txt) |
| Windows 10 / 11 x64 | 完整解压 ZIP，保留文件夹结构，双击 `clannad-remake.exe`。[Windows 使用说明][windows-guide] |
| Android 7.0 及以上 · ARM64 | 在手机上打开 APK，按系统提示安装。 |
| iPadOS 15 及以上 · ARM64 | 下载同一版本的未签名 IPA 和全部 iPad 资源分卷。自行签名安装 IPA，用 7-Zip 打开以 `ios-arm64-resources.7z.001` 结尾的第一卷，解压出 `standard.pak`。 |
| macOS | 可从源码构建。见[从源码构建](#从源码构建)。 |

如需校验下载，`SHA256SUMS.txt` 对应分卷和 iPad 的 IPA，`ORIGINAL-SHA256SUMS.txt` 对应还原后的完整游戏包及 iPad 的 `standard.pak`。

### 首次启动

如果通过 Steam 安装，可在电脑的 Steam 库中右键《CLANNAD》，选择「管理」→「浏览本地文件」，打开的就是原版安装目录。

- **Linux / Windows**　启动重制版，在标题画面的引导中点击「选择文件夹」，指定原版游戏的位置。也可以直接输入或粘贴原版目录路径，再点「检查目录」。
- **Android**　把电脑上的整个原版游戏文件夹复制到手机上容易找到的位置，例如内部存储的 `Documents/CLANNAD`。启动重制版，点击「选择文件夹」，在系统文件选择器中选中刚复制的游戏目录，并允许访问。
- **iPad**　用「文件」App 把 `standard.pak` 和整个原版游戏目录（内含 `bgm`、`koe`、`wav`、`mov`）放进「我的 iPad / CLANNAD」。启动后按应用提示完成核验。

选中目录后，游戏会自动查找所需资源。核验通过即进入游戏，下次启动会记住这个位置（iPad 上固定读取「我的 iPad / CLANNAD」，不保存其他位置）。若提示缺少资源，请确认原版游戏文件夹完整。

默认直接读取原版目录。想把资源复制到重制版，可以在选择目录前勾选「游戏资源加速」。进入游戏后会在后台复制所需资源，期间可以正常游玩。磁盘空间有限时，保持默认即可。

## 阅读与鉴赏

**第一次游玩，选 New Game。** 学园篇从雪原序章开始，你在对话中做出的选择会改变之后遇见的人和经历的故事。想直接进入后日谈，可以选择 **Extras → After Story**。下次启动时，从 **Load** 恢复手动或快速存档。

| 在哪里 | 可以做什么 |
| --- | --- |
| **Config → 文本与字体** | 在简体中文、日文和中日双语之间切换，分别调整两种语言的字号。[文字与声音设置](docs/settings.md) |
| **Config → 系统 → 手柄** | 用方向键或左摇杆导航，右摇杆滚动。可重新分配按键、调整摇杆死区和滚动速度，随时切回键鼠。 |
| **阅读工具条 → 历史** | 找回刚刚读过的台词，重听那句配音，或从该句继续阅读。 |
| **Timeline** | 从标题页打开剧情时间线，在一张图上查看两篇的 6,700 个场景和 310 处选择。单击看详情，双击从节点游玩。 |
| **Extras → 音乐鉴赏 / CG 鉴赏** | 重听配乐，查看同一场景的不同 CG。Extras 也收录制作人员与本地成就。 |

<details>
<summary><strong>常用操作与存档位置</strong></summary>

| 桌面操作 | 默认按键 |
| --- | --- |
| 补全当前台词 / 推进下一句 | 单击或 Enter |
| 选择分支 | ↑ / ↓ 选中后按 Enter，或单击选项 |
| 回退一句 | ← 或 Backspace |
| 快速存档 / 快速读档 | F5 / F9 |
| 打开菜单 / 返回 | 右键或 Esc |
| 隐藏 / 显示对话框 | H 或空格 |
| 切换全屏 | F11 |

Android 可轻点台词推进，点选分支，用系统返回键打开菜单或返回上一级。在时间线上，单指拖动浏览，双指缩放。

桌面版在正常阅读时返回标题或关闭窗口，会写入快速存档。各平台的存档位置如下。

- **Linux** 默认使用 `~/.local/share/clannad-remake/saves`。设置了 `XDG_DATA_HOME` 时，存档位于该目录下的 `clannad-remake/saves`。
- **Windows** 使用 `%LOCALAPPDATA%\springhill\clannad-remake\data\saves`。
- **macOS** 使用 `~/Library/Application Support/org.springhill.clannad-remake/saves`。
- **Android** 使用应用私有目录。用同一签名的 APK 覆盖安装可保留进度。

</details>

## 游戏美术

各平台默认使用「重绘」。要看原画，在标题菜单打开 **Config → 显示与画面 → 游戏美术**，选择「原版」。阅读中也可以从底部工具条进入「设置」，切换后从当前台词继续。两种模式共用存档。

「原版」从玩家的原版游戏目录读取背景、立绘和事件 CG。游戏界面沿用 16:9 布局，4:3 原画完整居中显示，两侧留黑。开启「游戏资源加速」后，美术仍从原版目录按需读取，请保留其中的 `g00` 文件夹。

Android 会沿用首次启动时授予的目录访问权限。如果移动了文件夹或授权失效，再次选择「原版」，按系统提示选中完整的原版游戏目录并允许访问。

### 高清素材

4× 高清扩展包用于「重绘」模式。扩展包分为 **11 个独立 ZIP**，可按需下载或全部安装。[高清美术扩展包发行页][hd-release]

**Linux 开发版**可在 **Config → 显示与画面 → 高清素材** 打开开关或点「选择资源包」。按提示一次选中一个或多个高清 ZIP，游戏会自动校验、解压并启用。默认保存到 `~/.local/share/clannad-remake/assets/art-upscaled/imported/`，导入后无需保留 ZIP。

- 点击「补充资源包」可查看缺图涉及的章节和场景，再追加对应的 ZIP。
- 支持混选兼容的 2× 和 4× 包。2× 素材齐全后，可点「升级至 4×」分批升级。游戏逐图优先使用有效的 4×，缺失或损坏时依次尝试 2× 和标准图。补包不会降低已有画质。

**桌面版手动安装**仍可使用。把已发布的 4× 高清 ZIP 逐个解压到下表的目录，合并同名文件夹。如果 `assets/` 不存在，先创建这个文件夹。完成后应能在该目录中找到 `art-upscaled/4x/manifest.json`。

| 运行方式 | 高清 ZIP 的解压位置 |
| --- | --- |
| Linux / Windows 便携包 | 可执行文件同级的 `assets/` |
| macOS 本地打包的应用 | 在 Finder 对 `CLANNAD.app` 选择「显示包内容」，进入 `Contents/MacOS/`，创建或打开 `assets/` |
| 桌面源码开发版 | 仓库根目录的 `assets/` |

手动安装并重启游戏后，在 **Config → 显示与画面 → 高清素材** 中切换。个别高清图缺失或过期时，该图会使用标准版。

Android 在同一设置页点击「选择资源包」，通过系统文件选择器一次选择一个或多个同版本 ZIP。导入成功后立即启用，重新启动游戏会恢复访问。无需解压或复制整包，请保留选中的原 ZIP；文件无法访问、单图缺失、损坏或过期时使用标准素材。已导入后显示高清开关与资源状态；缺少分包或素材过期时显示「资源不完整」，可用「补充资源包」保留原选择并追加同版本分包。资源齐全时使用「更换资源包」重新选择。[美术素材目录](assets/art/README.md)

## 从源码构建

平台源码分支：[Linux（main）][linux] · [Windows][windows] · [Android][android] · [macOS][macos]。

以下命令都在含有完整 `assets/` 的仓库根目录执行。共用依赖为 **Rust 1.94+、Node.js 18+、Python 3 和 FFmpeg**（含 `ffprobe`）。Node.js 生成时间线布局，FFmpeg 转换游戏内影片。Linux、Windows 和 macOS 还需安装 CMake 来编译 SDL3。展开对应平台查看命令。

<details>
<summary><strong>Linux</strong> · 日常开发与便携包</summary>

Ubuntu 的构建环境使用 `libasound2-dev`、`libxkbcommon-dev` 和 `libwayland-dev`。启动开发版：

```bash
git switch main
bash tools/build.sh build --locked
./launch.sh
```

可传入 `--wayland`、`--x11` 选择窗口后端，或用 `./launch.sh --timeline` 直接打开时间线。生成发行包：

```bash
bash tools/build.sh build --release --locked
python3 tools/package.py --profile release
```

开发目录已有的 `assets/audio/` 音频优先使用。也可用 `./launch.sh --original-audio "/path/to/CLANNAD"` 指定原版目录。

</details>

<details>
<summary><strong>Windows</strong> · x64 开发版与便携 ZIP</summary>

安装 Rust x64 MSVC 工具链、Visual Studio「使用 C++ 的桌面开发」工作负载及 Windows SDK。在 PowerShell 中运行：

```powershell
git switch windows_platform
cargo run --locked --bin clannad-remake
```

校验 EXE 配套的标准资源，并生成 `dist/clannad-remake-windows-x64.zip`：

```powershell
cargo run --locked --bin clannad-remake -- --verify-resources
python tools/package.py --target x86_64-pc-windows-msvc
```

[Windows 发布者签名说明][windows-signing]

</details>

<details>
<summary><strong>Android</strong> · arm64 离线 APK</summary>

在 x86_64 Linux 上准备 JDK 17、Android SDK Platform 35、Build Tools 35.0.0、NDK r27 或更高版本、`cwebp` 和 Python 的 Pillow。构建脚本默认读取 `~/android-sdk`，也可用 `ANDROID_HOME` 和 `ANDROID_NDK_HOME` 指定路径。

```bash
git switch android_platform
rustup target add aarch64-linux-android
python3 packaging/android/build.py --debug-key
```

构建完成后，脚本会打印 APK 路径。连接设备后，用 `adb install -r "APK路径"` 安装，将引号里的内容换成实际路径。覆盖安装并保留存档需要与已安装版本使用同一签名。使用发布者签名时，运行 `python3 packaging/android/build.py --release-key`，可用 `--signing-config` 指定签名配置文件。[APK 构建脚本][android-build]

</details>

<details>
<summary><strong>macOS</strong> · 原生构建与应用打包</summary>

在 Mac 上准备 Xcode 命令行工具和上述共用依赖，然后运行：

```bash
git switch macos_platform
cargo build --release --locked
python3 tools/package.py --profile release
```

生成的 ZIP 和包含 `CLANNAD.app` 的目录位于 `dist/` 下。[macOS 打包脚本][macos-package]

</details>

## 重制版的画面与系统设计

重绘保留了原作的取景和人物神态。初遇渚的坡道上，晨光穿过粉白的樱花，路面上的树影泛着蓝紫色。

- **对白与原声**　中日双语对白上下排在同一个对话框里。你可以把更熟悉的语言放在下方作为主文本，分别调整两种文字的字号。想再听一遍某句对白时，点开历史记录，就能重听那一句的原作配音。
- **分支与回溯**　两条路线汇入同一段剧情时，时间线上只画一个场景，却会分别记住你从哪条路来到这里。回到先前的选择，试试另一个回答，原先走过的路线仍会留在图上。
- **标题与收藏**　故事里收集到的光玉会在标题画面的树下逐颗亮起。音乐室可以只列出旅途中听过的曲子，CG 鉴赏也会记住同一场景中你看过的不同画面。

[game-release]: https://github.com/MuRongxin/CLANNAD-remake/releases
[hd-release]: https://github.com/MuRongxin/CLANNAD-remake/releases/tag/art-4x-20261126
[linux]: https://github.com/MuRongxin/CLANNAD-remake/tree/main
[windows]: https://github.com/MuRongxin/CLANNAD-remake/tree/windows_platform
[android]: https://github.com/MuRongxin/CLANNAD-remake/tree/android_platform
[macos]: https://github.com/MuRongxin/CLANNAD-remake/tree/macos_platform
[windows-guide]: https://github.com/MuRongxin/CLANNAD-remake/blob/windows_platform/docs/windows.md
[windows-signing]: https://github.com/MuRongxin/CLANNAD-remake/blob/windows_platform/docs/windows-signing.md
[android-build]: https://github.com/MuRongxin/CLANNAD-remake/blob/android_platform/packaging/android/build.py
[macos-package]: https://github.com/MuRongxin/CLANNAD-remake/blob/macos_platform/tools/package.py

## 贡献者与致谢

- **makabaka11（Retr0）** 将游戏移植到 iPad，完善了原版目录识别、启动时的资源检查和提示，并把 iPadOS 包纳入统一发布。[iPad 移植](https://github.com/MuRongxin/CLANNAD-remake/pull/1) · [资源引导](https://github.com/MuRongxin/CLANNAD-remake/pull/2) · [启动检查](https://github.com/MuRongxin/CLANNAD-remake/pull/4) · [发布流程](https://github.com/MuRongxin/CLANNAD-remake/pull/5)
- **niceboat0** 提交了 Nintendo Switch 移植，支持手柄操作与主机存档。其中署名 **GTA5-NX** 的提交优化了启动时的资源读取和标题淡入。[Switch 移植](https://github.com/MuRongxin/CLANNAD-remake/pull/3)
- **AlbireoSaya** 完善了 Apple Silicon Mac 的原生构建、应用打包和首次启动时的原版目录选择，并修复了启动和片尾音轨转换问题。[macOS 适配](https://github.com/MuRongxin/CLANNAD-remake/pull/7)

感谢下载后继续做种的玩家，让更多人能通过 P2P 获取游戏和高清美术扩展包。

欢迎提交修复和改进。目标分支、验证命令与 PR 说明见[贡献指南](CONTRIBUTING.md)。

## 免责声明

本项目是玩家制作的《CLANNAD》非官方重制作品。原作的角色、剧本、美术、配音、音乐及标识的相关权利归各自权利人所有。请支持正版《CLANNAD》。

转载、改编或再分发本仓库及发行包中的第三方素材时，请遵守各项素材的许可条款，并在需要时向相应权利人取得授权。
