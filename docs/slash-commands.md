# 正文斜线命令

双击结构化笔记里的段落或标题，或点击「直接编辑」。把光标放在普通文字开头或空白后，输入 `/` 或 `／` 打开块命令。中文输入法也可在段首输入 `、`。在一句话的其他位置，可点击工具栏「/ 命令」或按 Ctrl / ⌘ + Alt + /。

## 查找和执行

- 输入中文名、英文名、拼音或缩写，比如「标题」、`h2`、`todo`、`dmk`、`latex`。上下键循环选择，Enter 执行，也可点击选项。列表只显示当前位置可用的命令。
- 在正文直接键入斜线时，菜单里的「按原文输入」和 Esc 会把斜线及筛选词写回正文。没有匹配时 Enter 也会写回。输入框为空时按退格或点击「取消」可直接返回正文。用工具栏或快捷键打开时，Esc 直接关闭菜单。
- 在代码或公式输入框中按 Enter 换行，Ctrl / ⌘ + Enter 插入。按 Esc 或点「返回」可回到命令列表，重新选择原命令时保留源码。取消或执行其他会丢弃非空源码的命令前，需要勾选确认。关闭窗口前先处理打开的命令框。
- 搜索词留在对话框里，选定命令后才修改正文。应用后可继续输入，Ctrl / ⌘ + Z 撤销，Ctrl / ⌘ + Shift + Z 重做。自动保存和 Ctrl / ⌘ + S 沿用正文编辑的版本、历史及冲突检查。

| 类型 | 示例筛选词 | 执行结果 |
| --- | --- | --- |
| 一级至六级标题 | `h1` 至 `h6`、`##`、`二级标题` | 更改当前段落或标题的级别，保留原 ID、行内格式、引用和属性 |
| 段落 | `p`、`正文` | 把当前标题转成普通段落 |
| 无序、有序、任务列表 | `ul`、`ol`、`todo` | 用原段落创建首项，任务默认未勾选 |
| 引述 | `quote`、`bq` | 用原段落创建引述，保留段落 ID |
| 代码块 | `code`、`代码` | 输入代码和可选语言，显示为普通文本 |
| 数学公式块 | `math`、`公式` | 输入 LaTeX 源码，无需两侧的 `$$` |
| 分隔线 | `hr`、`---` | 新增一条分隔线 |

## 边界

列表和引述仅包装普通段落。已有列表项中可用原来的 Tab、Shift + Tab、Enter 和「列表与引述」工具。代码、公式和分隔线作为独立块插在当前段落或标题之前，原段落仍在，光标留在原位置。新增块的原生 ID 由 Rust 生成，保存成功后绑定到阅读器。后续修改代码和公式请用原有块编辑入口。

快捷输入只识别单次提交的触发字符。网址中间、代码样式、粘贴和输入法组合过程不会触发。请先收起选区，退出跨段选择。折叠内容、无独立 ID 的旧段落、带特殊扩展的旧标题标记等情况可能不可编辑。Rust 会同时检查物理路径、属性、重复 ID、块结构、预测行与文档版本。失败时整个批次回滚，保留草稿。

每个代码块上限 256 KiB，语言最多 40 个英文数字或 `_#.+-` 字符。暂不接受原版有专用图表渲染器的语言，比如 Mermaid 和 Graphviz。每个公式块上限 32 KiB。源码换行统一为 LF，不执行代码。菜单参考原版 `protyle/util/Options.ts` 的触发键和 `protyle/hint/extend.ts` 的常用筛选词，只提供已接入的结构操作。

## 验证

```sh
node --test tests/slash_input.mjs tests/live_input.mjs tests/outline_input.mjs tests/inline_object_input.mjs tests/clipboard_input.mjs
cargo test --offline --locked --no-default-features --test slash --test live --test outline_edit --test inline_object --test clipboard --test anchors --test fulltext -- --include-ignored
python3 tests/slash_compat.py
```

`tests/slash_compat.py` 可用 `--app` 和 `--kernel` 指定原版资源和内核。脚本在独立临时工作空间中重放 Node 产生的真实编辑批次，由 Rust 保存、恢复历史和导出，再由原版逐块读取并通过 BlockDOM 写回。重新导入后核对块 ID、引用、属性、代码、数学源码、分隔线、任务标记和引述。样本含任务内代码和引述内分隔线。

图形环境下在同一全新临时测试库连续启动两次。桌面回归在行内对象测试之后自动执行 `tests/slash_desktop.js`。它验证 WebKit 选区、组合期间的按键保护、筛选、撤销、源码校验、继续输入、保存后的块 ID 和 IPC 回读。组合事件由脚本合成，真实输入法及操作系统快捷键仍需分平台验证。

```sh
export XDG_DATA_HOME="$(mktemp -d)"
cargo run --locked --features smoke
cargo run --locked --features smoke
```
