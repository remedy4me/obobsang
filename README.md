# obobsang

基于 Tauri 2 和 Rust 的本地笔记桌面应用。第一阶段使用独立的 SQLite 数据库和系统 WebView，运行时无需 Go、Electron、Node.js 或 HTTP 服务。当前为开发版，尚不能作为现有思源工作空间的完整替代品。

## 使用

- 新建笔记本或直接在「我的笔记」里写作。「全部笔记」下新建和导入默认使用第一个笔记本。
- 使用 Ctrl / ⌘ + N 新建，Ctrl / ⌘ + K 搜索，Ctrl / ⌘ + S 立即保存。默认在停止输入 650 毫秒后保存。标题和正文以纯文本编辑，可写 Markdown。
- 搜索按字面内容匹配，三字符及以上使用 SQLite FTS5 trigram，短词使用子串扫描。回收站可恢复笔记。「历史」可恢复最近 30 个保存版本之一。多窗口修改冲突时可另存副本。
- 「导入文件」读取选中的未加密的思源 Spec 2 至 7 文档，每批最多 500 份、32 MiB，单篇转换后正文最多 8 MiB。标题摘要最多 4096 字节。遇到重复文档 ID、解析错误或不支持的富文本源，会回滚整批。原始 UTF-8 文档保存在数据库中，同时创建可编辑文本副本。
- 「块编辑」修改嵌套文本、插入段落、调整顶层块顺序和标题级别、追加引用。切换块或操作结构时保存，未识别的字段保留。「引用」按当前结构中的 TextMarkBlockRefID 和块 ID 建立双向导航。改为纯文本后，修改正文会移除当前版本的块结构；此前的结构可从历史恢复。
- 在结构化笔记点「标题格式」，按片段编辑标题、追加或删除文字，支持粗体、斜体、下划线、删除线、高亮和代码。保存为 Spec 7，公式、图片、备注和引用等复杂片段只读，保留原始内容。图片在标题中仅显示替代文字。标题中的块引用参与双向导航和关系图，阅读时更新动态引用的显示文字，不改动已保存的源。
- 在「块编辑」中新建表格或选择顶层普通表格，可改表头和单行文本、增删行列和设置列对齐。结构操作会保存当前输入，可在面板内撤销、重做。单表最多 256 列、含表头共 5 万格。合并单元格、嵌套表格和富文本表格只读。含 TableCellRich 的表格可在阅读页查看单元格的 Kramdown 原文。单元格预览来自文档中保存的显示内容，可能与原文不同。Markdown 导出无法完整保留 Kramdown 的属性和嵌套结构，保留完整格式请导出当前 .sy。
- 「导出当前 .sy」保存编辑后的结构化文档。当前版本的单篇和整库导出都使用紧凑 JSON，单篇结构上限 32 MiB。「导出 MD」输出标题和当前正文。「导出原文」仅输出导入时的 .sy。这些操作都在系统下载目录的 obobsang 子目录新建文件。
- 数据库位于 Tauri 的应用本地数据目录。Linux 默认路径为 ~/.local/share/io.github.remedy4me.obobsang/notes.sqlite。数据库未加密，请勿导入敏感资料。可在侧栏创建完整的本地数据库备份。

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

使用原版 Go 内核和它固定版本的 Lute 复核富标题和富单元格。此测试需要已经缓存的原版 Go 模块和工具链。它在临时目录生成样本，检查历史和当前两条读取路径、正文修改后富源不变、标题格式修改后的显示内容。

```sh
out=$(mktemp -d)
cargo run --locked --no-default-features --example rich_interop -- "$out"
python3 tests/rich_compat.py --against-fixtures "$out"/body/*/*.sy
python3 tests/rich_compat.py --edited-title "$out"/title/*/*-title01.sy
```

数学公式兼容测试还需 Node 和原项目自带的 KaTeX。以下命令分别检查原始样本、跨片段格式、编辑后的原版读写和本地 MathML 转换。指定自定义 Cargo 构建目录时将 `target/debug/obobsang` 替换为实际路径。

```sh
out=$(mktemp -d)
python3 tests/math_compat.py
cargo run --locked --no-default-features --example math_interop -- "$out"
python3 tests/math_compat.py --stage formatted "$out"/formatted/*/*.sy
python3 tests/math_compat.py --stage edited "$out"/edited/*/*.sy
cargo build --locked
python3 tests/math_render.py target/debug/obobsang ../siyuanVIP/app/guide
```

在 Linux 图形会话中运行真实 WebView 测试。使用同一临时目录依次执行两次，第一轮验证编辑和历史，第二轮验证重启、导入和引用跳转。smoke 功能会自动操作隔离测试库并退出，仅供测试。常规运行或分发请使用默认功能。

```sh
export XDG_DATA_HOME="$(mktemp -d)"
cargo run --locked --features smoke
cargo run --locked --features smoke
```

## 本地图片文字识别

