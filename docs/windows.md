# Windows x64 试用版

这是未签名的开发版本。请使用测试资料或经过备份的副本，先在空白目录验证导入、保存和恢复。应用将笔记保存在本地 SQLite 数据库中，默认不加密。

## 开始使用

1. 需要支持 Microsoft Edge WebView2 的 64 位 Windows 10 或 Windows 11。若系统中没有 WebView2 Runtime，请从 [Microsoft 官方下载页](https://developer.microsoft.com/microsoft-edge/webview2/)获取匹配系统的 Evergreen Runtime。
2. 将整个 ZIP 解压到新文件夹。保留同目录的 `obobsang.exe`、`obobsang-cli.exe` 和 `WebView2Loader.dll`。压缩包仅带有应用自身的加载器依赖，没有捆绑浏览器运行时。
3. 启动 `obobsang.exe`。默认本地目录为 `%LOCALAPPDATA%\io.github.remedy4me.obobsang`。应用数据与解压目录分离，解压新版本前请备份工作空间。请避免启动多个进程同时操作一个工作空间。
4. 如需完全分开试用，可在解压后的目录中打开 PowerShell，用下面的命令为此次进程指定全新数据目录。关掉这个 PowerShell 窗口不会删除测试资料。

```powershell
$env:OBOBSANG_PROFILE = Join-Path $env:LOCALAPPDATA ("obobsang-trial-" + [guid]::NewGuid())
Write-Output $env:OBOBSANG_PROFILE
.\obobsang.exe
```

`SHA256SUMS` 记录包内文件摘要。可用 `Get-FileHash .\obobsang.exe -Algorithm SHA256` 核对。摘要只能协助发现文件变化。

## 验证范围

已在 Linux 上使用 Rust 和 MinGW-w64 构建 x64 桌面与命令行程序，检查 PE 架构、GUI 与控制台类型以及加载器。Wine 下的命令行测试以 Linux 导入的五套指南为样本，核对中文路径、备份、拒绝覆盖、还原、文档创建和改名、查询、数据库完整性及原样本未被编辑。

Windows 实机启动、输入法、文件关联、高分屏、媒体解码、安装与系统集成仍待实测。Linux 专用的实例转发、原版文件历史扫描、加密笔记本内存编辑、定时备份和手动更新等功能未在 Windows 上启用。部分功能在当前平台会提示不可用。不要用 Wine 的测试结果推断 Windows 桌面性能。

## 由源码构建

在 Debian 13 x86_64 上准备 Rust stable、对应目标的 MinGW-w64 GCC、binutils 和本项目的构建依赖。示例使用 POSIX 线程模型工具链。构建与打包不需要管理员权限。

```sh
rustup target add x86_64-pc-windows-gnu
export CC_x86_64_pc_windows_gnu=x86_64-w64-mingw32-gcc
export AR_x86_64_pc_windows_gnu=x86_64-w64-mingw32-ar
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc
export WINDRES=x86_64-w64-mingw32-windres
cargo build --release --locked --target x86_64-pc-windows-gnu --features server --bin obobsang --bin obobsang-cli
python3 scripts/package-windows.py "${CARGO_TARGET_DIR:-target}/x86_64-pc-windows-gnu/release" obobsang-x64.zip
```

用 `cargo run --locked --no-default-features --example api_fixture -- /absolute/path/to/guide /tmp/guide.sqlite` 生成一份测试样本。第二个参数须为新文件。用以下命令验证命令行程序。测试只对临时副本执行写操作。

```sh
python3 tests/portable_cli.py /path/to/obobsang-cli.exe /tmp/guide.sqlite --runner /path/to/wine64 --reference /path/to/linux/obobsang-cli
```

在原生 Windows 中可使用 Python 3 运行同一个脚本，传递命令行程序和样本路径，省略 `--runner` 及 `--reference`。

完整源码与许可见 [obobsang 仓库](https://github.com/remedy4me/obobsang)和包内 `LICENSE`。WebView2Loader.dll 来自 WebView2 SDK，通过锁定的 webview2-com-sys 依赖提供。Microsoft Edge WebView2 的许可与说明见 [Microsoft 文档](https://learn.microsoft.com/microsoft-edge/webview2/)。
