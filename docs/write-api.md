# 本机写入接口

默认的 `query`、`serve` 和 MCP 保持只读。写入仅影响已有 Obobsang 数据库，原思源数据目录及导入快照不变。建议先将数据库备份到新文件，再在副本试用。

```sh
obobsang-cli backup data.sqlite before.sqlite
obobsang-cli write-routes
printf '%s\n' '{"name":"资料"}' | obobsang-cli write data.sqlite /api/notebook/createNotebook
printf '%s\n' '{}' | obobsang-cli query data.sqlite /api/notebook/lsNotebooks
# 需要恢复时请指定新的目标文件
obobsang-cli restore before.sqlite restored.sqlite
```

HTTP 服务需启用 Cargo 的 `server` 功能。用密码管理器生成随机令牌，保存在未导出的 shell 变量 `OB_TOKEN` 中。令牌应包含 32 到 512 个可见 ASCII 字符，不含空格。启动命令从管道读取首行。

```sh
printf '%s\n' "$OB_TOKEN" | obobsang-cli serve-write data.sqlite 17890
```

仅监听 `127.0.0.1`，允许既有只读接口和下表中的写入接口。客户端应使用 POST，Host 必须与监听的 IPv4 地址和端口匹配，且只能有一个 `Authorization: Token <令牌>` 请求头。服务拒绝带 Origin 的请求。写请求不可附带 URL 查询参数或 Content-Encoding。令牌授予整个数据库的读写权限，请勿通过代理转发或与不受信任的客户端共享。

写入请求体是 UTF-8 JSON 对象，最多 64 KiB。重复键、额外参数、无效类型都会被拒绝。调用方应检查响应的 `code`，成功值为 0，失败时查看 `msg`。命令行退出状态与 HTTP 状态仅表示请求是否执行，不能替代业务结果。

## 接口目录

所有 ID 均为思源原生 ID。表中的方括号表示数组。参数名后带问号代表可选，属于 Obobsang 扩展。

| 路由 | 请求字段 | 行为 |
| --- | --- | --- |
| /api/notebook/createNotebook | name, workspaceNotebook? | 默认新建本地独立本。传已打开的导入本 ID 可在该工作空间新建。返回 data.notebook |
| /api/notebook/renameNotebook | notebook, name, ifName? | 同步更新可安全改名的同 ID 笔记本文档 |
| /api/notebook/openNotebook | notebook, ifName? | 重复打开不改变状态 |
| /api/notebook/closeNotebook | notebook, ifName? | 保留文档和索引。允许关闭唯一打开的本 |
| /api/notebook/reorder | sourceIDs[], targetID, position | 按请求顺序放到目标的 before 或 after，返回 data.changed |
| /api/notebook/changeSortNotebook | notebooks[] | 按数组顺序替换所列笔记本的原有位置 |
| /api/filetree/createDocWithMd | notebook, path, markdown | 按标题路径创建文档和缺失的父文档，返回新文档 ID |
| /api/filetree/renameDocByID | id, title, ifRevision? | 修改普通文档标题 |
| /api/filetree/renameDoc | notebook, path, title, ifRevision? | 使用文档 ID 路径定位 |
| /api/filetree/moveDocsByID | fromIDs[], toID, ifRevision? | 目标为文档或笔记本 ID |
| /api/filetree/moveDocs | fromPaths[], toNotebook, toPath, ifRevision? | 目标为文档 ID 路径或根目录 / |
| /api/filetree/removeDocByID | id, ifRevision? | 仅将叶文档移入回收站 |
| /api/filetree/removeDoc | notebook, path, ifRevision? | 同上，使用文档 ID 路径 |
| /api/attr/setBlockAttrs | id, attrs, ifRevision? | 设置块属性。空字符串或 null 清除对应字段 |
| /api/attr/batchSetBlockAttrs | blockAttrs[] | 每一项的格式同 setBlockAttrs，整批提交 |
| /api/bookmark/renameBookmark | oldBookmark, newBookmark | 在打开的笔记本中精确匹配，拒绝覆盖已有名称 |
| /api/bookmark/removeBookmark | bookmark | 清除打开的笔记本中同名书签，保留文档与块 |

## 兼容边界

- 只对能唯一定位的笔记本、文档和块写入。重复 ID、回收站、已关闭的内容、过期路径和不支持的属性会导致整次回滚。开关接口允许传已关闭的笔记本。排序最多指定 500 本，在同一工作空间重排并重新编号，桌面置顶偏好保持不变。独立本共享一个本地范围。
- `ifName` 是预期旧本名。`ifRevision` 是 Obobsang 内部文档修订整数，适用于单文档操作、只移动一项的请求及每条属性修改。它与思源的标题摘要不同。省略时按事务开始时的数据执行，后提交的同字段写入可以覆盖先提交的值。批量属性编辑中同一文档只产生一次历史修订。
- 创建用 `/计划/周报` 这样的标题路径，最多 128 层。其他路径参数用 `/父文档ID/文档ID.sy` 这样的完整物理相对路径。缺失父文档与最终创建在一个事务内。拒绝目标重名、已有标题中斜杠造成的歧义、受保护的父文档。Markdown 使用本地导入器，不下载资源、不执行脚本，不接受文件协议、脚本协议或上级目录链接。
- 移动一次最多 64 项，拒绝祖先和后代混选、循环、跨工作空间及资源归属不明的迁移。移入回收站时也检查已删除的子文档。没有永久删除、递归删除、块 DOM 替换、外部文件访问、网络转发和脚本执行接口。
- 属性支持 name、alias、memo、bookmark 及普通 custom- 自定义字符串，保留系统字段。一次批量最多 500 个不同的块。批量属性和书签操作限同一工作空间、最多 500 篇文档和 4096 个字段，变更前结构总量最多 64 MiB。书签名最多 1024 个 UTF-8 字节。
- 支持范围按表中请求字段和成功响应核验。对于非法输入、受保护目标和冲突，返回本地拒绝原因，不保证复现原版所有错误码。

## 合成数据验证

原版交叉测试使用临时工作空间，启动本机内核对照上述各路由，再让内核打开 Rust 导出结果、改名并由 Rust 重导。只需提供用于测试的内核程序和应用资源目录，无需用户笔记。

```sh
OBOBSANG_WRITE_KERNEL=../.siyuan-dev/SiYuan-Kernel \
OBOBSANG_WRITE_APP=../siyuanVIP/app \
cargo test --offline --locked --no-default-features --features server \
  --test api_write --test api_write_server -- --include-ignored
```