在结构化笔记的 PNG 或 JPEG 图片下点「识别文字」，并选择已安装的识别语言。只有点「开始识别」才会运行本机 Tesseract 5。可校对、替换或追加识别结果，点「保存文字」后可用侧栏和「块搜索」定位图片所属段落。没有安装引擎也可手动录入和检索。图片文字单独保存，修改不会改变笔记正文和版本。多个窗口同时校对时会拒绝过期的保存。

- Debian 13 可选用 `tesseract-ocr`、`tesseract-ocr-chi-sim` 和 `tesseract-ocr-eng` 软件包。离线应用包不含模型。自动识别仅支持静态 PNG 或 JPEG，单图最多 2,000,000 字节、每边最多 8192 像素，总计不超过 1200 万像素。一次最多选三种语言，识别超时为 7 秒。单条识别文字最多 256 KiB。
- 导入工作空间后可读取 `assets/ocr-texts.json` 的原版公共和笔记本缓存。导出当前工作空间时，将校对结果与原缓存合并到新文件，保留未改动的键。原始快照始终保留导入时的字节。缓存存在冲突或合并后超过 32 MiB 时会拒绝写入。文档私有图片没有独立的原版缓存键，其校对文字仅保存在本地数据库和数据库备份中。
- 仅在 Debian 13 的 Tesseract 5.5.0 上验证过自动识别。若已安装简体中文和英文语言包，在前述两轮桌面测试前设置 `export OBOBSANG_TEST_OCR=1`，可用内置的中英混排样本验证识别、校对和检索。运行 `python3 tests/ocr_compat.py` 可用原版 Go 内核离线复核旧缓存、同名图片、导出和重新载入。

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

- 从笔记本「资源与导出」打开 `storage/av` 下的数据库，选择的视图仅在当前窗口记忆。在文档内点「打开数据库」会读取该块指定的视图。缺失或过期的偏好采用第一个视图。支持表格和画廊，其余布局可从资源列表查看其他视图。
- 在文档内切换到表格或画廊，点「设为此块默认视图」即可保存。此操作会同时检查文档和数据库版本，只给当前文档添加历史记录。共享同一数据库的其他块仍使用各自的默认视图。可从文档历史恢复。保留原版可见视图列表，不提供修改该列表的界面。
- 表格显示原始字段和行。独立主键文本、数字、文本、网址、邮箱和电话可在已有单元格上编辑。单选或多选可以在已有选项中搜索、选择、清空，支持给已有行补充缺失的选项值。无效或重复的选项不允许写入。点「应用」将选择放入当前表格草稿，点「保存修改」才检查版本并一次写入所有改动。关联和部分计数汇总只读，数据库公式尚未求值。使用「导出当前版本」带出修改，原始快照保持不变。
- 画廊按可见区域加载资源字段中的本地 JPEG 或 PNG 封面，每张最多 2,000,000 字节。图片来源不明确时留空，不请求外部图片。尚未支持从文档正文提取封面。手工排序与关键词筛选仅影响当前窗口。

### 按选项分组

- 在表格或画廊中选择单选或多选字段，点「按选项分组」。可更换字段、折叠、隐藏空组或取消分组。各个视图独立保存。新建分组按选项顺序显示，未填写的行归入「未设置」。已有分组可按原版的自然顺序、逆序、手动顺序或选项顺序显示。没有持久化 ID 的分组仅在当前视图内折叠。
- 多选行会在每个命中的组中显示一次，总数按行去重。在表格点「平铺编辑」修改行，保存选项时一并更新相关视图的成员。允许新增独立行时，新行先放进「未设置」。画廊卡片只读。
- 原版筛选规则会保留并标明未应用，暂时不能据此启用隐藏空组。暂不支持按日期、数值区间或关联值分组。无法识别的分组退回平铺显示。检测到过期版本、重复字段、无法安全保留的扩展配置或不支持的子项树时，相关写入会被拒绝。一次分组写入为新建缓存和重算成员预留 16 MiB 的上限。

以下检查使用临时副本和已有的原版内核程序。第一项双向验证视图切换。第二项检查原版存储及渲染接口返回的单选、多选及颜色。第三项在原版内核和 Rust 之间交换带分组的数据库，核对行序、折叠、空组、新增行和筛选规则。

```sh
python3 tests/av_view_compat.py ../siyuanVIP/app /path/to/SiYuan-Kernel
python3 tests/av_choices_compat.py ../siyuanVIP/app /path/to/SiYuan-Kernel
python3 -B tests/av_group_compat.py --app ../siyuanVIP/app --kernel /path/to/SiYuan-Kernel
```

运行桌面测试前可设置 OBOBSANG_TEST_GUIDE 为原项目 app/guide/20210808180117-czj9bvb 的绝对路径以追加中文指南导入及数据库编辑检查。

## 阅读文档

导入的结构化笔记显示标题大纲、常见文本标记、列表、表格、引用和代码。块引用可跳转至目标文档。附件从 SQLite 按文档、笔记本、工作空间顺序查找。图片和音视频使用本地数据按需加载，预览上限 32 MiB，音视频播放依赖系统解码器。原始 HTML 以文本显示，阅读器不会执行文档脚本或请求远程图片。

