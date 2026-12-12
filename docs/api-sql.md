# 块查询与嵌入预览

这三个接口共用现有 CLI 和带令牌的回环 HTTP 服务。它们仅查询当前已打开的原生文档，不更新搜索索引，不运行文档里保存的 SQL、脚本或模板。

| 路径 | 请求 | 返回 |
| --- | --- | --- |
| `/api/query/sql` | `stmt`，可选 `mode` | 成功时除 code、msg、data 还有 limit、truncated。data 是对象数组。 |
| `/api/search/getEmbedBlock` | `embedBlockID`、`includeIDs` | 按 ID 顺序去重，忽略不可见、缺失、非标准 ID 和查询嵌入块。 |
| `/api/search/searchEmbedBlock` | `embedBlockID`、`stmt`、`excludeIDs` | 从完整块行中筛除指定 ID 和查询嵌入块，再生成预览。请使用 `SELECT * FROM blocks`。仅返回 ID 或聚合值的查询没有预览项。 |

## 用法

命令行 `obobsang-cli query 数据库路径 /api/query/sql` 从标准输入读取一个 JSON 对象。以下请求也可直接作为 HTTP POST 的 JSON 请求体。

```json
{"mode":"readonly","stmt":"SELECT id,content,hpath FROM blocks WHERE type='p' AND content LIKE '%计划%' ORDER BY updated DESC,id LIMIT 20"}
```

```json
{"stmt":"SELECT r.block_id,b.content FROM refs r JOIN blocks b ON b.id=r.def_block_id ORDER BY r.block_id"}
```

```json
{"embedBlockID":"20261027110101-para001","stmt":"SELECT * FROM blocks WHERE type='h' ORDER BY id LIMIT 5","excludeIDs":[],"breadcrumb":true,"headingMode":1}
```

最后一个请求使用 `/api/search/searchEmbedBlock`。两个嵌入接口都返回 `data.blocks[]`，每项包含 block、blockPaths 和 allowChildOperation。标题模式 0 显示标题和下属可见块，1 仅显示标题，2 仅显示下属可见块。breadcrumb 默认为 false。沿用原版字段含义，block.content 是经过现有安全渲染器处理的 BlockDOM，block.markdown 在此处存放静态文本。allowChildOperation 只标识直接按 ID 引用的容器，不授予写入权限。嵌入查询没有自动执行和后台回写。未支持的 BlockDOM 结构可能令整次预览失败。

Rust 界面可以直接调用 `Store::query_sql(&self, statement: &str) -> Result<obobsang::api::SqlPage>`，读取 `data: Vec<serde_json::Value>`、`limit: usize`、`truncated: bool`。该方法只返回标量行，展示时应按普通文本处理。需要嵌入预览时可调用 `Store::api` 对应路径。每次都生成新投影，适合在用户显式发起查询后于后台任务执行。

## 查询范围

业务库只执行固定查询，使用现有可见性视图及单次 SQLite 读快照。查询覆盖未关闭、未进回收站、非加密且具有原生结构和有效根 ID 的文档，跳过同 ID 笔记本文档和普通文本草稿。公开本的查询范围是全部可见本。原版 notebook 字段还用于加密库路由，这里不连接加密库，也不把这个字段当作权限凭据。可使用 `WHERE box='…'` 筛选公开本。

| 内存表 | 字段与差异 |
| --- | --- |
| blocks | 21 列，按原版顺序为 id、parent_id、root_id、hash、box、path、hpath、name、alias、memo、tag、content、fcontent、markdown、length、type、subtype、ial、sort、created、updated。parent_id 包括标题层级。path 和 hpath 为逻辑路径。 |
| refs | id、def_block_id、def_block_parent_id、def_block_root_id、def_block_path、block_id、root_id、box、path、content、markdown、type。读取 TextMark 块引用。关闭或丢失目标时保留来源文档本身存储的锚文本和目标 ID，但不补出目标路径或父级。 |
| attributes | id、name、value、type、block_id、root_id、box、path。包含 custom-*、name、alias、memo、bookmark、fold、heading-fold、style 块属性，未投影行内属性。 |
| spans | id、block_id、root_id、box、path、content、markdown、type、ial。覆盖 TextMark 和图像。 |

