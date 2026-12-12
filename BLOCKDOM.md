# BlockDOM 互操作

本模块在 Rust 后端交换思源的 Protyle 块结构。输入为原始 `.sy` 树或完整 BlockDOM，输出为字符串或 JSON 树。全过程不执行 JavaScript、查询嵌入、加载链接或读写外部资源。请将输出当作交换数据处理，避免把不受信任的 DOM 直接交给 WebView。

## 只读路由

通过 `Store::api` 及使用该路由的本地查询入口调用，响应沿用 `{code, msg, data}`。

| 路由 | 输入 | 成功时的 data |
| --- | --- | --- |
| `/api/block/getBlockDOM` | `{"id":"20261220140001-bdom001"}` | `{id, dom}` |
| `/api/block/getBlockDOMs` | `{"ids":["20261220140001-bdom001"]}` | 以 ID 为键、DOM 字符串为值的对象 |
| `/api/block/getBlockDOMWithEmbed`、`/api/block/getBlockDOMsWithEmbed` | 同上 | 只支持不含嵌入查询的块树，遇到查询会拒绝整个请求 |
| `/api/lute/spinBlockDOM` | `{"dom":"…"}` | `{dom}` |

查询使用当前可见、未回收的结构化笔记。查文档 ID 会返回正文中连续的块，省略标题和文档外壳。单独查询的块从 1 编号。格式正确但不存在的 ID 返回错误。格式无效的字符串 ID 仿原版返回空串，批量时略过。多个文档持有同一 ID 时拒绝猜测。批量上限 50 项，结果合计最多 32 MiB。

`spinBlockDOM` 接收不超过 1 MiB 的已成形 BlockDOM，重建显示标记，给非空代码补齐末尾换行。单个纯文字段落中，一行不超过 8192 字节且首尾没有空白时，可识别常用 Markdown 标题、强调、删除线、链接、行内代码与数学、列表和引述，以及独占一行的 `#标签#`、`((id))`、`((id "静态"))` 和 `((id '动态'))`。转换会保留原块 ID，必要时生成新的子块 ID。多块和已有行内格式的内容仅规范化结构。复杂输入法光标、跨段重排、扩展 Markdown 和相邻标记合并没有复刻。此路由不修改数据库。

原版 `html2BlockDOM` 可能涉及资源导入，此处没有开放。HTTP 写入需显式启动 [serve-write](docs/write-api.md)，支持 updateBlock、insertBlock、appendBlock 和 prependBlock。发布鉴权和加密笔记本解锁不在本模块范围内。

## Rust 接口

- `obobsang::block_dom::render(&node)?` 处理单块或文档。使用原始树，例如 `Store::document` 的返回值。已反转义的显示树不能作为输入。
- `render_many(&nodes)?` 处理有序的同级块，重算显示序号和折叠标题影响范围。
- `parse(&dom)?` 返回 `Vec<serde_json::Value>`，对应 `.sy` 的块节点。此函数保留普通文字，不对其执行 Markdown 快捷转换。只接受支持的块结构。顶层序号和派生的 `parent-heading` 不写入属性。单独取出折叠标题下的段落后，重新渲染时因没有上文而省略此显示属性。
- `db.insert_block_dom(note, revision, index, &dom)?` 在从零计数的顶层位置插入一个或多个完整块。调用者须为每个块和嵌套子块提供尚未占用的思源 ID。列表项不能独立插入正文。
- `db.replace_block_dom(note, revision, target, &dom)?` 修改一个顶层块的内容，允许更新其嵌套段落、标题级别、任务状态、代码语言和公式。要求整棵子树的块 ID、类型、顺序和块属性保持一致。改属性请单独走属性接口。

写入仅用于本地已有结构的笔记，返回最新 revision。重复提交完全相同的内容不新建版本。事务检查回收状态与预期版本，保留块身份和未改动的元数据，更新修改时间、历史与索引。不会覆盖导入的原始文件。解析、ID 冲突或保护性校验失败时整体回滚。

## 格式和边界

覆盖 1 至 6 级标题、段落、分隔线、三种换行、普通引述、无序/有序/任务列表、普通围栏代码、独立及行内公式。支持常用 `NodeTextMark`，包括粗斜体、下划线、删除线、高亮、代码、键盘键、上下标、标签、链接、静态和动态块引用，以及受限的颜色和对齐样式。保留可见文字和显示结构，不能保证字节一致。原版会把换行节点合并为 LF，把部分标记边界变成零宽空格，并规范化列表符号、代码围栏和实体编码。原版写入引用目标时可能刷新动态锚文字。本地保留存储的锚文字，阅读时可用 `Store::dynamic_anchors` 解析。

解析器用 html5ever 分词，显式匹配成对标签，限制嵌套和属性，再将生成的块树重新渲染，与原输入按节点、文字、属性逐一核对。属性顺序无关。允许空的属性栏和 `br` 换行。最大 8 MiB、两万块、块嵌套最多 40 层。表格、数据库、媒体、超级块、HTML、嵌入、图表代码、未知块、未知行内扩展、未经允许的属性与链接会拒绝。查询含此类块的整篇文档时，可改为单独读取受支持的块。

## 验证

```sh
cargo test --offline --locked --no-default-features --test block_dom
cargo clippy --offline --locked --no-default-features --test block_dom --example block_dom_interop -- -D warnings
python3 -B tests/block_dom_compat.py
```

最后一条使用相邻目录的 `../siyuanVIP/app` 和 `../.siyuan-dev/SiYuan-Kernel`。脚本在独立临时工作空间与随机本机端口启动原版，比较请求结果和 DOM 树，将 Rust 生成的内容发给原版 `block/updateBlock` 与 `block/insertBlock`，等待事务写盘后重启内核，再由新的 Rust 内存库读回。比较时忽略原版重新生成的时间戳和 HTML 属性顺序，显式检查动态锚文字变化。不会向已有工作空间发送写入。
