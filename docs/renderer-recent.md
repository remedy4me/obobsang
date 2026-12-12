# 思源前端的最近文档、视图状态与文档历史

适配思源 3.9.0-beta.11 桌面浏览器前端。协议来源为原版 kernel/api/storage.go、kernel/model/storage.go、kernel/model/view_state.go、kernel/api/history.go、kernel/model/history.go 及 app/src/search、app/src/history、app/src/layout/dock。沿用 AGPL-3.0-or-later 许可。

## 宿主接入

```rust
let recent = obobsang::renderer_recent::RendererRecent::new(profile)?
    .with_file_tree(&conf["fileTree"]);
let result = recent.handle(&notes, path, &args);
```

传入当前配置目录和指向该目录下 notes.sqlite 的 Store。允许只读 Store。with_file_tree 可省略，默认每类 32 项并隐藏笔记本文档。path 为完整 API 路径。命中时返回 Some(Result)，其中成功值是完整的 code、msg、data 对象。未知路由返回 None，宿主继续分派。此模块只供本地 Tauri 宿主使用，不能开放为外部 HTTP 写入接口。

## 记录与隔离

- 最近打开同时记浏览，浏览保留上次打开时间，两者都会清除关闭时间。关闭与批量关闭单独计时。created、updated 对全部可见结构化文档排序，清空最近访问不会清除这些文档。访问按秒存储，同秒按辅助序号打破平局。标题、图标从当前文档读取，只显示 Unicode 十六进制图标。
- 大纲只接收 expandIds 并核对文档归属。反链服务支持展开、折叠类型及阅读位置。仅接受原版服务已使用的键。单次更新最多 1000 项、256 KiB，同一字段先更新再移除。大纲和反链状态各保留最近 2000 条且各不超过 16 MiB。
- 搜索条件按名称覆盖、按初次保存顺序列出。支持文本、查询语法和正则的保存与回读。不会执行查询。SQL、语义检索和非原生 ID 范围不接受。条件存储上限为 512 条、合计 4 MiB。关键词历史归前端 localStorage 处理。
- 辅助数据库 renderer-recent.sqlite 在配置目录创建，绑定资料库文件身份。拒绝跨目录、符号链接、硬链接及数据库替换后的旧记录。辅助库包含明文搜索条件和阅读状态。最近访问只存标识、时间及排序信息。关闭笔记本后，隐藏对应文档、视图状态、历史和受范围限制的搜索条件。同名隐藏条件不可被改写。关闭操作不会清除先前已保存的普通笔记本数据。加密会话不使用此通道。

## 历史兼容范围

支持 searchHistory、getHistoryItems、getDocHistoryContent、getDocHistorySnapshots。使用已明确导入的 native_history、现有本地结构化修订和可选的 renderer_doc_bin 删除记录。仅从当前授权数据行匹配历史路径，绝不按前端路径读文件。保留原版日期分组、每页 32 项和 30 天的默认搜索窗口。原版归档路径重复或文档归属冲突时跳过。查看删除历史仅列出当前批次仍可定位、版本一致的根文档。回滚删除由文档树模块处理。

- 历史搜索按文档名、标题和正文、或精确 ID 限定。文本按空白分词后做字面子串匹配，大小写转换沿用 SQLite 的 ASCII 规则。未实现原版完整 FTS 分词、附件及 AV 历史。
- 本地修订的时间取存档行自身的更新时间，路径是仅用于定位修订的虚拟键。回读走原前端 isLargeDoc 文本视图，内容为历史正文投影。无主动 HTML、脚本、外部资源或高亮。快照字段返回空关联，未解密仓库或扫描用户文件。未提供普通历史写入、恢复和清理。

## 离线核验

```sh
source ../.rust-dev/env
cargo test --offline --locked --no-default-features --test renderer_recent
cargo build --offline --locked --no-default-features --example renderer_recent_probe
python3 -B tests/renderer_recent_native.py "$CARGO_TARGET_DIR/debug/examples/renderer_recent_probe"
```

Linux 对照测试需要 libseccomp、同级 siyuanVIP/app 和 .siyuan-dev/SiYuan-Kernel。在禁止主动外连的原版内核中创建临时文档和历史，生成独立样本，比较 45 个请求并检查源文件不变。对访问时间只检查时间字段存在性与正值，对纯文本历史预览检查正文和文档 ID。两次创建间隔超过一秒，避免原版在同一历史目录重复加入先前记录。
