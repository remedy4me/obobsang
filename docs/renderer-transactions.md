# Protyle 文本事务

仅供本机渲染器桥接。公共 HTTP、CLI 和 MCP 都没有注册这些写入路径。调用方须通过已打开文档确定 SQLite 行号及版本，按提交顺序串行处理请求，并在成功后保存返回的新版本。不得用前端自报的文档编号或最新数据库版本替换原绑定，否则会破坏冲突检测。

| 原版请求路径 | Rust 调用 |
| --- | --- |
| `/api/transactions` | `store.renderer_transactions_for(row, &body, revision)` |
| `/api/transactions/undoState`、`/api/transactions/undo`、`/api/transactions/redo`、`/api/transactions/clearHistory` | `store.renderer_history_for(row, path, &body, revision)` |

两者均返回 `Result<(serde_json::Value, i64)>`。第一个元素是含 `code`、`msg`、`data` 的原版响应。标题版本冲突的 `Error::Api` 保留 `code=-409`。撤销或重做遇到过期版本、引用冲突或不一致的逆操作时，返回 `code=0` 且 `data.failed=true`，便于前端清除操作中的状态。失败时应保留草稿，提示重新加载。无绑定的 `renderer_transactions(body, revision)` 仅用于直接调用 Rust 的受信代码，它根据第一个操作定位目标，不应转发给渲染器。

## 已验证的范围

* 每次分发限一个活动的结构化文档、4 MiB 请求、64 个事务、合计 256 个正向和逆向操作。多个排队事务一起提交为一个 SQLite 版本，一起撤销。请求中 `reqId` 是响应的 `timestamp`，不用于版本判定。
* 支持段落和标题的 `update`、`insert`、`delete`，包括普通段落输入、回车拆分、插入空段、合并和删除；支持引用块及列表项中可单独定位的段落。仅接受可按现有 BlockDOM 规则无歧义回读的片段。光标标记不落盘。保留原版空段的零宽空格，段落普通文本中的不换行空格依 Lute 行为转换成普通空格。
* `setDocTitle` 须单独发送。`data.expectedRevision` 取自 `/api/block/getDocTitle`，另检查当前笔记版本。支持普通、空白、受保护的标点、加粗、斜体、下划线、删除线、代码和标记标题。只接收原版标题编辑器整理后的单段 `data.blockDOM`。不接受公式、图片、引用、含未知字段的旧标题及有首尾空白的富文本标记。相同标题不产生新版本。
* 仅可编辑用户当前有权查看的文档。拒绝已关闭、回收站、隐藏或笔记本专用文档，拒绝跨文档提交、重复定位、未知操作、属性丢失、有扩展字段或仍被引用的块删除，以及当前不能无损处理的结构变化。写入、索引、普通历史和临时撤销栈使用同一个 SQLite 事务。原始导入快照不变。
* 历史请求必须带与当前文档匹配的 `rootID`。不支持跨文档或全局清空。撤销与重做从可信的普通历史恢复内容，并对照原版编辑器要应用的操作验证结果。缺少逆操作的编辑会清除该文档的撤销栈，避免跳过一次写入。其他连接修改后，旧版本不再允许回放。连接关闭即丢弃临时游标，普通历史仍在。每篇最多保留 15 笔，给普通历史的 30 版上限预留回放空间。每个连接的栈合计最多 256 笔、16 MiB 操作 JSON，超限时按最早条目淘汰整个文档的栈。未实现跨端撤销广播。
* 多个窗口应共享同一个串行化的 Store。渲染器只发送一个事务给一个桥接入口，避免既调用本地存储又向原版内核提交。未覆盖的操作应该显式报错。

## 复验

在已设置 Rust 环境的源码目录运行以下命令。对照脚本在临时工作空间用合成文档启动本机原版 Go 内核，默认路径为同级的 `siyuanVIP/app` 和 `.siyuan-dev/SiYuan-Kernel`，可指定 `--app` 与 `--kernel`。它逐字段比较 33 份完整响应及 32 次段落 DOM 回读，并比较 9 次标题回读的文本和源结构。Rust 中的 `native_replay` 由脚本单独运行。

```sh
cargo test --offline --locked --no-default-features --features server --test renderer_transactions --test block_dom --test api_write_blocks
python3 -B tests/renderer_transactions_native.py
```

另可用 `python3 -B tests/renderer_trace.py 测试文档.sy 模拟输入.log` 重放原版前端的单文档输入。每个请求占一行，以 `BODY /api/transactions` 或对应的历史请求路径开头，随后为空格和请求 JSON。仅使用无敏感信息的临时测试数据，勿提交真实笔记或请求日志。脚本核对标准段落 DOM、已删除块、普通标题和撤销状态。实测一个 21 请求的序列，涵盖 hello、撤销、重做、回车、test、连续退格、删除空段和标题输入。切换到新文档的首个 undoState 时结束，本脚本不创建新文档。

## 选区、列表与移动

同一渲染器入口还处理以下结构化编辑。

* 段落与标题中支持加粗、斜体、删除线、下划线、标记、行内代码、链接和静态或动态块引用。按原版处理常用选区边界、相邻相同样式和代码分隔符。原版超链接通过校验后仅存储地址。不会读取链接、执行脚本或解析任意 HTML。
* 多段格式变更可放在同一批更新中。粘贴还可在一条 `insert` 中提供至多 256 个严格 BlockDOM 根节点，操作 ID 须等于第一个根 ID。任一块格式不受支持、ID 重复或与其他文档冲突，整批回滚。
* 支持普通段落转列表、列表项回车、Tab 和 Shift+Tab、引用块中的段落，以及当前文档内按 `previousID`、`nextID` 或 `parentID` 移动。整列表更新按 ID 对应旧节点并保留扩展信息。聚焦编辑时可在同一批中先插入空列表再移入列表项，结束时不允许遗留空容器。旧列表项的附加信息无法无损保留时拒绝删除。
* 支持 `foldHeading`、`unfoldHeading` 及 `setAttrs` 中单独的 `fold` 字段。展开响应使用当前文档可见块和引用计数生成。折叠标题拖动时同时移动原来的子块，撤销时依据内核记录的块组恢复，防止误移新相邻的块。展开内容和移动的块 ID 列表每次分发或回放合计限 8 MiB。
* 当前只处理同文档的常规段落、标题、列表及引用容器。拒绝跨文档拖动、移入自身后代、隐式转换不同类型的列表项、含旧式 `heading-fold` 的受影响层级、未知格式及折叠后未完整显示的列表整树替换。不会根据缺失的 DOM 猜测隐藏内容。没有实现原版的全部操作或跨端广播。

扩展对照脚本用临时工作空间生成 39 次合成事务及历史请求，逐次比较响应和整篇文档 DOM。由于两个内核运行时刻不同，整篇 DOM 和展开返回的 HTML 比较忽略 `updated` 时间属性，其他字段保留。还可用 `--doc 合成文档.sy --trace 合成输入日志` 将同一文档的实录文本操作发送给两个内核。该模式仅适用于自行生成并信任的测试数据，日志只提取 `BODY /api/transactions ` 请求。实测原版前端加粗、斜体、回车、输入列表、两项编辑、缩进与退回的连续 14 次请求。

```sh
cargo test --offline --locked --no-default-features --features server --test renderer_edit
python3 -B tests/renderer_edit_native.py
```
