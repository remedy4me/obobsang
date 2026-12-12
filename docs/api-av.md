# 读取思源数据库

17 个 `/api/av/` 路由可通过本机 CLI 的 `query` 或已鉴权的回环 HTTP 服务使用。面向获准查看整个本地库的调用方。思源的部分读取路由还要求可写或管理员角色。这里没有复刻发布页、角色、加密笔记本或授权分享机制，请勿向不受信任的调用方提供服务令牌。结果可包含隐藏列、隐藏行、模板原文、内嵌标记和资源地址。调用方应按不可信数据展示，避免执行或自动请求资源。

## 从库名找到一行

下例使用测试数据。实际调用时，从搜索结果的 `avID` 和 `blockID` 取得数据库与载体块，再用 `rows.values[].blockID` 取得行 ID。这个行 ID 和 `rows.values[].block.id` 中的绑定块 ID 可以不同。

```sh
printf '%s\n' '{"keyword":"书单","includeViewMatches":true}' |
  obobsang-cli query data.sqlite /api/av/searchAttributeView
printf '%s\n' '{"id":"20240208155918-uylgwbj","page":1,"pageSize":16}' |
  obobsang-cli query data.sqlite /api/av/getAttributeViewPrimaryKeyValues
printf '%s\n' '{"avID":"20240208155918-uylgwbj","itemID":"20240208155931-cr0e00b"}' |
  obobsang-cli query data.sqlite /api/av/getAttributeViewKeys
```

下表省略共同前缀 `/api/av/`。括号中的参数可选。HTTP 请求使用 POST 和 JSON 对象。统一返回 `code`、`msg`、`data`，先检查 `code` 是否为 0。

|路由|请求字段|结果和约束|
|---|---|---|
|renderAttributeView|id (blockID、viewID、query、page、pageSize、groupPaging、ignoreRows、targetItemID、targetGroupID、temporarySort)|表格、画廊和看板的渲染数据。|
|getAttributeView|id (blockID)|`av` 为按原版响应字段投影的当前数据库。未找到时可为 null。|
|getAttributeViewKeysByAvID|avID|按库内顺序列出字段定义。|
|getAttributeViewKeysByID|avID、keyIDs|空数组返回全部。重复项按字段顺序重复返回。|
|getAttributeViewFieldViews|avID、keyID|字段所在视图的 ID、类型、图标、名称和隐藏状态。|
|getAttributeViewFilterSort|id、blockID|载体当前视图的 filters 和 sorts。|
|getMirrorDatabaseBlocks|avID|可见载体的 refDefs。|
|getAttributeViewItemIDsByBoundIDs|avID、blockIDs|绑定块到行的映射，未命中为空字符串。|
|getAttributeViewBoundBlockIDsByItemIDs|avID、itemIDs|行到绑定块的映射。独立行可返回自己的 ID。|
|getAttributeViewPrimaryKeyValues|id (page、pageSize、keyword、blockIDs、blockID)|默认第 1 页，每页 16 条。按块更新时间及行 ID 降序。给定非空 blockIDs 时按指定行 ID 顺序读取，忽略关键词与分页。|
|getAttributeViewItemStatuses|id、itemIDs (blockID、viewID、query)|按视图筛选、单元格查询和分组可见性返回 visible、filtered、groupHidden 或 itemNotFound。|
|getAttributeViewKeys|id 或 avID 搭配 itemID / valueID (blockID)|根据绑定块的 custom-avs 或指定行、主键值 ID 读取字段值和行位置。|
|getAttributeViewBacklinks|同上|列出通过关联列指向目标行的来源行、载体、路径和关系。|
|getAttributeViewSearchTarget|id、keywords|id 是载体块。按关键词定位行、命中单元格和字段。无匹配为 null。|
|searchAttributeView|keyword (includeViewMatches、excludes、avID、blockID)|库名或视图名，空白分词全部匹配。最多返回 12 个库。excludes 是排除的库 ID 数组。|
|searchAttributeViewRelationKey|avID、keyword|按名称查找关联字段。|
|searchAttributeViewRollupDestKeys|avID、keyword|按名称查找可汇总的目标字段。|

## 在原版编辑器中渲染

`renderAttributeView` 接收 Protyle 发送的数据库 ID 和载体块 ID。指定 `viewID` 时展示该视图，省略时使用载体记录的视图。响应的 `data.views` 提供页签，`data.view` 提供当前视图。表格的 `rows[].cells` 与 `columns` 一一对应，画廊和看板的 `cards[].values` 与 `fields` 一一对应。隐藏列仍会返回。已有选项分组的行或卡片位于 `view.groups`。支持搜索、分页、组内分页、基本临时排序及 `targetItemID` 定位。默认每页采用视图的页长，没有配置时返回 50 行。单次最多生成 65536 个单元格。

```sh
printf '%s\n' '{"id":"20240208155918-uylgwbj","blockID":"20261027000000-avtab01","page":1,"pageSize":50}' |
  obobsang-cli query data.sqlite /api/av/renderAttributeView
```

此接口只读。即使传入 `createIfNotExist` 也不会创建数据库或保存补齐的空值。旧版表格的行顺序、筛选、页长及画廊尺寸在内存中转换。关联值重新从同一工作空间的可见库解析。当前支持未筛选的 `Count all` 汇总和本地公式子集。遇到无法计算的模板（如 `toPrettyJson .`）显示提示，不执行远程模板。卡片封面仅使用本地 PNG 或 JPEG 附件。列表、日历、关系详情上下文和临时筛选尚不支持。子项、条件着色、复杂排序、动态字段筛选和统计结果尚未完全对齐。

