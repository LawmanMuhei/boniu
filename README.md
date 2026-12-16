# 波妞摸鱼 · Windows 抖音小窗

<img align="right" src="assets/boniu-moyu-icon-128.png" width="80" height="80" alt="波妞摸鱼图标">

波妞摸鱼是一款开源的 Windows 抖音桌面小窗。把短视频放在屏幕一角，开启直播自动横屏，进入直播间时窗口就会横向展开。想暂时收起小窗，还可以开启贴边隐藏。

按 **`Ctrl + Alt + D`**（老板键）隐藏窗口并静音、暂停视频。再按一次唤回窗口，程序只会尝试续播隐藏前正在播放的那条视频。

## 下载与运行

支持 **Windows 10 和 Windows 11**。按系统位数下载一个 EXE，双击即可运行。

本页介绍 **v2.0.2** 的源码功能。下表链接随 [GitHub 最新正式版](https://github.com/LawmanMuhei/boniu/releases/latest) 更新，下载前可在发布页确认版本号。

| Windows 系统 | 下载程序 | 校验文件 |
| --- | --- | --- |
| 64 位（x64） | [BoniuMoyu.exe](https://github.com/LawmanMuhei/boniu/releases/latest/download/BoniuMoyu.exe) | [SHA-256](https://github.com/LawmanMuhei/boniu/releases/latest/download/BoniuMoyu.exe.sha256) |
| 32 位（x86） | [BoniuMoyu-x86.exe](https://github.com/LawmanMuhei/boniu/releases/latest/download/BoniuMoyu-x86.exe) | [SHA-256](https://github.com/LawmanMuhei/boniu/releases/latest/download/BoniuMoyu-x86.exe.sha256) |

程序使用 Rust 和 Win32 构建，通过 Microsoft Edge WebView2 显示抖音网页。若启动时提示缺少运行时，请安装 [微软 WebView2 Evergreen Runtime](https://developer.microsoft.com/zh-cn/microsoft-edge/webview2/#download) 后重新打开程序。

<details>
<summary>如何校验下载的文件？</summary>

Windows 可能将未签名的程序显示为“未知发布者”。在下载目录打开 PowerShell，运行与所下载版本对应的命令，将结果中的 `Hash` 与对应校验文件里的 SHA-256 值进行比对。

```powershell
Get-FileHash .\BoniuMoyu.exe -Algorithm SHA256
Get-FileHash .\BoniuMoyu-x86.exe -Algorithm SHA256
```

</details>

## 快速上手

1. **移动和缩放**　拖动顶部工具栏的空白处移动窗口，拖动边框调整大小。窗口默认置顶，点击图钉即可取消置顶。
2. **让窗口一直显示**　首次使用时，鼠标移出窗口会触发自动隐藏。想边打字边看视频，点击齿轮，在「设置 → 窗口」关闭「鼠标移出自动隐藏」。
3. **找回窗口**　按 `Ctrl + Alt + D`，或再次双击同一个 EXE。启用「托盘恢复入口」后，也可以双击托盘图标。点击窗口右上角的关闭按钮会退出程序。

| 默认快捷键 | 操作 |
| --- | --- |
| `Ctrl + Alt + D` | 隐藏或显示窗口 |
| `Ctrl + Alt + B` | 隐藏或显示顶部工具栏 |
| `Ctrl + Alt + M` | 静音或恢复声音 |
| `Ctrl + Alt + F` | 切换清爽模式 |
| `Ctrl + Alt + S` | 切换迷你小窗 |

在「设置 → 快捷键」中点击对应操作，再按下新组合键。按 `Esc` 取消录入，按 `Del` 禁用。程序会提示重复、已被占用或系统保留的组合键。

显示窗口的快捷键不可用时，程序会自动启用托盘入口，并暂停鼠标移出隐藏。右击托盘图标，选择「恢复工具栏并打开设置」即可重新分配快捷键。

## v2.0.2 有哪些改进

- **微调隐藏延迟**　在「设置 → 窗口」中，用 `−` 和 `+` 每次调整 50 毫秒，范围为 50～3000 毫秒。默认值为 100 毫秒，也可以直接选 0.1、0.3 或 0.5 秒。
- **找回窗口位置**　普通窗口、迷你小窗和直播横屏分别记住位置、大小和屏幕缩放比例。点击「设置 → 窗口 → 恢复窗口位置」，或右击托盘图标选择「恢复窗口位置」，即可将窗口移回主屏幕中央。
- **减少后台占用**　隐藏约 10 秒后，程序会尝试挂起网页。若网页仍在运行，隐藏约 60 秒后会请求 WebView2 降低内存占用。恢复时会检查视频源，避免误播隐藏期间换上的新视频。
- **恢复异常页面**　遇到临时网络故障，程序会依次等待 2、5、12 秒重试，检测到重新联网时也会尝试加载。持续白屏或 WebView2 进程异常退出时，程序会尝试恢复页面。仍然加载失败时，可点击工具栏的刷新按钮。
- **自动恢复设置**　设置文件损坏时，程序会保留原文件，优先读取上次有效的设置，再尝试升级前的备份。
- **查看更新进度**　「设置 → 数据」会显示下载进度。遇到临时网络错误时，更新程序会自动重试一次。

## 调整小窗和播放方式

将鼠标停在工具栏按钮上，可以查看按钮用途和已启用的快捷键。点击齿轮打开深色设置面板，点击返回按钮回到视频。

### 隐藏与贴边

在「设置 → 窗口」选择适合自己的隐藏方式。

- **鼠标移出自动隐藏**　鼠标离开窗口边缘的缓冲区后开始计时。按住鼠标按键或拖动窗口时，程序会重置计时。
- **贴边自动隐藏**　开启后，把普通窗口或直播横屏窗口拖到屏幕左侧或右侧，松手收起。将鼠标移到原窗口所在的那段边缘，稍停即可唤回。移开鼠标会再次收起，拖离边缘即可解除贴边。跨屏移动时，鼠标在两块屏幕的交界处需要多停留片刻才会唤回。
- **失去焦点时隐藏**　开启后，切换到其他应用时自动隐藏窗口。Windows 锁屏、本地或远程会话断开时，程序也会隐藏窗口。

窗口靠近屏幕左右边缘时会自动贴齐。开启贴边自动隐藏后，鼠标移出选项会变灰。关闭贴边模式后，程序会恢复先前的鼠标移出设置。

### 迷你小窗、直播和清爽模式

- **迷你小窗**　首次切换时，窗口以 340 × 600 的默认大小停靠在当前屏幕右下角，可自由移动和缩放。迷你模式优先于直播自动横屏，使用期间会暂停贴边收起。
- **直播自动横屏**　在「设置 → 窗口」开启后，进入直播间或打开推荐页的直播弹层时自动横屏，退出直播后恢复普通窗口。拖动期间会等到松手再切换。直播布局会收起主播栏、礼物栏和聊天区，给画面留出更多空间。
- **清爽模式**　保留抖音原生播放器布局，减少页面装饰。也可以在「设置 → 页面」单独隐藏左侧导航栏、顶部搜索栏或右侧互动区。登录、搜索和查看评论时，程序会调整样式，给操作面板留出空间。

如果清爽模式下的播放器布局异常，程序会逐步减少样式调整，必要时恢复标准布局。可在「设置 → 页面」点击「重新应用页面样式」重试。

## 升级与本地数据

**应用内更新**　程序启动时自动检查 GitHub Releases。打开「设置 → 数据」可查看当前版本和架构，手动检查更新，或在发现新版后点击「下载并安装」。更新时请确保 EXE 所在目录可写。

安装前，程序会校验 SHA-256、架构和版本，并备份旧程序和设置。若新版启动检查失败，更新助手会尝试恢复旧程序和设置。

**从 1.x 迁移**　先退出旧版，再运行 2.x。首次使用需要重新登录抖音并设置偏好。旧版数据保存在 `%LOCALAPPDATA%\MiniViewWebView2`。

<details>
<summary>查看数据位置、恢复默认设置或清除登录</summary>

点击「设置 → 数据 → 打开本地数据目录」可进入 `%LOCALAPPDATA%\BoniuNative`。

| 文件或目录 | 内容 |
| --- | --- |
| `UserData\` | 抖音登录状态和网页缓存 |
| `settings.json` | 窗口、快捷键和页面偏好 |
| `settings.last-good.json` | 最近一次有效的设置副本 |
| `Backups\` | 最近三份升级前的设置备份 |
| `Updates\` | 更新助手 |
| `logs\update-install.log` | 更新安装日志 |

「恢复程序默认设置」会重置窗口、快捷键和页面偏好，保留抖音登录状态。「清除登录和网页缓存」需要二次确认，完成后需重新登录。

</details>

程序只允许通过 HTTPS 打开 `douyin.com` 及其子域名下的页面。隐藏窗口后程序仍在运行，任务管理器、系统管理工具、录屏或审计软件仍可能记录程序活动。

## 构建与测试

<details>
<summary>从源码构建 x64 和 x86 程序</summary>

源码位于 [rust/](rust/)，版本号取自 [Cargo.toml](rust/Cargo.toml)。准备 Rust MSVC 工具链、MSVC 链接器和 Windows SDK，按需安装 `x86_64-pc-windows-msvc` 和 `i686-pc-windows-msvc` 目标。在项目根目录使用 PowerShell 7 运行以下命令。

```powershell
.\rust\build.ps1 -Platform x64
.\rust\build.ps1 -Platform x86
```

本地程序分别输出到 `artifacts\native\x64\boniu-native.exe` 和 `artifacts\native\x86\boniu-native.exe`。

窗口和设置见 [window.rs](rust/src/window.rs) 和 [window/](rust/src/window/)，网页适配见 [browser.rs](rust/src/browser.rs) 和 [page.js](rust/src/page.js)，更新逻辑见 [update.rs](rust/src/update.rs) 和 [update/](rust/src/update/)。应用图标使用 [SVG 源文件](assets/boniu-moyu-icon.svg) 和 [多尺寸 ICO](assets/boniu-moyu.ico)。历史资料见 [docs/](docs/)。

</details>

<details>
<summary>检查版本、运行回归测试和本地视频性能测试</summary>

```powershell
.\scripts\check-version.ps1
.\scripts\test.ps1 -Platform x64
.\scripts\test.ps1 -Platform x86
```

`check-version.ps1` 核对版本信息。`test.ps1` 运行 Rust 单元测试，并在隔离数据目录中用本地测试页验证直播横竖屏切换。测试期间会短暂显示窗口。

测量视频播放和窗口显隐性能时，先构建同一架构的测试程序，再将示例路径替换为本机的短 MP4 文件，建议小于 750 KiB。

```powershell
.\rust\build.ps1 -Platform x64 -Benchmark
.\rust\bench\compare.ps1 -Platform x64 -Video 'D:\video\sample.mp4'
```

可在第二条命令后加 `-PlaybackSeconds 1800` 采样 30 分钟。报告写入 `artifacts\native\run-<架构>-<随机标识>\report.json`，包含首帧、丢帧、显隐耗时、播放和挂起时的 CPU 与内存数据。进程组包含 WebView2，CPU 按整机逻辑核数归一化，内存取进程专用字节数，单位为 MiB。

真实抖音播放、直播互动、多显示器切换、系统锁屏、托盘操作和更新安装需另行实机验证。

</details>

<details>
<summary>生成分发文件与本地发布包</summary>

```powershell
.\scripts\build.ps1 -Platform x64
.\scripts\build.ps1 -Platform x86
```

构建产物为 `dist\波妞摸鱼.exe` 和 `dist\波妞摸鱼-x86.exe`。签名可通过环境变量 `BONIU_SIGN_PFX` 和 `BONIU_SIGN_PASSWORD` 配置，也可用 `BONIU_SIGN_THUMBPRINT` 指定证书。传入 `-RequireSigning` 可要求构建产物必须通过签名验证。

以下命令使用 `-WhatIf` 在本地生成两个架构的发布附件，跳过 GitHub 上传。

```powershell
.\scripts\publish.ps1 -Version 2.0.2 -Notes '更新说明' -WhatIf
```

发布附件共四个，分别为 `BoniuMoyu.exe`、`BoniuMoyu-x86.exe` 及各自的 `.sha256` 校验文件，均位于 `dist\`。

</details>

## 免责声明

- 本项目由独立开发者维护，与抖音及其运营方无关联。抖音及相关商标、网页内容和服务归相应权利人所有。
- 请遵守适用法律法规、抖音平台规则，以及所在单位或组织的设备和网络使用规定，并自行合理安排使用时间。用户应对自己的账号操作、观看内容及使用行为负责。
- 抖音网页、平台规则和 WebView2 运行时的变化可能影响登录、播放、页面适配及自动更新。软件的可用性、兼容性和持续维护均无法保证。请妥善保管账号信息，并在重要操作前备份本地数据。
- 隐藏功能仅影响桌面窗口的显示。程序进程和网络活动仍可能被任务管理器、系统管理工具、录屏或审计软件记录。请根据实际使用环境评估隐私需求。
- 本软件按“现状”提供。在适用法律允许的范围内，作者和贡献者不提供任何明示或默示担保，也不对使用本软件引起的损失承担责任。具体担保与责任条款以 [MIT 许可证](LICENSE) 为准。

## 开源许可

本项目采用 [MIT 许可证](LICENSE)。波妞摸鱼由独立开发者维护，与抖音官方无关联。抖音商标、网页内容和服务归相应权利人所有。
