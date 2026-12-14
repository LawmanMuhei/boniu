# 波妞摸鱼：Windows 抖音摸鱼小窗口

波妞摸鱼是一款开源、轻量的 Windows 抖音桌面小窗工具。它基于 Rust、Win32 和 Microsoft Edge WebView2，支持窗口置顶、老板键快速隐藏、鼠标移出自动隐藏、贴边自动隐藏、清爽模式、迷你小窗、直播横屏、登录状态保存，以及 x64 / x86 Windows。

波妞摸鱼 2.0.1 提供单个 EXE，双击即可运行。抖音网页由系统 WebView2 Runtime 渲染。

## 下载

> [!IMPORTANT]
> **本程序仅支持 Windows 10 / Windows 11。**

- [GitHub Releases 下载页面](https://github.com/LawmanMuhei/boniu/releases/latest)
- 64 位 Windows（x64）请下载 `BoniuMoyu.exe`。
- 32 位 Windows（x86）请下载 `BoniuMoyu-x86.exe`。

手动下载与应用内更新共用这两个文件。v2.0.0 用户可在「设置 → 数据」中检查并安装更新。

每个 EXE 都提供配套 `.sha256` 文件，可用于校验下载完整性。程序暂未配置商业代码签名证书，因此 Windows 可能显示“未知发布者”。

**从 1.x 升级**时，请先退出旧版再手动启动 2.0，避免两版同时占用相同的快捷键。2.0 使用独立的数据目录 `%LOCALAPPDATA%\BoniuNative`，首次使用需要重新登录抖音并设置偏好。1.x 的数据保留在 `%LOCALAPPDATA%\MiniViewWebView2`。

## 功能

- 只允许 HTTPS 抖音域名导航，登录数据保存在 `%LOCALAPPDATA%\BoniuNative\UserData`，偏好设置保存在 `%LOCALAPPDATA%\BoniuNative\settings.json`。
- 默认 `Ctrl + Alt + D` 隐藏/显示程序。隐藏后可按同一快捷键、双击托盘图标或重新打开程序恢复窗口。
- 鼠标离开窗口缓冲区并达到设置的延迟后，先立即隐藏，再在后台静音并暂停视频。按住或拖动鼠标期间不会触发移出隐藏。
- 设置中可以关闭鼠标移出隐藏，或选择 0.1、0.3、0.5 秒延迟。显示快捷键不可用时，鼠标移出隐藏暂停生效。
- 开启「贴边自动隐藏」后，将普通窗口或直播横屏窗口拖到屏幕左边缘或右边缘，松开鼠标即可收起。将鼠标移回原窗口所在的那段边缘即可唤醒，移开后再次收起。拖离边缘即可解除贴边。关闭贴边自动隐藏后，程序会还原先前的鼠标移出隐藏设置。
- 拖动窗口靠近屏幕左右边缘时会自动贴齐。向屏幕内反向拖动时，窗口立即跟随鼠标。
- 可选择切换到其他程序时自动隐藏。Windows 锁屏、断开本地或远程会话时隐藏窗口。
- 设置中可开启托盘恢复入口。显示快捷键被禁用或发生冲突时，程序会自动启用托盘入口。右击托盘图标可以恢复工具栏并打开设置。
- 隐藏约 10 秒后尝试挂起 WebView，运行时拒绝时稍后重试，恢复时唤醒。
- 默认 `Ctrl + Alt + B` 隐藏/恢复顶部工具栏。
- 默认 `Ctrl + Alt + M` 静音/恢复声音。
- 默认 `Ctrl + Alt + F` 进入/退出清爽模式，只隐藏页面装饰并保留抖音原生播放器布局。
- 默认 `Ctrl + Alt + S` 进入/退出迷你小窗。首次进入时窗口默认缩到 340×600 并停靠当前屏幕右下角，可自由拖动和缩放。
- 清爽布局健康检查异常时回退标准布局并显示提示，可在「设置 → 页面」中点击「重新应用页面样式」重试。
- 在「设置 → 快捷键」中可分别录入显示程序、显示工具栏、静音、清爽模式和迷你小窗的组合键。按 Del 可禁用，按 Esc 可取消录入。程序会检测重复、被占用或系统保留的组合键。
- 开启直播自动横屏后，直播页与推荐页直播弹层都会尝试切换横屏。迷你小窗优先于直播自动横屏。
- 直播时隐藏顶部主播栏、底部礼物栏、右侧聊天区，并扩展播放器。
- 普通窗口、直播横屏窗口和迷你小窗分别保存最后的位置与大小。
- 在「设置 → 数据」中可以打开本地数据目录、恢复程序默认设置，或经二次确认后清除登录和网页缓存。
- 启动时通过 `LawmanMuhei/boniu` 的 GitHub Releases 检查更新。在「设置 → 数据」中点击「下载并安装」后，程序会校验 SHA-256、架构和版本，备份设置和旧 EXE。新版启动检查失败时尝试恢复旧程序和设置。
- 2.0 数据目录下的 `Updates` 存放更新助手，`Backups` 保留最近三份更新前的设置备份，`logs\update-install.log` 记录安装结果。更新程序在当前 EXE 所在目录暂存下载文件和旧 EXE 备份。

## 系统要求

- Windows 10 / Windows 11，支持 64 位和 32 位系统。
- Microsoft Edge WebView2 Runtime。若提示缺少浏览器运行时，请安装 WebView2 Evergreen Runtime 后重新启动程序。

## 构建

### Rust 原生程序

源码位于 `rust/`，版本号取自 `rust/Cargo.toml`。请准备 Rust MSVC 工具链、MSVC 链接器和 Windows SDK。构建 x86 版本前，需要安装 `i686-pc-windows-msvc` 目标。在项目根目录使用 PowerShell 7 运行下列命令。

```powershell
.\rust\build.ps1 -Platform x64
.\rust\build.ps1 -Platform x86
```

生成的本地程序位于 `artifacts\native\x64\boniu-native.exe` 和 `artifacts\native\x86\boniu-native.exe`。

### 生成分发文件

```powershell
.\scripts\build.ps1 -Platform x64
.\scripts\build.ps1 -Platform x86
```

64 位输出为 `dist\波妞摸鱼.exe`，32 位输出为 `dist\波妞摸鱼-x86.exe`。如需签名，可设置 `BONIU_SIGN_PFX` 和 `BONIU_SIGN_PASSWORD`，或用 `BONIU_SIGN_THUMBPRINT` 指定证书存储中的证书。传入 `-RequireSigning` 可将签名设为构建成功的必要条件。

使用 `-WhatIf` 在本地构建并打包两个架构的发布文件，跳过 GitHub 上传。

```powershell
.\scripts\publish.ps1 -Version 2.0.1 -Notes '更新说明' -WhatIf
```

脚本从 `dist\` 中选取 `BoniuMoyu.exe`、`BoniuMoyu-x86.exe` 及各自的 `.sha256` 校验文件，共四个发布附件。

应用图标源文件位于 `assets\boniu-moyu-icon.svg`，构建时使用包含 16 至 256 像素尺寸的 `assets\boniu-moyu.ico`。

## 验证与维护

```powershell
.\scripts\check-version.ps1
.\scripts\test.ps1 -Platform x64
.\scripts\test.ps1 -Platform x86
```

`check-version.ps1` 核对版本信息。`test.ps1` 运行指定架构的 Rust 单元测试，并使用隔离数据目录和本地测试页验证直播窗口。测试期间会短暂显示窗口。

### 本地视频性能测试

将示例路径替换为本机短 MP4 文件的路径，建议文件小于 750 KiB。先构建同一架构的测试程序，再运行性能测试。

```powershell
.\rust\build.ps1 -Platform x64 -Benchmark
.\rust\bench\compare.ps1 -Platform x64 -Video 'D:\video\sample.mp4'
```

可在第二条命令后加 `-PlaybackSeconds 1800` 进行 30 分钟播放测试。测试只运行 Rust 程序，报告以 JSON 数组写入 `artifacts\native\run-<架构>-<随机标识>\report.json`。报告记录首帧时间、播放和挂起时的 CPU 与内存、丢帧情况，以及隐藏和恢复耗时。进程组统计包含 WebView2。CPU 占用率按整机逻辑核数归一化，内存取各进程的专用字节数，单位为 MiB。

真实抖音播放、直播互动、多显示器切换、系统锁屏、托盘操作和实际更新安装需要另行实机验证。

窗口和设置代码位于 `rust/src/window.rs` 和 `rust/src/window/`，网页适配见 `rust/src/browser.rs` 和 `rust/src/page.js`，更新逻辑见 `rust/src/update.rs` 和 `rust/src/update/`。`docs/` 保存历史资料。

## 隐私边界

该程序只让窗口从桌面和任务栏中消失，不能对系统管理员、任务管理器、远程管理、屏幕录制或进程审计隐藏。

## 开源许可

本项目采用 [MIT License](LICENSE) 开源。抖音及其商标、网页内容与服务归相应权利人所有，本项目与抖音官方无关联。
