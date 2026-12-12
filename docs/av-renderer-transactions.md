# 原版编辑器的数据库事务

原版 Protyle 向 `/api/av/renderAttributeView` 请求渲染结果，编辑时通过 `/api/transactions` 发送操作。这里的写入方法只供应用内部调用。通用 CLI 查询及回环只读服务仍不能通过该路由修改数据库。

## 集成顺序

1. 宿主调用 `Store::renderer_av_render(body)`，得到完整的思源 JSON 响应与同一快照的资源版本。在宿主中保存后者，确保该版本属于这个窗口和数据库。工作空间或载体改变时清除旧记录。
2. 从 `transactions[].doOperations[]` 识别数据库请求。通常使用 `avID`，而 `setAttrViewName` 使用 `id`。不要把客户端提交的任意 ID 或版本当作授权。一个请求只修改一个已加载的数据库。
3. 调用 `Store::renderer_av_transactions_for(av_id, body, expected_revision)`。只有在成功时更新宿主保存的版本，并向原版前端返回第一个返回值。冲突时重新读取，避免使用新版本强行重放旧操作。
4. 对成功的 `setAttrViewBlockView`，宿主按数据库 ID 和载体 `blockID` 记录会话选择 `id`。下一次读取或视图操作未指定 `viewID` 时使用此选择。显式视图优先。此操作单独执行不会改变资源版本。伴随的 `doUpdateUpdated` 仅校验载体和时间戳并回显，不修改笔记文档。

原版窗口中，打开文档和渲染数据库时传入同一 Protyle 会话。宿主在 [Editors](../src/api/renderer.rs) 记录实际打开的文档和数据库载体。预览、后台查询、另一个标签的读取及普通段落的 `custom-avs` 不授予写权限。Linux 实测双击作者字段、全选、输入普通英文、按回车、重新启动，原版表格与资源记录均保留新内容。添加条目仍须复测默认值、插入和重启。

## 能力和限制

- 在一个 SQLite 写事务内顺序处理。已存单元格按行、列和非空值 ID 校验。支持独立标题、纯文本、链接、电话、邮箱、数字、复选框、已有选项和日期的普通值，以及 `updateAttrViewCells` 批量输入。支持原版文本编辑器随普通文字附带的单段 Kramdown 源，核对正文和两个原生属性标记后保留。复杂富文本、绑定标题、关联和公式结果拒绝覆盖。
- 支持独立行插入、移动和安全移除，普通字段新增、改名、移动、隐藏、宽度、冻结、换行和安全删除，数据库改名，普通排序及支持的筛选。插入沿用前端的行 ID，按视图筛选生成初值。已有分组、层级、未识别的配置或跨库引用可能导致拒绝。排序仅支持文本类、主键、数字和复选框。
- 删除复用本地编辑器的依赖检查。任何操作出错则整批回滚。导出当前版本包含修改，原始快照保留导入内容。属性和资源版本不会自动转换为文本编辑的历史版本。
- 一次最多 64 个事务、256 个操作（含撤销描述）、4 MiB 请求。撤销描述仅校验并回显。此模块没有实现原版内核的独立撤销栈。暂不支持混合文档与数据库修改、跨库写入、双向关系、自动化、复杂视图重排或修改选项定义。

## 独立复验

使用同级目录的原版内核和应用文件。脚本使用临时合成工作空间，逐步比较 20 组事务原始响应和渲染结果，再用原版内核回读 3 份导出快照并继续编辑。只归一化生成的单元格 ID 和运行时时间戳，并验证格式。

```sh
cargo build --locked --offline --no-default-features --example renderer_av_write
python3 -B tests/renderer_av_write_native.py
cargo test --locked --offline --no-default-features --test api_av --test av_row_flow --test av_field_change
```