## 读取范围与差异

- 每次请求在一个 SQLite 快照中检索当前打开的笔记本。只认库内的普通 JSON 资源和可见的 NodeAttributeView 载体。资源在工作空间的 `storage/av/` 或导入本的同名子目录。不会从用户传入的 ID 直接打开文件。仅有资源或 custom-avs 属性不能授予访问。相同库名按 ID 区分，重复库 ID 或资源路径有歧义时拒绝。无上下文的库名搜索覆盖已打开的工作空间，指定来源时限制到该工作空间。
- 载体及每个非独立行绑定的块须在同一工作空间可见。关闭、回收或丢失绑定目标时，整个库会被跳过或拒读。含已物化的跨库 relation / rollup 内容缓存时也拒读，以免泄露已经关闭的内容。反链依据当前关联列重建。原版依赖 relations.msgpack，索引缺失或过期时结果可能不同。
- 普通数据库支持 spec 1–17 的可解析存储字段，不迁移旧版，不触发自动刷新或写回。原版按需升级产生的默认筛选、衍生字段、时间格式和原文件修改时间无法保证一致。搜索同分时按资源修订号和库 ID 稳定排序。多个镜像时采用导入顺序中的首个可见载体，可能不同于原版的索引顺序。缺失资源错误不回显本地路径。
- 行详情支持平铺标量列。缺失的文本、电话、网址、邮箱、数字、日期、选项、附件、复选框会得到临时空值，随机 ID 不会写入数据库，不宜用作持久地址。模板、关联、汇总、分组位置等需要动态求值的行详情会报错。状态和定位复用本地支持的筛选、分组规则及现有单元格文本，无法重现动态模板或所有复杂列的显示内容。多行命中且视图需要排序时不猜测首行。嵌套请求及跨库关系上下文不支持。
- 每次请求扫描可见笔记的载体标记，逐篇解析含标记的文档，按需逐库读取，不保留常驻 AV 缓存。候选文档累计最多 128 MiB、载体最多一万，读取数据库累计最多 64 MiB，单库和响应分别最多 16 MiB。每库最多 4096 列、4096 个视图。批量 ID 和主键分页最多 500 项。超限或结构不明确时拒绝。这些是输入输出限制，进程峰值内存还包括 JSON 对象及临时数据。

## 复现和清单核对

从仓库根目录运行。原版应用和源码位于同级 `siyuanVIP`，测试用可执行文件位于同级 `.siyuan-dev/SiYuan-Kernel`。六套独立接口测试和[原版编辑器专项](renderer-av-ops.md)使用临时合成工作空间。以下环境变量沿用 Cargo 默认目录或已有设置。

```sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
export PYTHONDONTWRITEBYTECODE=1
cargo build --locked --offline --no-default-features --features server \
  --bin obobsang-cli --example api_inventory --example api_fixture --example renderer_av_ops
cargo test --locked --offline --no-default-features --features server --test api_av -- --include-ignored
python3 tests/av_contract_schema.py ../siyuanVIP/kernel | cmp src/api/av/schema.json -
python3 tests/api_native.py --http
python3 tests/api_av_native.py
python3 tests/api_av_render_native.py
python3 tests/api_doc_native.py
python3 tests/api_files_native.py
python3 tests/api_sql_native.py
python3 tests/renderer_av_ops_native.py
"$CARGO_TARGET_DIR/debug/examples/api_inventory" ../siyuanVIP/kernel/api/router.go |
  PYTHONPATH=tests python3 -c '
import csv, sys, api_native, api_av_native, api_av_render_native, api_doc_native, api_files_native, api_sql_native
cases = api_native.CASES + api_av_native.CASES + api_doc_native.CASES + api_files_native.CASES + api_sql_native.CASES
paths = {"/api/" + endpoint for endpoint, _ in cases}
paths.add("/api/" + api_av_render_native.ROUTE)
import renderer_av_ops_native as ops
paths.update({"/api/" + op for op in (ops.DEFAULTS, ops.PREVIEW)})
inventory = {row[1] for row in csv.reader(sys.stdin) if row[-1].startswith("样本通过")}
assert paths == inventory, paths ^ inventory
print(len(paths), "read paths")'
```

在 SiYuan 3.9.0-beta.11 上，通用脚本核对 70 条路径的 296 次请求，AV 专项核对 16 条路径的 198 次请求，[文档导航专项](api-doc.md)核对 16 条路径的 186 次请求，[资源与模板专项](api-files.md)核对 13 条路径的 122 次请求，[SQL 与嵌入专项](api-sql.md)核对 3 条路径的 218 次请求，另有数据库渲染专项 1 条路径的 42 次请求，上述六套共 119 条路径、1062 次请求。原版编辑器专项另外核对新增行默认值与拖动排序预览两条只读路径，清单共 121 条。AV 专项在带隐藏列筛选、缺少标量值的两套样本中各运行 99 次，逐字段比较 Go、CLI 和 HTTP。仅空单元格随机 ID 后缀在校验格式后归一化。清单核对的是路径集合。样本通过不表示任意参数与原版完全一致。额外的 Rust 指南用例需要原版五套内置指南，可去掉 `-- --include-ignored` 单独运行合成回归。