「附件」把一个非空、最大 32 MiB 的本地文件附加到当前笔记末尾。文件和文档修改在同一事务内保存。常见图片和音视频以媒体块呈现，普通文件可点击保存到下载目录。历史版本仍引用的文件会保留在数据库中。导出当前工作空间仅带出当前活动文档仍引用的新增文件。

## 多窗口

「新窗口」或 Ctrl / ⌘ + Shift + N 将当前笔记在独立窗口打开。窗口之间共享数据库，其他窗口修改后会刷新列表和未编辑的正文。存在未保存草稿时会保留本地输入，版本不匹配时可选择「另存副本」。块编辑与表格也会检查版本。

### 日记、书签与标签

在侧栏选日期后点「日记」，在当前笔记本中打开或新建当天的日记。选择「全部笔记」时使用第一个笔记本。默认目录为 daily note/年/月/年-月-日，按原版日期属性识别已改名的日记。支持常用数字年月日路径格式，遇到不支持的模板会停止创建。

「块编辑」可填写或清空文档书签与顶层块书签，也可给段落或标题追加标签。在侧栏点「书签」或「标签」可按当前笔记本浏览并跳转。转成纯文本再修改正文会重建子块，保留文档 ID、日期和文档书签。块书签、标签和原有子块 ID 可通过历史版本恢复。

### 批量管理标签

在侧栏选择一个笔记本或「全部笔记」，点「标签管理」。列表显示文档属性和普通正文中的标签，同名标签在多个位置出现时可以逐个跳转。块搜索的标签条件也可匹配文档属性。回收站中的笔记不参与。

- 选择一个标签并输入新的完整路径，点「预览重命名」。例如，把 `项目` 改为 `工作/项目` 会同时改名 `项目/进度`，保留 `项目组`。即使只有子标签被实际使用，也可以选择它们共同的父级。
- 勾选一项或多项，预览移除。只会删除明确勾选的标签及标签文字，未选中的子标签仍保留。正文里手工输入的普通井号文本不参与。最多同时移除 500 个标签，每个标签最长 1024 字节，不能含空层级、逗号、井号或控制字符。
- 预览显示范围、文档和出现次数。确认后所有修改作为一批提交。若预览后匹配文档或版本变化，请刷新后重新预览。关闭窗口或提交下一批之前，可用「撤销本批」一起恢复。若其中一篇发生新修改，整批撤销会取消，仍可查看每篇文档的历史版本。
- 此操作只修改本地副本。富标题、富表格单元格、旧式 `NodeTag`、自动生成和自定义块中的标签尚不参与。遇到不能安全移除的扩展字段和关联内容时会拒绝写入。原版收藏集的关联移除仍待支持。

可使用 `python3 tests/tag_compat.py` 在隔离目录对照原版思源的标签树、创建时间、重命名、移除和撤销结果。

### 标签自定义顺序

清空「标签管理」的筛选框，选中一个标签，点「上移」「下移」或拖到同级标签的上半部、下半部。移动父级时子树一起移动。移动不会修改正文和笔记历史。如果有可撤销的标签改动，继续排序前会提示撤销入口将失效。

- 同一批导入的笔记本共用工作空间顺序，当前笔记本不可见的已排序标签保留原位置。仅在某个笔记本重命名或移除标签时，若其他笔记本还在使用旧标签，会保留原来的排序项。
- 选择「全部笔记」且多个工作空间都有标签时按自然顺序合并显示。此时先选择一个笔记本才能排序。单独创建的本地笔记本各有独立顺序。
- 完整工作空间导入会读取 `data/.siyuan/tag-sort.json`。单独导入笔记本时不读取上级目录的排序。原始快照保留导入的文件字节，导出当前版本时写出编辑后的顺序。原来没有配置时，首次实际移动才生成文件。按篇更新会报告顺序差异，保留本地顺序。
- 仅支持版本 1 的排序文件，导入上限 16 MiB。未知版本、重复路径或非同级分组会保留原文件，按自然顺序显示，并拒绝可能改写该文件的操作。若另一窗口已改动顺序，需先刷新。

运行 `python3 tests/tag_order_compat.py` 可用原版思源核对移动、重命名、移除及撤销后的标签树和配置文件。

### 备份与独立恢复

点击「备份」在当前应用数据目录的 backups 下新建一个未加密的 SQLite 文件。它包含所有笔记本、已提交的历史、回收站、资源及附件。请先保存其他窗口的草稿并把备份另存到安全位置。同一磁盘上的副本无法防范磁盘损坏。

命令行工具只支持本应用数据库版本 6。请只打开自己信任的备份。下例从备份恢复到新目录，校验数据库结构、SQLite 完整性和外键。已有文件不会被覆盖。

```sh
cargo build --locked --no-default-features --bin obobsang-cli
target/debug/obobsang-cli backup /path/to/notes.sqlite /path/to/backup.sqlite
target/debug/obobsang-cli check /path/to/backup.sqlite
mkdir restored
target/debug/obobsang-cli restore /path/to/backup.sqlite restored/notes.sqlite
OBOBSANG_PROFILE="$PWD/restored" cargo run --locked
```

