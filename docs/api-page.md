# 文档加载与反链上下文

四条只读路由可通过本机 CLI 的 `query` 或已鉴权的回环 HTTP 服务访问。它们读取当前数据库中打开的笔记本，排除回收站和已关闭的内容。数据目录、导入快照和编辑历史均不会被修改。

## 文档分页

```sh
printf '%s\n' '{"id":"20261027110100-doc0001","mode":0,"size":32,"includeDocInfo":true}' |
  obobsang-cli query data.sqlite /api/filetree/getDoc
```

把示例 ID 替换为原生文档或块 ID。提供 `notebook` 时必须与目标所在本一致。`data.content` 是本机 BlockDOM，`data.path` 是思源逻辑路径，`reqId` 原样回传。可选 `includeDocInfo` 返回根文档信息。解释返回值时注意以下规则。

| mode | 起点和方向 |
| --- | --- |
| 0 | 文档从定位点向下加载。普通块只返回自身，标题还带下级内容 |
| 1 | 从定位块的前一个块向上取，结果按正文顺序排列 |
| 2 | 从定位块的后一个可见块向下取 |
| 3 | 同时向前和向后加载，包含可见的定位块 |
| 4 | 传文档 ID 从末尾向上取，传块 ID 从该处向上取 |

- `size` 是加载阈值。原版在加入块之后才判断是否超过阈值，因此不能按返回数量判断还有没有下一页。默认 102400，允许 0 至 102400。`eof` 遵循各个模式的原版边界语义，上下翻页时表示当前定位点已在边缘。不能将其当作全局游标。
- `index` 允许 0 至 1000000。文档定位优先使用从 1 开始的顶层序号，回退和非文档块定位还要计算行内节点。输出的 `data-node-index` 可能从 0 开始。`blockCount` 包含被折叠标题隐藏的顶层块。模式 0、3 返回已启用的标题编号。
- 动态滚动使用原版默认阈值 192。支持成对传入顶层 `startID` 和 `endID`，长文档按包含两端的窗口读取，并跳过被折叠内容。找不到起点时回退到所选模式。
- 模式 0 支持 `isBacklink:true` 的普通段落或标题展开，不接受非空 `originalRefBlockIDs`。普通搜索支持单个字母、数字或汉字组成的连续词，最多 1024 个 UTF-8 字节。传 `query` 和 `queryMethod:0`，可用 `highlight:false` 关闭高亮。仅匹配普通文本节点，不跨节点、不搜索属性，也不支持查询语法、正则、SQL 或类型过滤。
- 仅渲染现有安全 BlockDOM 支持的结构。拒绝执行嵌入查询、脚本、远程资源或任意 HTML。页内 DOM 限 8 MiB、20000 个块、40 层嵌套，文档最多 100000 个顶层节点。实时引用计数沿用现有受限反链查询。渲染时生成的计数和高亮不会写回文档。
- 与本机 `getBlockDOM` 一样，文档页可含块属性和私人备注。只适合受信任的本地用户。服务不模拟发布站点的密码、访客权限或同步状态。

## 反链与未链接提及

| 路由 | JSON 请求体示例 |
| --- | --- |
| /api/ref/getBacklinkDoc | `{"defID":"20261027110103-para002","refTreeID":"20261027110200-doc0002","keyword":"子"}` |
| /api/ref/getBackmentionDoc | `{"defID":"20261027110100-doc0001","refTreeID":"20261027110400-doc0004","keyword":""}` |
| /api/ref/getGlobalBacklinks | `{"id":"20261027110100-doc0001","sort":1,"containChildren":true}` |
| /api/ref/getGlobalBacklinkContexts | `{"id":"20261027110100-doc0001","sort":1,"containChildren":true,"snapshot":"替换为前一请求的 snapshot","ids":["20261027110201-para006"]}` |

前两条需要定义块、来源文档和关键词。使用 `keyword:""` 不额外筛选。默认包含子块且开启高亮，可传 `containChildren:false` 或 `highlight:false`。反链的 `blockSort` 支持正文顺序 0 和锚文本自然升降序 1、2。沿用列表的日记、排除笔记本、排除自身和定义块筛选，暂不支持按数据库列过滤。

- `data.revision` 可作为同一路由下一次请求的 `knownRevision`。命中时 `unchanged:true`，两种内容列表与关键词均为 null。条目版本以 `bci1:` 开头，整组版本以 `bc1:` 开头。版本包含渲染后的 DOM，属性顺序不同时可能需要重新取一次内容。
- 全局上下文必须复用全局列表的同一查询条件与本机快照。查询时重新校验可见来源、顺序和快照有效期（5 分钟）。过期返回 `expired:true` 和空数组。每次最多 20 个 ID，按请求顺序去重，混入任何快照外的 ID 会整批失败。不能混用原版与本机的快照。
- 支持普通段落和标题，支持文档或标题下首段为纯引用的常见上下文归并。全局结果保留请求的来源块 ID 并带面包屑。反链发现与全文索引的只读范围一致，渲染前移除块备注。普通文本可高亮，富文本内部、动态锚、复杂列表父级归并、数据库目标和虚拟引用暂未完整还原。
- 上下文每次上限 500 项，DOM 与路径合计约 8 MiB。未链接提及沿用现有索引的候选上限 64 项，不保证与大型库中的全部匹配等价。来源文档逐篇读取，内容不会写入快照。

## 复核

测试只生成临时样本。以下命令在项目根目录运行，使用相邻的 SiYuan 内核程序和应用资源，路径也可分别用 `--kernel`、`--app` 指定。

```sh
cargo build --offline --locked --no-default-features --features server \
  --bin obobsang-cli --example api_fixture
PYTHONDONTWRITEBYTECODE=1 python3 tests/api_page_native.py
PYTHONDONTWRITEBYTECODE=1 python3 tests/api_native.py --http
cargo test --offline --locked --no-default-features --features server \
  --test api_page --test block_dom --test graph_navigation --test api_refs \
  --test api_navigation --test api_order --test api_outline --test api
```

专项脚本逐字段比较 348 个响应，涵盖 230 块长文档、折叠标题、列表定位、关键词、反链版本复用、首段纯引用和未链接提及。文档页 HTML 仅消除 Go 属性顺序差异，比较标签、属性值和文本。反链条目直接比较 DOM 和版本。原版基准为 SiYuan 3.9.0-beta.11。
