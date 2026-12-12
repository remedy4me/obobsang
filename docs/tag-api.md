# 批量属性、标签和指定块替换

以下示例只操作导入后的本地副本。先参考[本机写入接口](write-api.md)备份数据库。除批量读取属性外，下列路由均需要显式启用写入，包括两种预览。默认的 `serve` 会对这些写路由返回 HTTP 403。脚本应检查响应的 `code`，成功时为 0。

## 批量读取属性

```sh
printf '%s\n' '{"ids":["20261027110101-para001","20261027110103-para002"]}' |
  obobsang-cli query data.sqlite /api/attr/batchGetBlockAttrs
```

`data` 以块 ID 为键。属性解码方式同 `getBlockAttrs`，包括本地备注等私有字段。请勿将服务作为公开发布接口。仅查打开的笔记本，忽略回收站、无效和不存在的 ID，重复请求合并。每次最多 500 个字符串，结果预算 16 MiB。若同一块 ID 对应多篇活动文档，则拒绝整个请求。

## 标签

下表为独立请求示例。成功的写操作返回 `data: null`，预览返回可清理的数据库集合列表。当前仅支持已确认无需清理的空列表。

| 路由 | JSON 请求体 |
| --- | --- |
| /api/tag/renameTag | `{"oldLabel":"阅读","newLabel":"读书"}` |
| /api/tag/reorderTag | `{"label":"读书","target":"笔记","position":"before"}` |
| /api/tag/removeTag | `{"label":"读书","ifRevision":3}` |
| /api/tag/previewTagRemoval | `{"labels":["读书","笔记"]}` |
| /api/tag/removeTagWithCollections | `{"label":"读书","collections":[]}` |
| /api/tag/batchRemoveTag | `{"labels":["读书","笔记"],"collections":[]}` |

- 作用于同一个导入工作空间中打开的文档。重命名和删除检查原生笔记本与块 ID。涉及多个工作空间、无匹配项、受保护内容或陈旧版本时整批拒绝。缺少匹配的删除预览返回空数组。文档变更、历史、索引和排序放入同一事务。可选的 `ifRevision` 仅适用于命中单篇文档的重命名或删除。
- 标签按完整路径区分大小写，每项最多 1024 个 UTF-8 字节。重命名包含后代，删除按指定路径精确匹配，保留子标签。排序只支持同级 `before` 或 `after`，可用 `/api/tag/getTag` 配合 `{"sort":6}` 查看。排序独立于正文历史。
- `previewTagRemoval` 和 `removeTagWithCollections` 接受 `label` 或 `labels` 二选一。数组限定 1 至 100 项，重复标签去重。暂不支持按块提交 `changes` 或清理数据库行。要求 `collections` 的两条路由必须显式传空数组。
- 重命名、删除和有命中的预览会检查工作空间内的本地数据库视图文件。发现自动化规则、自动收集行标记、无法判定的配置或超限文件时，即便规则可能与本次标签无关也会拒绝。单个数据库视图文件最多 16 MiB，累计最多 64 MiB。单次最多修改 500 篇、4096 处标签，修改前文档结构合计最多 64 MiB。

## 单文档指定块替换

**只在 Obobsang 上使用以下预览命令。** `preview` 和 `ifRevision` 是本地扩展。向其他内核发送相同请求可能会直接修改正文。

```sh
printf '%s\n' '{"k":"预算","r":"预估","ids":["20261027110103-para002"],"replaceTypes":{"text":true},"method":0,"preview":true}' |
  obobsang-cli write data.sqlite /api/search/findReplace
```

预览给出 `data.rootID`、`data.revision` 和 `data.blocks`。每个有变化的块含 `id` 与匹配数 `count`。核对结果后，请填入实际返回的修订号再提交。例如，若返回 3，可运行

```sh
printf '%s\n' '{"k":"预算","r":"预估","ids":["20261027110103-para002"],"replaceTypes":{"text":true},"method":0,"ifRevision":3}' |
  obobsang-cli write data.sqlite /api/search/findReplace
```

- `ids` 必须有 1 至 500 个原生块 ID，去重且限定同一篇文档。只支持由普通 `NodeText` 组成的段落和标题。混合富文本、引用、代码、链接、公式和文档根标题均会拒绝。缺失块、跨文档或本地正文与结构不一致会取消整批操作。
- `method` 可省略或取 0、1。对已选块按原版默认行为执行不区分大小写的字面替换。按文本节点匹配，不跨节点，不执行查询、SQL 或正则表达式。仅允许开启 `replaceTypes.text`。空选区不会扩展到全库。
- 查找串 1 至 1024 个 UTF-8 字节，替换串可为空，最多 8192 字节。至多匹配 10 万次，替换串展开合计最多 8 MiB，最终仍受文档上限约束。无实际变化时不写历史。提交成功返回 `data: null`。

## 合成数据验证

在项目根目录执行。两个测试均在临时目录中生成样本，不需要用户的工作空间。

```sh
cargo build --locked --offline --no-default-features --features server \
  --bin obobsang-cli --example api_fixture
PYTHONDONTWRITEBYTECODE=1 python3 tests/api_tag_native.py \
  --kernel ../.siyuan-dev/SiYuan-Kernel --app ../siyuanVIP/app
OBOBSANG_WRITE_KERNEL=../.siyuan-dev/SiYuan-Kernel \
OBOBSANG_WRITE_APP=../siyuanVIP/app \
cargo test --locked --offline --no-default-features --features server \
  --test api_tag_write --test api_write --test api_write_server \
  --test tag_api --test tag_batch --test tag_order --test api -- --include-ignored
```

专项脚本比较原版内核与命令行的 56 份完整响应，包括无效属性请求、两种标签排序、改名与移除后的实际标签树，以及替换后多个块的文本。往返测试另由原版内核重新打开 Rust 导出结果。原版对照基准为 SiYuan 3.9.0-beta.11。明确拒绝的请求不保证与原版错误码相同。