未设置 OBOBSANG_PROFILE 时仍使用默认目录。设置了 CARGO_TARGET_DIR 时请使用该目录下的 debug/obobsang-cli。

### 跨段格式、拆分和合并

- 打开「块编辑」，在文本框内选字，或在同段预览行里跨片段拖选。要一次调整多段文字，点「跨段格式」，在预览中拖选连续的顶层段落和标题。一次最多显示 500 个块，Ctrl / ⌘ + A 选中本次预览的文字。选区不能包含引用、链接、标签、图片、公式或其他特殊内容。
- 支持粗体、斜体、下划线、删除线、高亮、行内代码和清除格式。混合选区会补齐所选格式，全部已应用时再点一次会取消。预览内支持 Ctrl / ⌘ 配合 B、I、U 和反斜线，分别切换粗体、斜体、下划线和清除格式。当前块的草稿与选区格式一起保存，可一次撤销。
- 在顶层段落或标题的普通文字、基础样式文本框里放置光标，点「拆分段落」或按 Ctrl / ⌘ + Enter。前半部分保留原块 ID 和属性，后半部分成为有新 ID 的普通段落。单独按 Enter 仍在文本框内换行。
- 选中第二个普通段落，点「向上合并」可直接拼接相邻两段，保留第一段的 ID。第二段带有书签、额外属性或未知字段时会拒绝合并。合并和历史恢复都会检查本次要移除的块，若同一工作空间中仍有未放入回收站的文档引用它，操作会取消。此检查只覆盖已建立索引的块引用。

运行 `python3 tests/paragraph_compat.py` 可在临时目录中用原版内核回读和写回六份编辑结果，再由 Rust 导入验证。验证使用合成的父子文档。

### 数学公式

- 在「块编辑」的普通段落或标题里用「＋ 行内公式」追加公式，也可以选中一段普通文字并点「选区转公式」。点「＋ 公式块」在当前顶层块后插入独立公式。输入 LaTeX 源码，省略外围的美元符号。行内公式只能写一行，单条最多 32 KiB。已有公式可以在对应块内修改。富标题和富单元格中的公式只读。
- Markdown 文件导入与双栏预览识别 `$x^2$` 和独立的 `$$…$$`。独立公式的起止符可以各占一行。阅读时点击公式查看源码，文档内查找按源码匹配并突出显示整条公式。
- 应用按可见区域分批调用本机 Rust 子进程，用 math-core 转为 MathML，WebView 仅重建允许的数学元素与属性。每批最多 32 条、合计 64 KiB，超时为 3 秒。排版不执行外部 TeX 命令，不下载字体或脚本。自定义宏、链接、部分环境及过于复杂的公式会显示源码，排版依赖系统数学字体。
- 旧库首次以可写方式打开时，对仍与原有结构投影一致的正文更新实体解码、公式分段和全文索引，不改变文档原件、结构、修订号、更新时间或历史。手动修改且不匹配的正文保留。

### 文档组织和导出

- 在选定笔记本中点「移动」，选择目标笔记本和父文档。可在本地笔记本之间或同批导入的工作空间内部移动整棵子树。回收站内的子文档也随之移动。若移动会改变笔记本专属附件或数据库的解析结果，应用会拒绝移动。原始快照保留导入时的目录。
- 「引用」逐条显示已保存的锚文字、所在段落摘要及标题内引用。可以按方向或未解析状态筛选，也可以搜索标题、摘要、锚文本和块 ID。点击反向引用跳到来源段落，点击正向引用跳到目标。未解析项定位到来源，便于手动检查。一次显示最多 500 条，每次加载 40 条。候选文档累计读取上限为 64 MiB。达到上限时会提示结果不完整。
- 「关系图」按方向显示与本文直接关联的文档，可在前 250 条结果中搜索、筛选并跳转。数字按引用的不同目标块计数。
- 导入整份工作空间后，选择笔记本并点「从模板新建」。可预览 templates 下的 UTF-8 Markdown 文件，支持本地时间表达式 `.action{now | date "2006-01-02"}`、日期偏移、ISO 周、变量和当前笔记的标题、属性与路径。未知指令会报错，不运行脚本、SQL 或网络请求。
- 支持在部分常规数据库视图中添加独立行，先保存单元格更改。支持无筛选的单选、多选分组。存在原版筛选、树形子项或自动填充日期时不支持新增。
- 结构化文档导出 Markdown 时转换常用格式、引用、标签、列表、表格和代码围栏。媒体只写入路径，不复制附件。嵌入查询和数据库视图不能完整转换。

桌面测试可另设 OBOBSANG_TEST_TEMPLATES 指向一个独立的思源测试工作空间，包含 data/templates/会议.md 和至少一个笔记本。模板正文应含「讨论事项」。

### 文件导入、属性和块搜索

