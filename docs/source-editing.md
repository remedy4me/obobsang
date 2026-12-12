# 在正文中编辑代码和公式

在结构化笔记里点击「编辑代码」或「编辑公式」，即可在原位置修改源码。也可以双击代码，或把焦点移到源码块后按 F2。只包含代码和公式的文档也可使用「直接编辑」。点击阅读态的公式仍会打开原有的源码查看框。

## 编辑操作

| 操作 | 效果 |
| --- | --- |
| 代码语言 | 可留空。修改语言会同步更新原有的语言标记和块级副本 |
| Tab 或 Shift+Tab | 在光标处补齐缩进，或对选区涉及的整行缩进、提级。可选两空格、四空格和制表符 |
| Enter | 延续当前行缩进，代码行以左括号、左方括号或左花括号结束时再缩进一级。Shift+Enter 插入普通换行 |
| Alt+↑ 或 Alt+↓ | 在可编辑段落、标题、代码块和公式块之间切换。在源码开头按 ↑ 或末尾按 ↓ 也能切换 |
| 预览 | 开关独立的只读预览。输入停止片刻后更新，公式使用本机 MathML 渲染，代码沿用阅读器的展示方式 |
| Ctrl / ⌘ + Z、Ctrl / ⌘ + Shift + Z | 撤销、重做。连续输入按草稿批次合并，保存后使用原有版本历史 |
| Ctrl / ⌘ + S | 保存并继续编辑。也可等待自动保存 |
| Esc、Ctrl / ⌘ + Enter | 保存并退出直接编辑 |

通过 [斜线命令](slash-commands.md) 插入的代码或公式可以立即打开修改。块 ID 由 Rust 创建，保存期间继续输入时，下一批更新会使用刚收到的真实 ID。代码和公式都使用纯文本输入框，复制、选择和输入法候选不会经过富文本粘贴转换。文档内容不会作为脚本或 HTML 执行，预览不加载外部资源。

### 行内公式

在普通段落或标题中放置光标或选中单行普通文字，点击「行内公式」或按 Ctrl / ⌘ + Alt + M。输入 LaTeX 源码，无需两侧的美元符号。可预览后应用。直接编辑模式中点击已有简单公式可以再次编辑、转成普通源码或删除。含组合样式、自定义属性或配对属性标记的公式保留原结构，仍可从原有块面板检查。

### 兼容范围

- 支持原版常见的四个子节点围栏代码块和三个子节点独立公式块，包括列表、引述等已支持容器中的块。仅有 `Data` 的旧块、异常围栏、语言元数据冲突、图表语法及未知布局不直接改写。跨段格式、粘贴或合并操作不能吞掉源码块。
- 每个代码块最多 256 KiB，可清空。语言名限 40 个 ASCII 字母、数字或 `_+#.-`。每个公式最多 32 KiB 且不能为空，行内公式不能换行。多行输入按 LF 保存。公式无法排版时仍可检查源码。
- Rust 只接受该位置的源码和语言字段。已有块、内容节点 ID、扩展字段与属性保留，修改会更新时间。遇到更长的连续围栏符时，同步加长开闭围栏和已有长度、Base64 副本。块公式和代码按原文保存，行内公式按原版实体规则处理。
- 保存时检查原版本、块路径、ID、容器、标记及编辑器预测。若出现冲突或无效输入，保留本地草稿。先更正错误、撤销或通过保存失败提示另存为纯文本副本，确认内容安全后再重新加载。另存副本不保留块结构。

## 验证

```sh
node --test tests/source_input.mjs tests/slash_input.mjs tests/live_input.mjs tests/outline_input.mjs tests/clipboard_input.mjs tests/inline_object_input.mjs
cargo test --offline --locked --no-default-features --test source_block --test slash --test live --test inline_object --test block_dom --test math_markdown --test clipboard --test outline_edit -- --include-ignored
python3 tests/source_compat.py
```

`tests/source_compat.py` 可用 `--app` 和 `--kernel` 指定原版资源和内核。脚本在临时工作空间重放 JS 编辑批次，检查 Rust 保存、历史恢复和导出。原版内核读回并通过 BlockDOM 改写代码和公式后，再导入 Rust 核对 ID、属性、代码语言、嵌套公式、行内实体和引用。

图形会话中使用同一临时测试目录连续启动两次。桌面回归在斜线命令测试后运行 `tests/source_desktop.js`，覆盖源码选区、缩进、撤销、输入法组合保护、预览、键盘切换、斜线新建后立即修改和 IPC 回读。脚本使用合成组合事件，不能验证不同平台的真实候选窗口。

```sh
export XDG_DATA_HOME="$(mktemp -d)"
cargo run --locked --features smoke
cargo run --locked --features smoke
```