辅助表行 ID 是临时标识，不能替代持久块 ID。IAL 字段顺序、复杂富文本、公式、容器 Markdown、旧格式引用、OCR 拼接、嵌入结果文本、数据库关联和复杂属性的哈希可能有差异。hash 适合查询展示，不应作为写入的版本凭据。没有迁移原版搜索数据库的私有表、附件正文、历史、插件数据和 SQLite 系统表。

## 语法与安全限制

- 只接受一条 SELECT。mode 缺省、空串、null、readonly 都强制只读。multiple 不可用。支持列、别名、星号、比较、AND、OR、IS NULL、BETWEEN、IN、EXISTS、LIKE、DISTINCT、GROUP BY、HAVING、ORDER BY、LIMIT 和 OFFSET 的常用形式。支持一层 IN 或 EXISTS 子查询。允许一次显式 JOIN 到 blocks 唯一 ID，ON 两侧须用表名或别名限定。
- 可用函数有 count、sum、min、max、avg、total、length、lower、upper、substr、trim、ltrim、rtrim、coalesce、ifnull、nullif、instr、abs、round。仅 count 支持单列 DISTINCT。LIKE 右侧限短字符串字面量，最多两个百分号。仅支持直接、简单的字段和函数表达式。建议为计算结果写明 AS 别名，原版 SQL 重写产生的默认列名可能不同。
- 不支持 CTE、复合查询、笛卡尔积、窗口函数、任意表达式、参数绑定、用户函数、扩展、时间和环境函数、PRAGMA、事务命令、附加库、文件操作和写入。错误会返回非零 code，超出子集的错误文本可能与原版不同。
- 每个请求在独立 `:memory:` 连接上生成投影。临时存储强制使用内存，关闭可信架构、双引号字符串和自动索引，启用 defensive 模式。填充完毕后删除中间映射、开启 query_only、注册 SQLite authorizer 白名单、限制语句资源，再准备用户 SQL。校验只读属性并拒绝 EXPLAIN 和绑定参数。业务库连接与查询执行器隔离。失败、超时或完成后都会销毁投影。
- 语句最多 8192 字节、384 个词法单元、12 层括号。单篇结构上限 2 MiB，累计 64 MiB。投影最多 75000 行，估算 24 MiB，主库页上限 32 MiB，单个值或记录上限 256 KiB。构建预算 5 秒，查询 VM 预算约 400 万步或 750 毫秒，分段检查，非进程级硬实时保证。结果约 4 MiB，嵌入预览约 8 MiB。上述数字不含程序和解析器自身开销。
- 无外层 LIMIT 时返回前 64 行，检测多出的一行并设置 truncated。显式 LIMIT 成功时 limit 为 0 且 truncated 为 false，行数与偏移之和最多 256。超限报错，不静默返回不完整投影。includeIDs 与 excludeIDs 各最多 500 项。

## 复现

在仓库根运行。对照脚本只向原版发送临时合成数据上的查询和请求校验样本。安全拒绝用例仅在 Rust 上运行。

```sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
export PYTHONDONTWRITEBYTECODE=1
cargo build --offline --locked --no-default-features --features server --bin obobsang-cli --example api_fixture
cargo test --offline --locked --no-default-features --features server --lib api::sql::
cargo test --offline --locked --no-default-features --features server --test api_sql
python3 tests/api_sql_native.py
python3 tests/api_sql_stress.py
```

SiYuan 3.9.0-beta.11、Rust CLI 和带令牌 HTTP 逐字段对照 218 次，包含 SQL 124 次、按 ID 预览 44 次、查询预览 50 次。辅助表随机 ID 校验格式与唯一性，IAL 属性按键值比较，DOM 按标签、属性与文本比较。矩阵导出为 `api_sql_native.CASES`。参见[全量清单核对](api-av.md#复现和清单核对)。

Linux 压力脚本生成 10000 篇小文档和 20000 个块，分别启动新的 CLI 进程。一次本地调试构建测得计数 0.538 秒、峰值 RSS 29.09 MiB，LIKE 筛选排序取 3 条 0.589 秒、29.01 MiB。测量包含每次新建投影，不计导入过程。真实笔记大小和嵌套程度会改变耗时和内存，不能据此推断桌面进程常驻内存。