「导入文件」可单独导入一批 UTF-8 的 .md、.markdown 或 .txt。文件名成为标题，Markdown 解析为原生块，支持列表、任务、代码围栏和表格。图片保留路径，需另外处理文件。原文保存在首版历史里，按最近 30 版的策略淘汰。不要将此功能当成永久存档。

「属性」可设置文档和子块的命名、别名、备注与部分 custom- 属性。Ctrl / ⌘ + Shift + F 打开「块搜索」，按笔记本、常见块类型及标签筛选。搜索结果保留前后文，点击可打开匹配文本所在的块，纯文本只能跳到文档。

### 本地加密快照

选定笔记本后打开「加密仓库」。创建时将当前版本导出为临时明文数据，再按思源 DejaVu 格式写入新的本地仓库。正常退出操作后清理临时目录。独立笔记本只导出该本，导入的工作空间导出同批全部笔记本及支持的资源。回收站、编辑历史和未保存的草稿不在其中。当前 SQLite 库仍是明文。

仅从可信仓库恢复。填写仓库目录及口令，或填写原版导出的 Base64 仓库密钥。使用 AES-256-GCM 保护对象，按原版规则压缩并分块。索引元数据公开且没有整体认证，无法防止回滚。默认恢复 refs/latest，生成独立的明文目录，不覆盖已有文件。可使用「工作空间」导入副本，与已导入文档 ID 冲突时请使用独立配置目录。

命令行工具从标准输入首行读取口令，不接受在终端直接回显输入。仅在可信设备上操作，用受保护的输入源传入。repo-create 递归读取指定目录的普通文件，空目录不会保留。它不会自动应用原版忽略规则。创建前请停止对源目录的写入。

```sh
cargo build --locked --no-default-features --bin obobsang-cli
target/debug/obobsang-cli repo-create /path/to/data /path/to/new-repo < /protected/key
target/debug/obobsang-cli repo-restore /path/to/new-repo /path/to/new-data < /protected/key
python3 tests/dejavu.py target/debug/obobsang-cli
```

最后一条命令用已缓存的原版 Go 模块在临时目录做双向兼容测试。需要相邻的 siyuanVIP/kernel 目录，可通过 --kernel 和 --toolchain 指定路径。

### 闪卡

选择导入的笔记本后，点「闪卡」浏览 V2 内置块卡、到期状态和手动复习集。支持已有可解析 V2 日志的制卡。完整导入且没有旧卡文件时，首次制卡会在本地副本初始化 V2。翻面自测不会写入评分或调整到期时间。尚不支持旧版卡库迁移、全部快照压缩布局及动态复习集。使用下列命令运行原版创建、Rust 制卡、原版评分和 Rust 回读的兼容性测试。

```sh
OBOBSANG_CARD_KERNEL=../.siyuan-dev/SiYuan-Kernel OBOBSANG_CARD_APP=../siyuanVIP/app cargo test --locked --no-default-features --test cards -- --include-ignored
```

### 只读接口与命令行

```sh
cargo build --locked --no-default-features --features server --bin obobsang-cli
printf '{}' | target/debug/obobsang-cli query /path/to/notes.sqlite /api/notebook/lsNotebooks
target/debug/obobsang-cli serve /path/to/notes.sqlite 0 < /protected/api-token
```

serve 仅在明确启动时监听 127.0.0.1。端口 0 由系统分配，启动后输出本机地址。从标准输入首行读取独立的高强度随机令牌（32 至 512 个可打印 ASCII 字符，不含空格）。客户端用 POST 提交 JSON 对象，携带 `Authorization: Token <令牌>`。不接受有 Origin 的请求、非本机 Host 或超过 64 KiB 的请求体。服务不会启动思源内核，也不会写入数据库。只读接口可访问该库中的所有笔记本，请妥善保管令牌。

目前支持以下 42 条只读路径。同一行的接口名共用第一列中的前缀。

| 前缀 | 接口名 |
|---|---|
| `/api/notebook/` | `lsNotebooks`、`getNotebookInfo`、`getNotebookConf` |
| `/api/attr/` | `getBlockAttrs`、`getBookmarkLabels` |
| `/api/bookmark/` | `getBookmark` |
| `/api/outline/` | `getDocOutline`、`getDocHeadingNumbers` |
| `/api/tag/` | `getTag` |
| `/api/filetree/` | `getPathByID`、`getHPathByID`、`getFullHPathByID`、`getHPathByPath`、`getHPathsByPaths`、`getIDsByHPath`、`getDocPaths` |
| `/api/filetree/` | `listDocTree`、`resolveDocPath`、`getDailyNoteInfo` |
| `/api/block/` | `checkBlockExist`、`checkBlocksExist`、`getBlockInfo`、`getBlockKramdown`、`getBlockKramdowns` |
| `/api/block/` | `getDocInfo`、`getDocsInfo`、`getDocTitle`、`getBlockIndex`、`getBlocksIndexes`、`getDocBlocksOrders`、`getBlockSiblingID` |
| `/api/block/` | `getHeadingChildrenIDs`、`getChildBlocks`、`getTailChildBlocks`、`getUnfoldedParentID`、`checkBlockFold` |
| `/api/block/` | `getRefIDs`、`getRefText`、`getBlockDefIDsByRefText`、`getContentWordCount`、`getBlocksWordCount`、`getTreeStat` |

