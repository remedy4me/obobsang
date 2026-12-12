# 本地主题、外观与代码配色

## 操作

1. 点击左上角「外观」。选择浅色、深色或跟随系统。浅色和深色可分别设置界面和代码配色。在当前模式下调整后切换到另一种模式即可继续设置。选择「跟随系统」会使用系统当前模式对应的偏好。
2. 输入本地主题目录或 ZIP 文件的绝对路径，点击「预览主题」。例如可以选择原版资源中的 `appearance/themes/daylight` 或 `appearance/themes/midnight`。仅支持一种模式的主题会自动切换到该模式。如需继续跟随系统，保存前重新选择「跟随系统」。
3. 也可通过「单个 CSS 文件」选择已有的 `theme.css`。导入后检查示例文字、高亮、代码段和主界面。窗口中的两行摘要分别显示浅色和深色偏好。
4. 可调整正文字号、正文行距、最大宽度、代码字号和代码自动换行。点「保存」后，偏好在当前工作空间的本机窗口生效。取消或按 Esc 会放弃预览，恢复最新已保存设置。
5. 点「撤销更改」恢复上一步预览，再点一次可切回。重新打开外观窗口后，撤销可以预览上一次保存前的整套外观，点「保存」才会正式切回。只保留一份历史。
6. 选择已导入的主题时可点「移除此主题」。使用该主题的明暗模式会回退至松绿。点「恢复默认」重置全部外观。移除和重置都需保存，不修改原文件。

最多保存 12 个按清单名称识别的主题，外加一份单独的 CSS 配色。同名重新导入会替换该主题的颜色和版本。明暗两种配色都保留在主题库中，只有当前预览模式会主动选择新主题。原来的单套配色会自动迁移为明暗两套初始值。

## 读取规则与安全范围

- 对照思源 `kernel/conf/appearance.go` 的 `modeOS`、`themeLight`、`themeDark`、`codeBlockThemeLight`、`codeBlockThemeDark`。按原版默认值使用跟随系统、浅色 GitHub 和深色 Dracula。默认界面仍为本地松绿，可按需选择原版主题包。程序不会自行寻找思源配置或扫描工作空间。
- 选择目录时只读取固定的 `theme.json` 和 `theme.css`。ZIP 可以直接把两者放在根目录，或放在唯一一层包装目录。沿用[本地包校验](plugin-store.md)，检查目录项、链接、解压限额和 CRC。ZIP 只在内存中读取，不把路径写入本地。清单上限为 256 KiB，CSS 上限为 1 MiB。主题名称和版本不能为空，`modes` 需列出 `light`、`dark` 之一或两者。若提供非空 `frontends`，应包含 `desktop` 或 `all`。
- Rust 只将名称、标题、版本和两组固定字段的十六进制颜色交给界面。不会应用原始 CSS、启动 `theme.js`、加载外部字体和图片、解析远程依赖或运行包内脚本。单个 CSS 文件由选择器读成文字后交给同一解析器。界面只写入预定义变量，读取持久化偏好时会重新过滤。
- 支持 `:root`、`html` 和简单的 `[data-theme-mode="dark"]`、`[data-light-theme="名称"]`、`[data-dark-theme="名称"]` 等选择器。支持 3、4、6、8 位十六进制颜色、RGB、RGBA、百分比和有限深度的 `var()` 别名与回退。透明色按背景合成。至少需要能识别的 `--b3-theme-primary`。忽略复杂选择器、媒体查询、渐变、脚本驱动的动态颜色与任意布局规则。
- 映射背景、侧栏、正文、辅助文字、选中背景、边框、链接、块引用、文件引用、高亮、行内代码、加粗和斜体等颜色。按界面明暗模式过滤不匹配的底色。正文、辅助文字、按钮文字、代码和常用语义颜色会按对应背景校验 4.5:1 对比度，不足时调整或回退。
- 外观偏好保存在按工作空间区分的本机 localStorage 中，不写入原主题、源文档或工作空间数据库。关闭窗口后不需要原文件。其他窗口更改设置后会提示重载，保存前再次比对旧记录。该比较不提供数据库式的并发事务保证。存储空间不足时保留当前预览并提示失败。

## 代码块

可选 GitHub、GitHub Dark、Dracula、Atom One Light、Atom One Dark 或跟随正文并关闭高亮。颜色参考思源 `app/stage/protyle/js/highlight.js/styles`。代码配色用于结构化文档只读代码块、Markdown 预览和外观示例。

高亮对常见 C 系语言、JavaScript、TypeScript、Rust、Go、Python、SQL、JSON、Shell 等的关键字、数字、字符串和注释作轻量识别，不是完整的语言解析器。它只给纯文本添加展示用的 span，不改换行和文字，不给可编辑 DOM、已有标签或公式插入标记。未知语言、大于 65536 个 UTF-16 单元或超出数量限制的代码块保留普通文本。每块最多 1200 个标记，每次文档渲染最多 5000 个。

## 验证

```sh
cargo test --offline --locked --no-default-features --test themes --test plugin_store --test plugins
cargo test --offline --locked --no-default-features --lib preview::
cargo clippy --offline --locked --no-default-features --lib --test themes --test plugin_store --example theme_inspect -- -D warnings
node tests/themes_ui.mjs
node tests/appearance_state.mjs
cargo build --offline --locked --no-default-features --example theme_inspect
python3 -B tests/themes_native.py "${CARGO_TARGET_DIR:-target}/debug/examples/theme_inspect"
python3 -B tests/themes_desktop.py /path/to/obobsang
```

原版对照脚本使用相邻的 `../siyuanVIP` 和 `../.siyuan-dev`，离线编译 Go 读取器，核对原版配置、两个内置主题目录与临时 ZIP 的名称、模式、版本、代表性配色，以及五种代码配色的前景和背景。该对照不进行屏幕像素比较。

桌面脚本使用带 `smoke` 功能的程序和临时配置，启动两次检查预览、无效 ZIP、CSS 文件、脚本隔离、代码高亮、跨启动保存、上次设置、撤销、冲突与恢复。它只会复制原版的内置主题进行测试。
