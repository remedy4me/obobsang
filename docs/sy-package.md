# 思源 .sy.zip 交换包

## 桌面操作

- 导入时点击左下角「工作空间」，输入本地单本或文档 `.sy.zip` 文件的绝对路径，选择「导入副本」。每个压缩包建立一个独立的工作空间副本。文档包也会装入新笔记本。程序保留原生文档 ID 和块 ID，如与现有笔记冲突，整次导入会取消。需要对照两个版本时，可先切换到单独的资料库。
- 导出时选择一个打开的笔记本，点击「资源与导出」，再选择「导出本册 .sy.zip」或「导出文档树 .sy.zip」。文档树选项要求当前打开的是本册中的普通文档。压缩包保存在下载目录的 `obobsang` 子目录中，成功提示含完整路径。
- 在思源中使用导入思源压缩包的功能。整本包附带笔记本配置，文档树包可导入目标笔记本。原版导入会重新分配 ID。

**压缩包是明文。** 分享前请检查附件、批注、数据库、隐藏列和关联表中的信息。即使只导出一篇文档，其引用数据库的其他行和关联数据库也可能包含私人内容。请仅打开可信来源的笔记。

## 数据范围

- 导出读取一次数据库事务中的当前版本，包含新建的笔记、仍在使用的本地附件、已保存的数据库修改和 PDF 的 `.sya` 批注。整本导出包含同 ID 隐藏笔记本文档及其元数据。排除回收站、历史、未引用资源及其他笔记本的文档。引用选区以外的块时保留原引用，不会自动把整篇目标文档加入包中。
- 文档树从选定文档开始，保留子文档层次和当前排序。分享用笔记本配置按原版设置 `closed=true`、`sort=0`，保留名称、图标、排序模式和日记等已知路径设置。去除跨笔记本创建目标和未识别的本地配置。导入后自动打开本地副本，保留包内原始配置快照。纯文档包生成的笔记本配置只属于当前副本。
- 按结构化链接提取附件，包括图片、音视频、普通本地链接、部分 HTML、富文本与数据库附件、URL 字段等。按文档、笔记本、当前工作空间解析原路径。多个不同文件映射到同一包内路径、明确指定其他笔记本、缺失的常规附件或数据库会阻止导出。普通文本中的文件名、扩展组件自己编码的链接及远程文件不会自动加入。自定义表情仅能带出已随包导入且可识别的本地文件。
- 支持读取原版 `storage/riff` 目录作为资源；分享包不重建闪卡牌组、复习记录、模板、插件或工作空间级偏好。保留原有块属性。完整迁移请保留原工作空间和数据库备份。压缩包导入不会将临时解包目录登记为同步来源。

## 格式与限制

支持原版单根目录 ZIP、UTF-8 文件名、Store 和 Deflate，以及 Go 写出的带签名 32 位数据描述符。支持根目录下的文档 ID 树、`.siyuan/conf.json`、`.siyuan/boxDoc.json`、`.siyuan/sort.json`、`assets`、`storage/av/<ID>.json`、`storage/riff` 和 `emojis`。不支持多本套包、加密、分卷、ZIP64 尾记录、自解压包、归档注释或其他工作空间备份格式。

| 项目 | 上限 |
| --- | --- |
| 条目数量 | 32,768 |
| 归档文件 / 累计解包 | 1,056 MiB / 1 GiB |
| 单个文件 / 文档 / 数据库 JSON | 256 MiB / 32 MiB / 64 MiB |
| 单个条目解包大小 | 压缩大小的 256 倍加 1 MiB |
| 全包解包大小 | 归档大小的 256 倍加 16 MiB |
| 中央目录和路径预算 | 8 MiB，单路径 3,600 字节，单段 255 字节，目录前缀索引 32 MiB |
| 文档层级 | 最多下探 128 层 |
| 导出 ID 及关联数据库 | 最多 100 万个文档及块 ID、4,096 个数据库 |

导入先建立临时副本，检查中央目录、本地头、条目边界、数据描述符、CRC 和实际解压长度。拒绝绝对路径、父目录跳转、反斜杠、链接、特殊文件、重复名称和大小写冲突。解包只在私有临时目录创建新文件。数据与索引在同一事务内导入。导出通过同目录的临时文件发布，拒绝覆盖已有文件。大包需要足够的临时磁盘空间。

## Rust 入口和验证

```rust
let report = store.import_sy_package(&source)?;
let book = report.books[0];
store.export_sy_package(book, None, &new_book_archive)?;
store.export_sy_package(book, Some((note.id, note.revision)), &new_tree_archive)?;
```

源文件与目标均使用绝对路径。选区传本地数据库的笔记 ID 和预期修订号。

```sh
cargo test --offline --locked --no-default-features --test package
cargo test --offline --locked --no-default-features --lib package::archive
OBOBSANG_PACKAGE_KERNEL=../.siyuan-dev/SiYuan-Kernel \
OBOBSANG_PACKAGE_APP=../siyuanVIP/app \
cargo test --offline --locked --no-default-features --test package -- --include-ignored

cargo build --offline --locked --features smoke --bin obobsang
python3 tests/package_desktop.py "${CARGO_TARGET_DIR:-target}/debug/obobsang"
```

交叉测试使用合成文档和临时工作空间。Rust 生成两个包后，原版内核调用 `importSYAuto`，检查树和数据库，再分别调用 `exportNotebookSY` 和 `exportSY`，由 Rust 导入原版输出并再导出。桌面脚本需要图形环境，使用隔离的测试资料库和输出目录。