查询块时需要已有思源格式的块 ID。纯文本笔记可先在桌面打开块编辑或导出 .sy，以生成持久的块 ID。支持未加密的普通笔记本，不能模拟发布权限、加密租约或笔记本本身作为文档。查询仅访问已保存的本地副本。

- 单个块或文档通常传 `id`，批量传 `ids`。`getDocsInfo` 还需要布尔值 `refCount` 和 `av`。`getDocPaths` 需要 `notebook` 和 1 到 128 个文档 ID。常规批量查询最多 500 个 ID，Kramdown 批量最多 50 个，支持常见块的 md 模式。
- `getNotebookInfo` 和 `getNotebookConf` 传 `notebook`。文档数、字节和修改时间根据本地活动笔记统计，普通草稿取正文的 UTF-8 字节数。配置按非管理员可见的字段返回，隐藏加密设置、创建目标与模板路径。该策略不等于完整的思源角色权限控制。本地令牌可以读取笔记内容、日记目标路径和书签，仅交给受信任的本机程序。
- `listDocTree` 传 `notebook` 和父文档的 `path`，例如 `/20261027110100-doc0001.sy`。按 ID 返回当前子树，最多 10 万项。与对照版本一致，单独的 `/` 不是可列举的文档目录。没有子文档的空目录在本地副本中无法与不存在的目录区分。
- `resolveDocPath` 传 `notebook`、起点 `start` 和标题数组 `segments`。起点用 `{"kind":"root"}` 或 `{"kind":"document","id":"文档ID"}`。例如 `["项目","甲/乙"]` 依次查找两层，第二层标题包含字面斜杠。同名时返回至多 128 项候选。路径版本对包含斜杠的旧标题按 Spec 6 计算，保留存档原文。
- `getDailyNoteInfo` 传 `notebook` 和可选的 `date`（如 `2024-02-29`），默认取本地当天。返回已有日记或目标建议，不创建文件。支持固定路径、`{{now | date "2006-01-02"}}` 等日期模板，以及从当前笔记本根目录开始的部分版本 2 结构化目标。
- `getDocOutline` 和 `getDocHeadingNumbers` 传文档或正文块的 `id`。前者用 `preview: true` 可在大纲开头插入文档标题。文档属性 `custom-sy-heading-number` 为字符串 `true` 时，阅读器和大纲下拉框也会显示十进制层级编号。编号按当前版本计算，正文和复制内容保持原样。独立的大纲折叠状态、个人编号预设和导出偏好尚未导入。
- `getBookmark` 和 `getBookmarkLabels` 均可传 `{}`。支持已索引的文档、段落、标题、分隔线和部分简单列表、引用块。复杂容器、图片和数据库书签的完整内容暂不支持，遇到这些类型可单独读取标签列表。
- `getBlockDefIDsByRefText` 传 `anchor`，按已保存的锚文本、名称、别名和文档标题精确匹配。默认忽略 ASCII 大小写，空值不返回匹配。名称和别名没有专用索引，大库查询可能耗时。多重归属、复杂容器和跨层标题的引用合并可能与原版有差异。
- `getTag` 查询全部活动笔记的标签树。支持传入 `sort` 选择名称、自然顺序、出现次数或创建时间排序，`ignoreMaxListHint` 设为 true 可取消默认 512 项的提示限制。默认保留越界时的整个顶层分支。父级次数只计直接标记。使用 `sort: 6` 读取自定义顺序。已排序项排在前面，未排序项按自然顺序补齐。若多个工作空间均有标签，则按自然顺序合并显示。接口不保存调用方的排序偏好。
- `getContentWordCount` 传 `content`，接受文本或 BlockDOM。只读统计不执行嵌入查询。`getTreeStat` 只返回正文统计，即使传入 `includeEmbed: true`。复杂 HTML、图片文字识别内容和部分货币格式尚未完全对齐。

有对应版本的思源内核与 app 资源时，可运行以下对照。测试创建临时工作空间及 SQLite 库，使用一次性令牌对照本机服务。笔记本列表只比较双方都导入的样本笔记本，批量路径按内容排序后比对，详情见 [迁移清单](MIGRATION.md)。

```sh
cargo build --locked --no-default-features --features server --bin obobsang-cli
python3 tests/api_native.py --http "${CARGO_TARGET_DIR:-target}/debug/obobsang-cli"
```

### 本地更新与历史快照

先选一个已导入的笔记本，点「更新」，输入最初导入的工作空间、data 或笔记本目录，预览同批笔记本的变化。旧版副本首次使用时须核对完整原始快照并绑定目录。建议先备份并暂停对源目录的写入。

