# 原版文档导航与本地回收

读写均经 `Store::renderer_tree`。本轮没有改动常规 HTTP、CLI 或插件的写入路由。授权、配置启动和文件树刷新见[文件树协议](renderer-tree.md)。前端直接使用原版界面，文档树的置顶与块书签是两件事。块书签留给独立的属性接口。

## 置顶文档

- `/api/filetree/updatePinnedDocs` 使用原版的 ids、action、targetID 和 after。pin 去重后按请求顺序插入最前，或放到指定置顶项之前或之后。unpin 可从已关闭的本中取消。指向本次选择的定位目标按原版不做变更。成功返回 null，可向 filetree 广播 pinnedDocsChanged。
- `getPinnedDocs` 使用当前层级定位，保留关闭本的不可用占位。可置顶普通文档和已验证的笔记本同 ID 根文档。置顶不会更改文档排序。移动更新所属本，回收文档或笔记本时移除对应入口，还原不自动重新置顶。
- 每个工作空间的 storage/pinned-docs.json 独立。本地独立本共用当前窗口可见的置顶列表，单本导出时仅写入该本的条目。原始导入文件及原始快照不改写。当前覆盖保存在 renderer_pin_state，当前导出应用覆盖。跨工作空间的一次操作、重复或无效存储、含无法保留的扩展键、超过 16 MiB 或 10 万项的配置会拒绝写入。

## 日记与排序

- 原版 Ctrl+N 继续使用 planDocCreate 与 createDocByParent。日记使用 `getDailyNoteInfo` 和 `createDailyNote`。省略日期按当前本地时间及模板路径创建或复用。显式传入 YYYY-MM-DD 时优先查日记标记，再查路径。原有正文不会重套模板。成功响应为含 id 的对象，桌面层可以重新定位并刷新文件树。仅使用既有离线安全模板子集。歧义选择重试、未生成原生结构的旧父文档及超过七层的新日记路径不写入。
- `setDocSortMode` 的 id 必须是普通文档。sortMode 接受 0 至 14 的整数，null 表示继承。写入 custom-sy-subdoc-sort-mode，响应含路径、声明值及继承后的有效值。原有属性和富内容保留。
- `reorderDocs` 支持 respectSort=true 的手动目标目录。跨目录时先调用既有 moveDocs 的层级及附件校验，再应用顺序。preview=true 执行同一套检查，外层事务回滚，不留文档版本、移动结果或置顶变化。正式提交重新校验，全部成功才落库。更改已有自动排序规则需要用户单独设置，拖放不会自动清空规则。

## 子树回收和历史

- `removeDoc` 与 `removeDocs` 按当前物理 ID 路径解析，不读取系统文件。最多 64 个不重叠根、共 4096 篇活动文档、128 MiB 原生结构。跨工作空间、重叠选择、隐藏或不可识别文档和过期路径会拒绝整批操作。删除确认和引用提示仍由原版前端执行。未解除的引用会暂时失效，还原原 ID 后可再次定位。
- 每个被选根对应一个可恢复项。renderer_doc_bin 存储行、父级、版本和批次键，正文继续保留在 notes 中，既有回收项不会跟随恢复。删除路径只接受历史列表中的原始键，形如 `/history/deleted-<随机批次>-delete/<本ID>/<根ID>.sy`。不将它拼接到磁盘路径。历史读取模块只列 note=root 的行。每次还原一个根及同批次的全部子项，拒绝部分过期、目标父级失效、非空同名冲突和重复提交。
- `/api/history/rollbackDocHistory` 另支持原版历史面板列出的本地版本路径 `/history/local-<行>-<版本>-update/<本ID>/<文档ID>.sy`。按完整路径、原生 ID、块冲突及引用检查还原并保留当前版本。请求没有当前窗口的编辑版本，调用者需先刷新或提交未保存内容。导入的外部历史文件仍应走已有的历史比较和令牌确认。不存在从任意文件恢复的通道。

## 验证

沿用文件树文档的独立目标目录。兼容脚本用两个独立临时空间启动原版内核，比较置顶、定位重排、子级排序、跨层拖放预览和实施、移动、日记复用和子树回收，再从 Rust 导出结果验证日记路径和剩余置顶。恢复、快照保真及失败回滚由 Rust 合成测试验证。

```sh
cargo test --offline --locked --no-default-features --test renderer_nav --test renderer_tree --test renderer_books --test api_listing --test api_daily --test moves --test native_history
cargo clippy --offline --locked --no-default-features --lib --test renderer_nav --test renderer_tree -- -D warnings
cargo build --offline --locked --no-default-features --example renderer_tree_interop
python3 -B tests/renderer_nav_compat.py
```
