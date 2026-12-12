# 文档规划、标题预览和块查询

以下 16 条路由可通过 CLI 的 `query` 及已鉴权的本机 HTTP POST 使用。只读查询使用当前可见的导入本及最新 SQLite 文档。关闭本、回收站、找不到或有歧义的来源不能充当授权。即使原版普通库忽略了部分 `notebook` 字段，这里的指定范围也不能用来读取另一笔记本。逻辑路径从文档 ID 和当前层次计算，响应不提供宿主机文件位置。

## 定位新文档

先以 `notebook` 和 `purpose` 获取目标，再将 `data.revision` 作为 `targetRevision` 传给规划接口，配置变动时会收到错误。有效用途是 `document`、`reference` 或 `dailyNote`。

```sh
printf '%s\n' '{"notebook":"20261027110000-box0001","purpose":"reference"}' |
  obobsang-cli query notes.sqlite /api/filetree/getDocCreateTarget
printf '%s\n' '{"notebook":"20261027110000-box0001","purpose":"reference","contextID":"20261027110100-doc0001","title":"阅读记录","id":"20261027110300-missing"}' |
  obobsang-cli query notes.sqlite /api/filetree/planDocCreate
```

示例使用合成测试的 ID。计划不分配持久资源，不创建目录或文件。计划中的新 ID 仅供本次预览，不构成写权限或文件名预留。

|路由|行为和差异|
|---|---|
|`/api/filetree/getDocCreateTarget`|返回版本 1 路径或版本 2 的结构化目标、正文模板逻辑名称及配置摘要。读取笔记本级配置，使用默认全局设置。跨本目标必须在同一工作空间并且可见。版本 2 支持 notebookRoot、context、document 锚点。|
|`/api/filetree/getDocCreateSavePath`|返回 box、path、docCreateTemplatePath。只支持旧式路径。遇到结构化配置提示改用 getDocCreateTarget。无效笔记本直接失败。|
|`/api/filetree/getRefCreateSavePath`|同样解析引用建文档路径，返回 box 和 path。跨本路径转换为从目标本根开始。拒绝上级目录、网络 URL、未知模板表达式。|
|`/api/filetree/getShorthandSavePath`|按未设置全局速记覆盖的默认行为处理，返回当前有效本和空相对路径。未导入思源用户级速记偏好。|
|`/api/filetree/planDocCreate`|输入还需未使用的 id，可选 contextID、title、placement、reuse、date、time 和 targetRevision。支持直建子文档、祖先解析、同名复用、待建父级、名称条件及父级版本。发生歧义时拒绝，不处理 ancestorChoices 或返回交互候选。调用 resolveDocPath 可先确定具体父级。仅查询当前资源中是否有正文模板，不打开或执行模板，不探测外部文件冲突。|

路径模板只会展开形如 `{{now | date "2006-01-02"}}` 的安全日期表达式。结构化目标将父标题逐项解析，标题中的斜杠仍为文本。日历采用本地时间，RFC 3339 输入使用给定墙钟时刻，夏令时歧义可导致拒绝。计划默认最多七层，标题最多 512 字符。对不支持的配置或模板，客户端应显示错误并允许用户另选父级。

## 预览标题变更

```sh
printf '%s\n' '{"id":"20261027110100-doc0001","source":1,"target":2,"withSubheadings":true}' |
  obobsang-cli query notes.sqlite /api/block/getDocHeadingLevelTransaction
```

这些 API 都没有执行事务的步骤。预览提供可比对的 doOperations 和 undoOperations，标题所在文档、折叠状态与历史保持不变。每次计划最多 4096 对操作，序列化操作预算为 16 MiB。依赖[本地 BlockDOM 子集](../BLOCKDOM.md)，不执行嵌入查询、读取远程资源或执行文档脚本。HTML 属性顺序可能不同。