- 默认勾选本地未修改的已有文档。可逐篇取消，也可选入已有笔记本中的新文档。勾选子文档会同时选中所需的新父文档，取消父文档时也会取消相关子文档。
- 冲突默认跳过。可对照本地和源版本的标题与正文，正文每栏最多显示 64 KiB 纯文本。选择保留本地会记住这次源版本，之后源文件有新变化时仍会提示冲突。采用源版本需要再次确认，保存完整内容并在历史中保留被替换的本地版本。
- 应用时会重新核对预览。漏选必要的新增父文档、漏选被引用的候选块所在文档，或仍有活动文档引用将被移除的块时，整批取消。相互引用的新增文档可以一起勾选。文档有重复 JSON 字段时不会导入。重新预览会保留仍可用的更新和新增选择。版本变化时请重新选择冲突处理方式。若已保存但界面刷新失败，可单独重试刷新，无需再提交。
- 原目录只读。导出当前版本包括后来选入的文档，导出初始快照仍保留首次导入时的文件。新增笔记本、源端移动、删除与资源变更仅提示。资源有变化时可能依赖这些资源的文档也会暂缓更新。暂不支持远端同步或逐段合并。

可用 `python3 tests/local_sync_compat.py` 在临时目录验证冲突处理、三级文档树、快照与当前版本的差异，并由原版内核回读导出的文档和引用。脚本默认使用相邻的 `../siyuanVIP/app` 和 `../.siyuan-dev/SiYuan-Kernel`。

加密仓库恢复支持「读取历史」和按 ID 恢复。创建时选择保留历史，会把可验证的旧对象复制到新仓库并去重，需要完整的本地历史和足够磁盘空间。上一份仓库保持不变。命令行用 repo-list 查看索引，可给 repo-restore 追加快照 ID，或给 repo-create 追加旧仓库路径。三条命令都从标准输入首行读取同一口令。历史列表不能代替所有对象的完整性检查。

### 编辑与外观

块编辑可保存后继续编辑，以及撤销和重做已提交的块操作。文本框内保留原生撤销，保存和撤销共享 30 条历史，切换编辑文档或遇到外部版本变化后重置会话栈。「外观」可设置明暗模式、配色、字号、行距和宽度。导入 theme.css 只提取部分十六进制颜色，不运行主题代码。设置保存在本机 WebView，独立于笔记数据库。

### 本地命令插件

从「插件」输入本机可信插件目录的绝对路径。可使用仓库自带的 examples/hello-plugin。安装只复制 plugin.json、index.js 和可选的 i18n/zh_CN.json 到本地数据库。必须先启用，再点击「读取命令」。安装和启用都不会自动运行代码。移除操作只删除本地数据库副本。

每次读取或执行命令会在新的短时子进程里运行 QuickJS，支持 CommonJS 的 require("siyuan")、Plugin、addCommand 的 callback、showMessage 及基础生命周期钩子。提供的接口不包括 DOM、网络、文件、笔记访问和持久状态。单次运行的 JS 堆上限为 64 MiB，执行配有中断与子进程超时。此机制没有操作系统级沙箱，请只运行可信代码。依赖原版工作台、Node.js、样式注入或异步外部服务的插件无法直接使用。

### 性能验证

运行 `python3 tests/query_benchmark.py` 可在独立进程对照 3 万篇合成笔记的最近列表、块候选和高入链数关系图。脚本只反映 SQLite 查询成本，并不测量 WebView 和桌面总占用。

## 阅读和复习

- Ctrl / ⌘ + F 在当前文档内查找，F3 和 Shift + F3 切换前后结果，Esc 退出。支持普通文本和结构化文档。
- 阅读页会更新动态块引用的显示文字，静态锚文本不变。每篇最多更新 256 个位置，单条正文截取 512 个字符。显示结果不会改写导入原文或历史。
- 可直接勾选或取消有块 ID 的普通任务。自定义任务状态、缺少 ID 的任务和回收站保留只读。可通过历史恢复。
- 在普通笔记中选择「实时预览」，边写 Markdown 边看结果。预览不加载图片、链接或原始 HTML，只显示说明文字和源码。超过 1 MiB 的笔记会暂停预览。
- 在终端运行 `obobsang 'siyuan://blocks/20261122113000-oey5dc8?focus=1'` 可以在启动时打开已导入的文档或块。也可在搜索框粘贴链接后按回车。重复的块 ID 会提示手动选择。Debian 包提供该协议的可选打开方式。
- 「关系图」可切换局部图和全局图。全局图默认取同一工作空间最近 400 篇，最多显示 1200 条有向边，扫描 8192 条候选关系。筛选只作用于已载入的文档。
- 「资源与导出」里的「检查附件引用」只分析本地副本，涵盖同批笔记本、回收站、历史、原文、配置、模板和数据库视图。未扫描的工作空间目录和插件仍可能使用这些文件。结果仅用于排查，不执行删除。
- 在数据库里输入视图名称即可新建表格视图或重命名当前视图。先保存单元格修改再切换视图。新建表格沿用已有视图的列顺序，不复制筛选或分组。列 ID 或同列单元格地址重复时拒绝打开和写入，保留原始文件。已有画廊支持只读卡片、资源字段中的本地图片封面、字段排序和文字筛选。
- 闪卡「复习到期卡」和「自测」分开。前者在显示原文后提供重来、困难、良好和简单四档，使用本地 FSRS 排期并写入 V2 事件。块 ID 在同批工作空间内有歧义时，卡片会被隐藏并拒绝评分，检查范围包含回收站。仅支持具备可解析预设、允许复习的内置块卡，未实现提前学习和同源卡联动。

