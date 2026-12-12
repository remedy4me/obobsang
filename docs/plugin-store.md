# 本地插件安装、更新与回退

## 在桌面使用

1. 点击左上角「插件」，输入本地目录或 ZIP 文件的绝对路径。可以用仓库中的 `examples/panel-plugin` 试用。没有联网搜索、下载或后台更新。
2. 点击「检查包」。核对插件 ID、作者署名、版本、脚本大小及 SHA-256。如果作者提供了可信摘要，可以与「ZIP SHA-256」逐字比对。摘要只用于核对内容，包里的署名由提交者填写。
3. 点击「确认安装」创建处于停用状态的副本。若直接点击「安装副本」，新目录沿用一次点击安装，ZIP 和已安装的同名插件都需要检查确认。安装、检查、启用和停用均不执行插件脚本。
4. 确认来源可信后点击「启用」。读取命令、打开设置或授权加载面板才会初始化插件。普通命令成功时可以写入该插件的私有数据，选区命令和面板有独立的授权与确认流程。详见[插件面板](plugin-panels.md)及[设置](plugin-settings.md)。
5. 更新时输入新版路径，再点「检查包」。按清单里的完整 ID 识别安装副本。查看新旧版本、作者变化、将保留的私有数据项数及即将被覆盖的回退副本，点击「确认替换并停用」。版本号相同但内容有改动也会提示。内容完全相同时不提供替换按钮。更换 ID 会创建独立安装，不能继承原数据。
6. 如新版不合适，点击插件卡片的「回退代码」，核对版本及副本摘要，再确认。替换和回退后都需要重新启用插件及加载入口。再次回退可切回刚才的版本。

**回退仅切换清单、入口脚本和已选语言文件。** 当前私有数据保持不变，执行新版本后写入的数据可能不兼容旧版本。每个插件只保留一份回退代码，下一次更新将替换它。清空私有数据后回退也不会恢复已清除的内容。移除副本会一并删除回退副本和私有数据，保留原始目录或 ZIP。

## 兼容范围

- 接受原版思源集市插件 ZIP 的两种布局。可以直接在根目录提供 `plugin.json` 和 `index.js`，也可以将两者放在唯一的外层目录，例如 `reading-1.0/plugin.json` 与 `reading-1.0/index.js`。包装目录旁边多出 README、`__MACOSX` 等条目、清单嵌套过深或同层存在其他集市清单均会被拒绝。
- 本地目录直接选择含上述清单和脚本的目录。按顺序尝试 `i18n/zh-CN.json`、`i18n/zh_CN.json`、`i18n/en.json`、`i18n/en_US.json`，只保留第一份存在的语言文件。清单、入口、单份语言文件分别限 256 KiB、16 MiB、1 MiB，要求 UTF-8。入口必须非空，语言文件必须是 JSON 对象。
- 对照原版 `kernel/bazaar/plugin.go`，`frontends` 需支持 desktop，`backends` 需支持当前系统（例如 linux、windows、darwin）。缺省、空数组及 all 均视为支持。检查页列出清单声明的最低思源版本。这里只实现部分思源 SDK，不按原版完整客户端的版本号推断兼容性，也不运行脚本探测能否启动。
- 只安装受限的前端 CommonJS 插件。内核插件、原生库、外部依赖、样式和其余资源不会被安装或启动。即使清单合法，依赖真实浏览器或原版后端能力的插件仍可能无法运行。插件不具备宿主 DOM、网络和任意文件访问权限。
- ZIP 在内存中检查，不将条目解压到本地路径。支持普通单卷 ZIP、Stored 与 Deflate、UTF-8 路径、归档注释和标准数据描述符。限制为压缩包 64 MiB、条目 4096 个、中央目录 4 MiB、单项展开 64 MiB、总展开 128 MiB。单项展开不能超过其压缩长度的 256 倍加 1 MiB。路径最多 1024 字节、32 层，各路径前缀的累计字节数限制为 8 MiB。
- 检查本地头和中央目录一致性、数据区位置与长度、条目 CRC、路径大小写冲突及文件与目录冲突。拒绝加密、ZIP64 尾部、跨目录路径、符号链接及特殊文件。Linux 使用固定目录句柄逐级打开包文件。其他平台沿用路径元数据检查，请勿选择其他进程正在改写的目录。

## 失败与恢复

确认时重读包并核对插件名和摘要。ZIP 摘要是整个归档的 SHA-256，与原版 `InspectLocalPackageWithHash` 一致。目录和回退副本的摘要依次加入清单、脚本和已选语言文件的 UTF-8 字节，每段前加 8 字节大端长度，缺失语言文件使用 `{}`。回退时再次验证副本摘要。

替换前核对安装版本凭证、私有数据大小及项数。SQLite 事务内创建新的停用副本，原样保留私有 JSON 并保存上一份代码。任一步失败都会回滚。旧窗口已发出的命令、面板审批及其他变更不能写入新副本。如果文件在确认前变化、其他窗口启停或改写插件，刷新插件列表后重新检查。原路径会保留在输入框中，方便修正后重试。

## 可重复验证

```sh
cargo test --locked --offline --no-default-features --lib plugins::
cargo test --locked --offline --no-default-features --test plugins --test plugin_store --test plugin_data
cargo clippy --locked --offline --no-default-features --lib --example plugin_inspect --test plugins --test plugin_store --test plugin_data -- -D warnings
node tests/plugin_store_ui.mjs
cargo build --locked --offline --no-default-features --example plugin_inspect
python3 -B tests/plugin_store_native.py "${CARGO_TARGET_DIR:-target}/debug/examples/plugin_inspect"
python3 -B tests/plugin_store_desktop.py /path/to/obobsang
```

`plugin_inspect` 可接受一个或多个本地绝对路径，每行打印一个 JSON 结果。它只使用内存数据库，不运行插件。原版对照脚本使用相邻的 `../siyuanVIP/kernel` 和 `../.siyuan-dev` 离线 Go 环境，生成 13 组合成归档，调用原版检查、解包、安装与清单读回函数。有效包只安装到临时目录，不启动插件。桌面脚本需要带 `smoke` 功能的程序，会在同一临时配置中启动两次并核对 SQLite 和源包内容。