|路由|行为和差异|
|---|---|
|`/api/block/getHeadingChildrenDOM`|传标题 id，返回标题和覆盖范围的 BlockDOM。默认移除折叠属性，removeFoldAttr 为 false 时保留并标注 parent-heading。非标题或未找到返回空字符串。|
|`/api/block/getHeadingLevelTransaction`|传 id 或 ids、level。选择须同物理父级、同标题等级。连带修改下级标题，限制在 1–6 级，所选折叠标题会有展开和撤销步骤。不生效时可返回 null。|
|`/api/block/getDocHeadingLevelTransaction`|传根文档 id，可选 notebook、source、target、withSubheadings。省略级别时仅统计，返回每级数量、连同子标题的数量和文档标题。完整转换保留折叠状态并附带 headingBatchRootID。|
|`/api/block/getHeadingFoldTransaction`|传 id 与 scope。children 处理直接下级，已折叠时展开自身。siblings 处理同语义父标题且等级相同的标题，保留原版逆序操作。|
|`/api/block/getHeadingDeleteTransaction`|预览本节删除与恢复，撤销记录父块、前一块以及折叠区的 ignoreProcess。没有删除写入。|
|`/api/block/getHeadingInsertTransaction`|为本节顶层块生成临时新 ID 并返回插入与撤销操作。新 ID 不持久化。内部嵌套块 ID 不做全库重映射，客户端不能将预览当成可重复导入的文档。|

## 检查引用和导航

|路由|行为和差异|
|---|---|
|`/api/block/checkBlockRef`|默认 scope 为 blocks，ids 必填。exactIDs 和 deletedIDs 必须是其子集。容器展开物理子块，标题后跟的同级块不作为物理子块。documents 接受当前逻辑 paths 并包含子文档，notebook 接受 notebook。排除同时选中的引用来源，删除检查还会考虑仍在使用的数据库绑定。只对当前可见集合生效，不能据此授权删除。|
|`/api/block/getOrderedListContinueStart`|传有序列表 id，向前查找同一容器中的上一有序列表，按最后列表项序号计算 start。没有可续编号、空项或超过 999999999 时 found 为 false。|
|`/api/block/getRefIDsByFileAnnotationID`|传标注本身的标准 id。读取正文中 file-annotation-ref 标记，匹配可选查询或片段后缀，按源块去重。只检查标记，不读取 PDF。旧式非标准 ID、附件文件路径不匹配。|
|`/api/block/getDOMText`|传 dom，支持纯文本及可安全解析的段落、标题、代码、公式 BlockDOM，仅处理首块。最大 1 MiB。混合 HTML、任意脚本和需要加载资源的类型不尝试浏览器渲染。|
|`/api/ref/getBacklinkDatabases`|传目标块 id，可选 notebook、keyword、containChildren、sourceFilter。复用本地全文索引的反链检索和来源筛选，复核来源块或直接父级的实际数据库绑定，按名称及 ID 排序。保留可见的已选数据库元数据，不在这里执行数据库条件。复杂祖先覆盖、仅父级文本命中和原版分组可能不同。|

批量输入最多 500 项，文档树和笔记本检查至多 4096 篇。对超限、非法或歧义结构会报错，保留完整检查和截断结果的区别。

## 原版对照

在同级 `siyuanVIP/app` 和 `.siyuan-dev/SiYuan-Kernel` 可用的环境运行。测试只启动临时合成工作空间。Rust 集成测试会单独验证另一个连接关闭、重开笔记本、将文档移入回收站和恢复后的结果。

```sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --offline --locked --no-default-features --features server --bin obobsang-cli --example api_fixture
cargo test --offline --locked --no-default-features --features server --test api_doc
PYTHONDONTWRITEBYTECODE=1 python3 tests/api_doc_native.py
```

SiYuan 3.9.0-beta.11、Rust CLI 和启用令牌的回环 HTTP 共对照 16 条路径、186 次请求。仅对新增标题块和待建父文档校验并归一化临时 ID，对 HTML 按标签、属性和文本逐项比对。测试矩阵导出为 `api_doc_native.CASES`。[全量清单核对命令](api-av.md#复现和清单核对)合并了通用、数据库、文档、资源和 SQL 五套脚本，共 118 条只读路径、1020 次请求。数字仅表示相应样本覆盖。