## 只读 MCP

`obobsang-cli mcp /绝对路径/notes.sqlite` 通过标准输入输出提供本地 MCP 服务，无需 server 功能。只将数据库路径交给可信的客户端，客户端可以读取库中笔记内容。每条请求为一行 JSON，最大 64 KiB，工具返回的文本不超过 8 MiB。

| 工具 | action | 范围 |
|---|---|---|
| notebook | list | 列出笔记本 |
| document | list、get | 最多 128 个直接子文档，按思源 ID 读取文档 |
| block | get、get_kramdown、batch_kramdown | 单块信息和 Kramdown，批量最多 50 个 ID |
| attr | get | 按块 ID 读取属性 |
| search | fulltext | 标题和块文字的字面检索，按类型排序，每页默认 32 条，最多 128 条 |

search 的 query 取 1 到 1024 个 UTF-8 字节，notebook 和 type 可用英文逗号分隔。仅接受值为 0 的 method、orderBy 和 groupBy。当前不提供任意 SQL、正则、语义或附件正文搜索。

## 从文件管理器打开文档

在 Debian 桌面上，安装包为 `.sy`、Markdown 和 `siyuan://` 链接提供可选的「打开方式」。只支持定位已导入的思源块链接。可以在终端执行 `obobsang --open "/绝对路径/笔记.md"`，每次传一个绝对路径或本机 `file://` 地址。命令行还支持 `.txt`，安装包不会将应用注册为通用纯文本处理程序。

- 启动时预览标题、路径和正文开头，正文最多显示 4 KiB。选择目标笔记本并点「导入副本」才会保存。Markdown 和纯文本上限为 8 MiB，思源文档上限为 32 MiB，解析后的正文上限为 8 MiB。仅接受 UTF-8 普通文件。文件在预览后改变时需重新打开。
- 本地有同 ID 的思源文档时可以打开本地版本。若在回收站，须先恢复。文档 ID 不明确时会拒绝重复导入。打开单个文件不包含其关联资源，整本迁移请用「工作空间」。
- Linux 下，同一用户和同一配置目录复用桌面进程。空启动只唤起主窗口。若只剩独立笔记窗口，再次启动会重建主窗口。连续打开的文件和块链接按顺序处理，已有对话框关闭后才继续。切换文档前会先保存草稿，保存失败时可先处理冲突或另存副本。
- 配置目录默认为 `$XDG_DATA_HOME/io.github.remedy4me.obobsang`，未设置 XDG_DATA_HOME 时位于 `~/.local/share` 下。可用 `OBOBSANG_PROFILE` 指定其他目录。一个配置目录下的工作空间副本共用 SQLite 数据库，块链接只在该库查找。尚未支持原版 `--workspace` 切换内核。
- 转发使用 Linux 抽象 Unix 套接字，双方校验有效用户 ID，按配置目录的设备号和 inode 区分，仅覆盖同一网络命名空间。最多暂存 32 个请求，转发消息上限为 32 KiB。后启动的进程成功退出表示请求已接收，导入仍需手动确认。退出整个应用会清空未处理的请求。

Linux 图形会话中，运行 `cargo build --locked --features smoke` 后执行 `python3 tests/launch_desktop.py "${CARGO_TARGET_DIR:-target}/debug/obobsang"`。脚本隔离测试库并依次核对取消、思源文件导入、Markdown 导入、同 ID 文档及块链接跳转。运行以下测试可验证启动竞争、队列、文件确认、草稿及主窗口重建。

```sh
cargo test --locked --no-default-features --test instance
node --test tests/launch_queue.mjs
python3 tests/instance_desktop.py "${CARGO_TARGET_DIR:-target}/debug/obobsang"
```

## Linux 本地开发包

在 Debian 13 amd64 构建桌面程序和 CLI 后，用本地脚本生成安装包。脚本使用 dpkg-deb、readelf、gzip 和常见系统工具，输出路径必须尚不存在。包中含桌面启动器，使用 shared-mime-info 和 desktop-file-utils 声明可处理的文件类型与协议，不写入默认程序设置。安装需要系统提供 GTK 3、WebKitGTK 4.1 等共享库。server 功能仅使 CLI 支持显式启动本机接口，桌面启动不会打开端口。

```sh
cargo build --locked --release --features server
scripts/package-deb.sh "${CARGO_TARGET_DIR:-target}/release" ./obobsang-local.deb
dpkg-deb --info ./obobsang-local.deb
pkgdir=$(mktemp -d)
dpkg-deb --extract ./obobsang-local.deb "$pkgdir"
python3 tests/desktop_associations.py "$pkgdir"
```

[Linux 启动内存实测与复测方法](PERFORMANCE.md)
