# 编辑器插件命令

## 使用

1. 在「插件」输入本地可信插件目录的绝对路径。例如项目中的 `examples/editor-plugin`。安装后手动启用。
2. 在普通正文中选中文字或放置光标。对于结构化文档，打开「块编辑」，先保存未提交的修改，再选中顶层段落或标题的单个文字框。
3. 点击「选区命令」，选择插件并点「读取命令」。这一步会执行插件的初始化代码，但不会发送选区。
4. 核对授权文字、插件名称和命令。点「授权选区并预览」才会向插件提供下方文字的副本。空光标只发送空字符串。可以展开「核对转义文本和空白字符」查看换行和不可见字符。
5. 确认预览后点「替换所选文字」「插入到光标」或「删除所选文字」。取消或仅预览均不写入笔记。正文之前的输入仍按原有自动保存规则处理。

示例提供「给选区加引号」「选区转大写」「插入待核对标记」。应用一次产生一条正常编辑记录。正文可以从「历史」恢复，块编辑器也可以直接使用其「撤销」和「重做」。与其余操作相同，数据库保留最近 30 个历史版本。

## 授权和提交

- 只有用户手动读取命令或预览时才运行相应插件。每次都使用独立的限时 QuickJS 子进程。仅安装可信脚本，不支持自动启动、快捷键劫持、网络、路径读写、原生接口和真实页面对象。
- 预览提供选区字符串、插件自己的语言包和私有 JSON 数据副本。不会传入笔记 ID、标题、绝对偏移、周围文本、文档树、数据库、其他插件的数据或授权令牌。插件消息和替换文本只按纯文本显示。
- 编辑器命令的私有数据变更始终丢弃，包括初始化和卸载时的写入。只有在「插件」中显式执行的普通命令沿用原有私有存储提交规则。
- 预览凭据在 Rust 内存中按窗口隔离，3 分钟内有效，应用时一次性消费。同一窗口重新预览会替换旧结果。插件安装、启用状态、存储版本、笔记版本、回收状态或选区不匹配时不会写入。遇到冲突请重新核对正文并再次预览。
- 应用时只传凭据和当前笔记 ID。Rust 使用预览时保留的原始路径、文本和替换结果重新校验并在 SQLite 事务内写入，应用时不会再次执行插件。插件不能指定目标文档、块或版本。
- 选区和输出各限 64 KiB UTF-8。浏览器的 UTF-16 光标位置必须是合法字符边界，CRLF 按一个显示换行计数。基础样式片段仅对新文本做实体转义，保留未选部分的原始实体拼写。会跨边界形成新实体或改变外部换行的修改会被拒绝。
- 可编辑普通正文、顶层空段落或标题、直接子节点 `NodeText` 和仅含 `strong`、`em`、`s`、`mark`、`code`、`u` 的 `NodeTextMark`。不支持跨片段或跨块修改、折叠段落、复杂嵌套、链接、引用、标签、公式和数据库。不能修改纯文本以外的标题属性、块类型、样式或其他区域。

## 原版 API 对应范围

对照思源 `app/src/plugin/commandAdapter.ts`、`app/src/plugin/API.ts`、`app/src/plugin/insertContent.ts`、`app/src/protyle/index.ts` 和 `app/src/types/index.d.ts` 实现。

| 插件调用 | 本地行为 |
| --- | --- |
| `this.addCommand({langKey, editorCallback})` | 手动运行 `editorCallback(protyle, context)`，支持异步函数。若这条命令也实现了 `execute`，预览时优先运行 `execute(context)`。普通 `callback` 仍由插件管理器单独调用。 |
| `context.focus`、`context.source` | 分别为 `editor` 和 `commandPanel`。 |
| `getSelection()`、`window.getSelection()`、`document.getSelection()` | 仅在回调期间提供字符串视图，支持 `toString()`、`isCollapsed`、`rangeCount`、`getRangeAt(0)`、`deleteFromDocument()`。无 DOM 节点和真实容器。 |
| `context.range`、`protyle.toolbar.range` | 与 `getRangeAt(0)` 相同，支持 `toString()`、`collapsed`、`deleteContents()`。删除只是预览请求。 |
| `getActiveEditor()`、`protyle.model.editor` | 指向同一受限编辑器，`.protyle` 是回调的第一个参数。 |
| `insertContent({data, dataType, editor, range})` | 从 `require("siyuan")` 取得。省略 `dataType` 或为 `markdown` 时按字面插入，保留源文本，不解析为富文本。仅允许授权的编辑器和范围。返回包含 `status` 的对象，可为 `inserted`、`empty-content`、`unsupported-content`、`invalid-range` 或 `no-editor`。 |
| `getActiveEditor().insert(html, isBlock, useProtyleRange)` | 与 `dataType: "html"` 一样仅接受不含小于号的文字，解码一层常见实体。拒绝块级插入或 HTML 标签。始终使用授权范围。 |

第一次插入替换整个授权选区，之后连续插入会追加到预览末尾。空字符串不会隐式删除，只能显式调用删除方法。这里没有思源的排版器、文档模型、真实 DOM Range 或其他编辑器。依赖这些能力的插件需要改写。

## 本地验证

在仓库根目录运行以下命令。测试使用合成笔记和示例插件，不读取个人插件。

```sh
node tests/editor_commands.js
cargo test --offline --locked --no-default-features --lib plugin_runtime
cargo test --offline --locked --no-default-features --test plugin_data --test plugins
cargo clippy --offline --locked --no-default-features --lib --test plugin_data --test plugins -- -D warnings
```

桌面验证需要能够运行 Tauri 的图形环境和使用 `--features smoke` 构建的可执行文件。测试脚本会设置临时应用目录。

```sh
python3 -B tests/editor_plugin_desktop.py /path/to/obobsang
```
