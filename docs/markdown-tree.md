# Markdown 目录交换

Linux 桌面支持将本地 Markdown 目录导入打开的笔记本，并将当前文档或文档树输出为标准 Markdown ZIP。旧的单文件导入和「Markdown · MD」导出继续可用。

## 导入目录

1. 打开「工作空间」→「导入 Markdown 目录」，输入绝对路径。可选择已打开的笔记本根目录或放到当前文档下。取消「用所选目录名创建父文档」对应思源的 `skipRoot`。
2. 点「预览」，核对文档清单、内部链接和未解析计数。选择要复制的附件。默认不复制，每个文档独立选择，同一文件在该文档中只复制一次。
3. 点「导入副本」。同一批的文档、父子关系、引用和附件共同提交或回滚。Markdown 原文存入第一版历史，包含 BOM 和原来的换行。导入源保持原样，后续不自动同步。

支持 UTF-8 的 `.md` 和 `.markdown`。如有 `Paper.md` 与 `Paper/Part.md`，前者成为后者的父文档。没有对应文件时为目录创建空白父文档。支持文件开头简单的单行 YAML `title`，原始元数据在正文保留为 YAML 代码块。忽略隐藏项和无文档的空目录。目标同层重名、来源大小写冲突和不安全的路径会阻止导入。

标准相对链接、`[[Paper/Part|别名]]`、`[[Part#Notes|章节]]` 和同目录图片等可以解析成原生引用。允许使用 `../` 指向所选目录内的文件。标题锚点支持明确的标题文字、连字符形式和原版导出的隐藏 ID。生成新的文档和块 ID，不按照外部文件给出的 ID 绑定本地笔记。无法解析的链接、远程图片、未勾选附件一般只保留显示文字。网页地址可作为普通文字超链接，导入过程不发起网络请求。代码块与 HTML 不执行。

## 导出文档树

「导出」→「Markdown 文档树与附件 · ZIP」→「选择范围」。可取消包含子文档，仅勾选需要共享的附件。输出到下载目录的 `obobsang` 子目录，使用新文件名，禁止覆盖。解压后可用原版思源的 Markdown 目录导入功能读取。

- 按标题生成便携文件名，过滤保留字符，同层同名加数字。标题主要由文件名表达，不额外插入一级标题。文件名与原标题可能有差别。
- 仅输出选定范围内的当前文档。树外引用保留文字，普通块引用定位到所在文件，标题引用附带片段。媒体块导出成普通附件链接。嵌入内容、批注、富表格与样式可能简化。Markdown 不适合作为无损备份。
- 仅从数据库的当前文档作用范围查找附件，按明确的 `assets/` 地址选择。归档内生成独立名，使用相对地址。不会加入来源目录中的其他文件、历史或回收站。

## 边界与验收

目录使用固定文件描述符逐层读取，拒绝符号链接、受支持文件的硬链接、越界和可疑转义路径。一次最多检查 2 万个目录项、32 层、500 篇文档（含目录父文档），正文单篇 8 MiB、总共 32 MiB，最多 2048 条可选附件，单件 32 MiB、勾选共 128 MiB。支持常见图片、音视频、PDF、文本、CSV、Office 和 ZIP 等普通附件。预览后改变选项会重置选择，提交时重新核对来源、目录和文档状态。ZIP 只提供导出，导入前请解压到单独的文件夹。

```sh
cargo test --offline --locked --no-default-features --test md_tree --test md_import --test media --test web_export
cargo clippy --offline --locked --no-default-features --lib --test md_tree --example md_tree -- -D warnings
node tests/md_tree_ui.mjs
node tests/web_export_ui.mjs
python3 tests/md_tree_compat.py --app ../siyuanVIP/app --kernel ../.siyuan-dev/SiYuan-Kernel
cargo build --offline --locked --features smoke --bin obobsang
python3 tests/md_tree_desktop.py "${CARGO_TARGET_DIR:-target}/debug/obobsang"
```

原版测试在临时目录生成双向链接和附件，验证 Rust 导出 → 原版 `/api/import/importStdMd` 导入 → 原版 `/api/export/exportMd` 导出 → Rust 重导和重新打包，检查锚点、文件内容和未引用文件隔离。桌测需要图形会话，使用独立临时配置。
