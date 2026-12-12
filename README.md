# obobsang

基于 Tauri 2 和 Rust 的本地笔记桌面应用。第一阶段使用独立的 SQLite 数据库和系统 WebView，运行时无需 Go、Electron、Node.js 或 HTTP 服务。当前为开发版，尚不能作为现有思源工作空间的完整替代品。

## 使用

- 新建笔记本或直接在「我的笔记」里写作。「全部笔记」下新建和导入默认使用第一个笔记本。
- 使用 Ctrl / ⌘ + N 新建，Ctrl / ⌘ + K 搜索，Ctrl / ⌘ + S 立即保存。默认在停止输入 650 毫秒后保存。标题和正文以纯文本编辑，可写 Markdown。
- 搜索按字面内容匹配，三字符及以上使用 SQLite FTS5 trigram，短词使用子串扫描。回收站可恢复笔记。「历史」可恢复最近 30 个保存版本之一。多窗口修改冲突时可另存副本。
- 「导入 .sy」读取选中的未加密 Spec 2、3、5 文件，每批最多 500 份、32 MiB，单篇转换后正文最多 8 MiB。遇到重复文档 ID 或解析错误会回滚整批。原始 UTF-8 文档保存在数据库中，同时创建可编辑文本副本。
- 「块编辑」修改嵌套文本、插入段落、调整顶层块顺序和标题级别、追加引用。切换块或操作结构时保存，未识别的字段保留。「引用」按当前结构中的 TextMarkBlockRefID 和块 ID 建立双向导航。改为纯文本后，修改正文会移除当前版本的块结构；此前的结构可从历史恢复。
- 「导出当前 .sy」保存编辑后的结构化文档。「导出 MD」输出标题和当前正文。「导出原文」仅输出导入时的 .sy。这些操作都在系统下载目录的 obobsang 子目录新建文件。
- 数据库位于 Tauri 的应用本地数据目录。Linux 默认路径为 ~/.local/share/io.github.remedy4me.obobsang/notes.sqlite。数据库未加密，请勿导入敏感资料。备份前退出所有窗口并复制整个目录。

## 构建与验证

使用 Rust stable（2024 edition），已在 Debian 13 x86_64 上用 Rust 1.100.1 验证。Linux 需要 C 编译器、pkg-config、GTK 3、WebKitGTK 4.1 和 librsvg 开发包及运行时。桌面调试需要可用的图形会话。前端静态文件由 Cargo 内嵌。

```sh
cargo run --locked
cargo test --locked
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo fmt --check
```

仅测试内核可用 `cargo test --locked --no-default-features`。若已有原项目，可用下列命令在内存数据库中逐份检查导入和原文回读。只传入可信的测试目录。

```sh
cargo run --locked --no-default-features --example check_guide -- ../siyuanVIP/app/guide/*
```

在 Linux 图形会话中运行真实 WebView 测试。使用同一临时目录依次执行两次，第一轮验证编辑和历史，第二轮验证重启、导入和引用跳转。smoke 功能会自动操作隔离测试库并退出，仅供测试。常规运行或分发请使用默认功能。

```sh
export XDG_DATA_HOME="$(mktemp -d)"
cargo run --locked --features smoke
cargo run --locked --features smoke
```

## 迁移进度

通过「工作空间」输入可信的工作空间、data 或单个笔记本目录的绝对路径。建议使用静态副本。整批导入仅支持未加密的普通文件，单篇 .sy 最大 32 MiB，转换后正文最大 8 MiB，单个资源最大 256 MiB。遇到冲突、符号链接或解析错误会回滚。选择笔记本后可切换目录、调整父文档或查看资源。「导出该批次全部原始文件」保留初始层级和内容，包含同批导入的全部笔记本及已移入回收站的原文。它不包含后续修改，也不涵盖原工作空间的所有文件类型。

详见 [兼容性清单](MIGRATION.md)。请保留原工作空间和独立备份。

兼容性参考为 remedy4me/siyuanVIP 提交 c970e2c356c592f569f0c2a7fd61b75bf5a6f9f5。采用 GNU AGPL v3 或更高版本，见 LICENSE。

## 当前版本与原始快照

选中笔记本，打开「资源与导出」或「导出」，选择「导出当前版本」。工作空间导入的笔记本会连同同批其他笔记本一起导出，普通笔记本单独导出。输出保留当前文档层级、块 ID 和编辑结果，排除回收站，工作空间共享附件仍会导出。每次写入下载目录下的新文件夹。原始快照则保留导入时的内容。两种导出都不能代替完整备份。

在已编译原版内核并准备好其 app 资源的 Linux 机器上，使用空闲端口运行兼容性测试。测试会创建两个临时工作空间，验证新建文档、父子层级、标题、引用和指南视图。原版内核启动时可能尝试联网检查版本。

```sh
python3 tests/interop.py ../siyuanVIP/app /path/to/SiYuan-Kernel --port 6917
```

## 数据库

在导入的笔记本中选择「资源与导出」，打开 storage/av 下的数据库。表格显示原始字段和行，按列排序与关键词筛选仅影响当前窗口。可编辑已有的独立主键文本、数字、文本、网址、邮箱和电话单元格。「保存修改」会检查版本并一次写入全部修改。关联和部分计数汇总只读，复杂公式尚未求值。使用「导出当前版本」带出修改，原始快照保持不变。

运行桌面测试前可设置 OBOBSANG_TEST_GUIDE 为原项目 app/guide/20210808180117-czj9bvb 的绝对路径以追加中文指南导入及数据库编辑检查。
