# 原版笔记本协议

入口及请求权限见[文件树协议](renderer-tree.md)。本功能使用已有 Store 和专用桌面连接，不启用 HTTP 写入、外网图标、文件选择或永久删除。

## 启动与选择

新数据库在初始模式安装时记录自动创建的“我的笔记”的原生目录 ID。它是合法空本，无需先生成 .sy 文件。每个原版前端使用的可写 Store 连接启动时调用一次 `renderer_prepare()`，可重复调用，临时视图随连接释放。旧数据库不会补猜出处，不会因名称相同而隐藏用户笔记本。

仅原版桥的 `/api/notebook/lsNotebooks` 使用此视图。自动本必须仍为初始名称、未关闭、未置顶、未回收、状态版本未变化、目录 ID 唯一、无文档（包括回收站），且至少一个导入本已打开才隐藏。关闭或回收最后一个打开的导入本后，自动本重新可见。未准备的连接及常规 Store::api 列表不受过滤影响。旧纯文本笔记不会在启动时自动改写。

原版的 Ctrl+N 在没有焦点文档时选择首个已打开笔记本，依次请求 planDocCreate 和 createDocByParent。桥保留明确的 notebook 和文档 ID，避免重定向。用户从原版界面新建笔记本时，若当前可见的打开本都属于同一导入工作空间，则新本加入该工作空间。其他情况创建独立本。显式 workspaceNotebook 仍可指定同范围内已打开的导入本。

## 交互范围

- 原版的 reorder 在同一工作空间、同一置顶分区内调整打开本的相对位置。moveDocs 处理文档移动，不支持移动整个笔记本到别的工作空间。不能通过本桥关闭或回收最后一个可用本。
- setNotebookIcon 接受 `{notebook, icon}`，文档仅接受 `/api/attr/setBlockAttrs` 的 `{id, attrs:{icon}}`。支持原生 Unicode 十六进制序列（例如 `1f4d4`）和清空，拒绝路径与外部 URL。导入本修改配置的 edited 值，独立本在首次修改图标后使用本地覆盖表，导出当前副本时写入 conf.json。已有同 ID 的隐藏笔记本文档会同步图标并保留文档版本。无法唯一辨认时整笔回滚。原始导入快照不变。
- removeNotebook 写回收标记，保留文档、历史和资源。原版的 `/api/history/getNotebookHistory` 列出本桥产生且当前可还原的笔记本。传回原条目的 `historyPath` 给 `/api/history/rollbackNotebookHistory`。该字段只是绑定行和版本的不透明标识，从不按系统路径读写。还原后和原版一样处于关闭状态。为避免覆盖，成功还原后移除可用条目，重复提交或过期条目失败。未导入磁盘上的历史目录，不提供任意历史快照回滚。
- 关闭与回收成功后，原版前端通过 closeBox / removeBox 事件的 data.box 关闭相关标签页，Files.ts 会重新拉取笔记本。新建、改名、开启及图标变更也可以用 reloadFiletree 刷新。调用方负责派发通知，失败时不派发成功事件。

## 验证

沿用文件树文档的独立 Cargo 目标目录。兼容脚本对临时合成工作空间执行同一串原版和本地请求，比较名称、图标、顺序、开关状态和移除记录字段，再用第二个原版内核重新加载 Rust 当前导出。独立生成的 ID、历史时间和历史标识不参与精确匹配。

```sh
cargo test --offline --locked --no-default-features --test renderer_books --test renderer_tree --test api_book_management --test api_notebook --test api_write --test notebook_document --test notebook_lifecycle --test notebook_management --test notebook_titles --test backup --test local_sync_books
cargo clippy --offline --locked --no-default-features --lib --example renderer_tree_interop --test renderer_books --test renderer_tree -- -D warnings
cargo build --offline --locked --no-default-features --example renderer_tree_interop
python3 -B tests/renderer_books_compat.py
python3 -B tests/renderer_tree_compat.py
```
