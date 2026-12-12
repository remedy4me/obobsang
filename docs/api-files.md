# 资源与模板只读 API

CLI 的 `query` 和回环 HTTP 的 POST 分派共用以下 13 个路径。表内均省略 `/api/`。响应包含 `code`、`msg`、`data`。使用和原版一致的请求体，查询已经导入的本地副本。不会打开请求指定的主机文件、获取图片、执行模板或启动 OCR。

## 指定文档或块

| 路径 | 参数 | 范围与差异 |
| --- | --- | --- |
| asset/getDocAssets | id、可选 retainQueryStr | 块所在文档的资源目标，按原链接去重后追加题头图。默认保留查询串，false 时在去重后移除。空结果为 null。 |
| asset/getDocImageAssets | id | 按文档顺序返回图片来源，保留重复和查询串。空结果为 null。 |
| asset/getDocPreviewImages | id | 返回 src、notebook，原生动态照片可附 video。空结果为数组。 |
| template/getDocSaveAsTemplateInfo | id | 返回 name、directory、hasDatabase。优先用根文档上次导出的模板名称和相对目录。标题块还检查所属小节。缺少自定义名称时使用本地引用文本，特殊块名称或图片 OCR 拼接可能与原版不同。 |

只查未删除、未关闭文档的已有结构。静态遍历富标题、NodeImage、链接、批注引用、题头图、数据属性、常见 HTML 媒体属性和可访问数据库的 URL、附件列。图片列表保留 http(s) 地址原文作为数据，调用方应自行决定是否展示。排除 file、javascript、data 和任意绝对路径。HTML 仅做分词，复杂 CSS、动态脚本、数据库富文本内嵌链接和插件专用数据不保证能解析。

## 工作空间全局查询

其余 9 个接口没有可靠的工作空间选择参数。必须只有一个可见的完整导入工作空间且其中各本全部打开。单独导入某本时不读取父目录。资源路径限定公共 `assets/…`，排除隐藏分段、穿越、反斜线和控制字符。查询经过隔离区过滤，不给出本机源目录。

| 路径 | 参数 | 范围与差异 |
| --- | --- | --- |
| asset/statAsset | path | 返回原始大小和导入时的创建、修改时间（毫秒）及可读文本。文件系统没有创建时间时沿用修改时间。无对应公共文件时 code 为 1。 |
| asset/getImageOCRText | path | 只按物理资源 ID 查已导入或本地保存的缓存。无文字返回空串，未导入引擎失败记录，failed 为 false。不支持指定 box。 |
| asset/getFileAnnotation | path | 要求 `assets/….pdf.sya` 和对应的可见 PDF。优先当前本地批注，其次导入的伴随文件。返回 UTF-8 字符串，上限 4 MiB。 |
| asset/getAssetCleanupIgnore | 无 | 返回原始规则及 SHA-256 修订号，缺失时为 missing。 |
| asset/getUnusedAssets | 可选 keyword、all | 使用现有保守引用检查，保护历史、回收站、配置、模板等引用，只列公共文件。忽略规则支持注释、字面路径、目录、单星号和 ! 否定。遇到不支持的模式或检查不完整时报错。按修改时间倒序，默认最多 512 项。 |
| asset/getMissingAssets | 无 | 只列当前活动文档。检查公共、笔记本、原文档目录及本地新增附件。返回规范路径及去重块 ID，排序按路径和 ID。 |
| asset/findAssetReferences | path 或 paths | 只读 dryRun，含原链接、所属块和逻辑文档路径，另查 PDF 批注文件与 OCR 缓存。最多 500 项，拒绝请求路径带查询串或片段。扫描可见文档和其数据库载体，不扫描独立孤库、历史、模板、加密库或外部目录。relinkable 仅描述已识别的引用，不授权写入。 |
| search/searchAsset | k、可选 exts、match、page、pageSize、includeMetadata | 对文件显示名和路径加权匹配，按命中分和路径排序。页码从 1 开始，每页 1 到 64 条。match.field 支持 name、path，mode 支持 prefix、suffix、regex。正则使用 Rust regex，部分语法和错误文本不同。includeMetadata 可计入图片说明与已有 OCR 文字。 |
| search/searchTemplate | k | 仅查 templates 下 Markdown 模板名，空白分词全部命中，输出高亮 content、relativePath。原版 path 是本机绝对路径，此处只返回 `templates/…`。不加载模板内容，忽略远程模板和特殊模板组配置。 |

## 快照和限制

- 新导入的公共资源在 SQLite 的 `asset_times` 中按资源 ID 保存两个时间值，随资源删除，不复制正文或文件。旧副本没有时间记录或资源内容已有独立修改时，需要该时间的查询会报错。不会从来源目录补读。SQLite 备份保留记录，导出再导入按新文件采集时间。
- 完整目录导入和同步预览额外识别 `.siyuan/assets-cleanup-ignore`（普通文件，最多 1 MiB），快照和当前导出保留原字节。这里的规则只影响只读 API 的未使用列表，不改变本地清理策略，不发放删除令牌。
- 引用、缺失和图片说明查询只排序候选标识，逐篇检查。单篇候选结构上限 16 MiB，累计 128 MiB。HTML 片段最多 256 KiB 和 2048 个等号，每篇最多展开 32 个数据库。检索词和正则各限 1024 字节。候选集合和返回内容另有容量保护，超限会报错。超长高亮截断、复杂分词、多个同名私有附件、动态照片旧格式及异常参数错误文本可能有差异。

## 验证

见[四套对照与清单核对](api-av.md#复现和清单核对)。单独验证可从仓库根运行以下命令，原版程序放在同级 `.siyuan-dev/SiYuan-Kernel`，应用目录为同级 `siyuanVIP/app`。

```sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --locked --offline --no-default-features --features server --bin obobsang-cli --example api_fixture
cargo test --locked --offline --no-default-features --features server --test api_files
PYTHONDONTWRITEBYTECODE=1 python3 tests/api_files_native.py
```

SiYuan 3.9.0-beta.11、CLI、启用令牌的回环 HTTP 对照 122 个请求，矩阵为 `api_files_native.CASES`。两个临时工作空间分别覆盖有、无忽略文件。只归一化经验证的原版模板路径前缀，时间戳、每个资源引用、排序、空项、成功和错误字段均直接比较。Rust 另测路径边界、备份与恢复、关闭本、回收站、资源隔离、旧副本及私有附件。
