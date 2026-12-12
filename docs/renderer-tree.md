# 原版文件树与本地 Store

每个专用的可写 Store 连接先调用一次 `Store::renderer_prepare()`，再由桌面桥调用 `Store::renderer_tree(path, &body, allow_write)`。路径包含 `/api/` 前缀。返回 `Some({code,msg,data})` 表示已处理，负数错误也必须直接返回。只有 `None` 表示交给其他已获授权的处理器。调用方应从可信桌面窗口的权限确定 `allow_write`，不接受请求体提供的权限值。只读数据库同样拒绝写入。

此入口没有注册到 HTTP、CLI、MCP 或插件。原版前端和 WS 通知由桌面层负责。编辑器正文与事务另行处理。

## 读取与刷新

- `/api/notebook/` 支持 lsNotebooks、getNotebookConf、getNotebookInfo。普通文件树使用 `flashcard:false`，未提供闪卡计数。
- `/api/filetree/` 支持 listDocTreeRange、locateDocTreeItem、listDocTree、listDocsByPath、getPinnedDocs、searchDocs、getPathByID、getHPathByID、getFullHPathByID、getHPathByPath、getHPathsByPaths、getIDsByHPath、getDocPaths、resolveDocPath、planDocCreate、getDocCreateTarget、getDocCreateSavePath、getRefCreateSavePath 和 getShorthandSavePath。
- `/api/block/` 支持 getDocInfo、getDocsInfo、getDocTitle 和 checkBlockRef，供标题与删除确认使用。

原版 `layout/dock/docTree/dataSource.ts` 请求根目录时传 `parentID:""`、`offset:0`。分页令牌过期后使用返回的 revision 重新载入。创建根文档时则传 `parentID:null`。笔记本和文档必须有原生 ID，旧纯文本记录缺少原生结构时会报错，不在读取过程中偷偷转换。

提交成功后按原版 DocTreeController 的协议发送消息。创建、重命名可用 create、rename 携带 box 和 path 刷新所在目录，移除用 removeDoc 携带 ids，移动用 moveDocs 携带 moves，常规整树刷新用 reloadFiletree。预览和失败不发送成功通知。

## 写入边界

- `createDocByParent` 接受原版 documentCreateRequest 或 planDocCreate 返回的普通标题步骤。支持 listDocTree 标志和相邻定位。单个请求最多 64 KiB，Markdown 走本地解析器及链接检查。空标题按原版英文内核写入 Untitled 和 custom-sy-title-empty 标记。保留请求 ID，在当前、已关闭、回收站文档与块和笔记本中查重。非空同名、无效父节点、超过七层、模板、富标题写入及其他未实现参数显式拒绝。
- 每个创建步骤独立提交，写入前在同一事务复验 expectedParentRevision、expectedTarget 及祖先 nameConditions。后续步骤使用上个成功响应的 document.revision。单步失败全部回滚，返回 commitState=none，不删除此前成功创建的父文档。
- `renameDoc` 支持空标题与字面斜线，保留正文、历史和原件，拒绝覆盖富标题。原版未传 ifRevision 时按当前精确路径定位，不推断窗口是否存在未提交标题。原版存在未保存更改时应先排空编辑队列。
- `moveDocs` 使用既有安全写入校验。`removeDoc`、`removeDocs` 将选定普通文档及其可验证的子树移入可恢复回收站。批量请求最多 64 项，失败整批回滚。原版删除前由前端调用 checkBlockRef 确认引用，后端不会改写反链。
- `reorderDocs` 支持向手动排序目录进行同级和跨目录相对排序，要求 respectSort=true，支持 preview。新增文档可同时传 sortTargetID 和 sortPosition。排序覆盖层与复制文档共用，原始 sort.json 不变。拒绝自动取消已有排序规则。setDocSortMode 可设置或清除某个文档的子级排序模式。详见[文档导航](renderer-nav.md)。
- 笔记本支持 createNotebook、renameNotebook、openNotebook、closeNotebook、reorder、changeSortNotebook、setNotebookIcon 和 removeNotebook。回收与还原仅作用于本地副本。详见 [笔记本协议](renderer-books.md)。

## 自动核验

使用独立目标目录。真实内核脚本默认从相邻的 siyuanVIP/app、.siyuan-dev/SiYuan-Kernel 读取程序和静态文件，只在临时目录创建合成工作空间。

```sh
source ../.rust-dev/env
export CARGO_TARGET_DIR="$D/booktest" CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=2
cargo test --offline --locked --no-default-features --test renderer_tree --test api_listing --test api_paths --test api_write --test api_doc --test api_book_management
cargo clippy --offline --locked --no-default-features --lib --example renderer_tree_interop --test renderer_tree -- -D warnings
cargo build --offline --locked --no-default-features --example renderer_tree_interop
python3 -B tests/renderer_tree_compat.py
```

脚本比较真实内核与本地桥的创建计划、创建修订、重复 ID 失败、重命名、父子定位、相对插入、排序预览与实施、移动和批量回收。最后单独启动第二个内核读取 Rust 导出结果。文件体积、更新时间、未显式指定的默认排序位置及不同实现的分页缓存令牌不要求逐字相等。
