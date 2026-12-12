# 构建原版思源界面并回归测试

## 准备环境

需要 Rust 2024 工具链、Tauri 2 平台依赖、Node.js、pnpm、Git、tar。这个版本在 Linux 用 Node.js 24 和 pnpm 12.6.0 验证。Linux 还需 GTK 3、WebKitGTK 4.1、X11 等开发包，Windows 需 WebView2。Tauri 的 [前置依赖](https://v2.tauri.app/start/prerequisites/) 按系统列出了安装方法。

原版源码固定为 [siyuan-note/siyuan 的 e92c59dc](https://github.com/siyuan-note/siyuan/tree/e92c59dc5665e3e0240fb75f64f70e0400f4861a)，版本 3.9.0-beta.11。保留上游 AGPL 许可和资源来源。脚本只提取指定提交的文件，使用上游锁文件安装构建依赖，不执行依赖安装脚本。生成物留在 `renderer/.work/` 和 `renderer/dist/`，无需提交。

## 编译和运行

从 obobsang 仓库根目录执行。首次运行需要下载上游源码与构建依赖。

```sh
node renderer/prepare.cjs
node renderer/build.cjs
cargo build --locked --features original-ui --bin obobsang-siyuan
```

如果本机已有包含固定提交的原项目克隆，可用 `node renderer/prepare.cjs ../siyuanVIP` 代替第一条。已缓存 pnpm 依赖时可追加 `--offline`。脚本按固定提交取文件，忽略原仓工作区里的本地修改。仅修改 Rust 时复用已经编译的前端，修改桥接脚本或上游适配时重新执行 `node renderer/build.cjs` 后再构建 Rust。

以下命令在 Unix 终端运行，启动时会打开真实桌面窗口。先使用单独的临时配置，退出后保留其路径。

```sh
export OBOBSANG_PROFILE="$(mktemp -d)"
printf '%s\n' "$OBOBSANG_PROFILE"
cargo run --locked --features original-ui --bin obobsang-siyuan
```

要导入一份未加密的思源资料副本，用下面的命令替代第一次启动命令。把 `COPY` 指向已有的测试副本，支持工作空间或 data 目录的绝对路径。

```sh
COPY=/absolute/path/to/test-workspace
cargo run --locked --features original-ui --bin obobsang-siyuan -- --import-workspace "$COPY"
```

重启时继续使用同一个 `OBOBSANG_PROFILE`，去掉 `--import-workspace`。导入创建独立 SQLite 副本。编辑不会自动写回原来的 .sy 文件。当前专用配置未整体加密。未指定环境变量时在应用本地数据目录的 `renderer/` 子目录启动。避免与回退版同时写入同一个数据库。

## 代码位置

| 要查的问题 | 入口 |
|---|---|
| 上游版本、提取的资源范围 | [prepare.cjs](../renderer/prepare.cjs) |
| webpack 与上游桌面源文件适配 | [build.cjs](../renderer/build.cjs)、[upstream-loader.cjs](../renderer/upstream-loader.cjs) |
| 请求顺序、会话通知、错误 | [bridge.js](../renderer/bridge.js)、[Tauri 配置](../renderer/tauri.conf.json) |
| 窗口控件、拖动和导航约束 | [上游转换](../renderer/platform.cjs)、[标题栏](../renderer/window.js)、[窗口命令](../src/renderer/window.rs) |
| 关窗、失败恢复与切换 | [恢复与复测](renderer-recovery.md)、[工作空间](renderer-workspace.md) |
| 上传、本地资源与数据库 | [图片](renderer-media.md)、[数据库事务](av-renderer-transactions.md)、[分组和预览](renderer-av-ops.md) |
| 过滤 AI 功能和旧资源 | [上游转换与构建检查](renderer-no-ai.md) |
| Tauri 命令和路由分派 | [main.rs](../src/renderer/main.rs)、[布局持久化](../src/renderer/prefs.rs) |
| 已打开的文档与版本绑定 | [renderer.rs](../src/api/renderer.rs)、[文本事务](renderer-transactions.md) |
| 文档读取和原生结构 | [page.rs](../src/api/page.rs)、[BlockDOM](../BLOCKDOM.md) |
| Rust 接口及权限 | [只读分派](../src/api.rs)、[写入范围](write-api.md) |

## 最小验证

```sh
node renderer/window.test.cjs
node renderer/workspace.test.cjs
node renderer/saves.test.cjs
node renderer/no-ai.test.cjs renderer/.work/e92*/app renderer
cargo fmt --all --check
cargo test --locked --no-default-features --features server \
  --test renderer_config --test renderer_tree --test renderer_books \
  --test renderer_transactions --test renderer_sessions --test api_protyle --test api_av \
  --test renderer_recent --test renderer_styles --test renderer_nav --test renderer_media --test renderer_edit \
  --test renderer_workspace --test renderer_formats --test av_visual --test av_groups --test av_row_flow --test av_options
cargo test --locked --features original-ui --bin obobsang-siyuan
cargo clippy --locked --all-targets --all-features -- -D warnings
```

先按[桌面脚本](renderer-recovery.md)在独立 Linux 显示器中执行空白首篇、快速退出和冲突恢复。再在真实窗口里新建或打开一篇笔记，输入一段能精确识别的文字，换行，撤销再重做。改标题，切换文档，退出，再从相同配置启动。核对打开的标签、展开的树、正文、引用、标题和状态栏。另开临时副本测试同一文档的并发冲突和写入失败，确认旧版本没有覆盖新版本。

## 原版内核对照

这些测试另需本机的原版内核和配套资源。默认测试夹具约定为同级 `../siyuanVIP/app` 和 `../.siyuan-dev/SiYuan-Kernel`。测试在临时目录准备数据并连接环回地址。系统环境不具备这些条件时，记录未跑的检查，不得据此宣称与 Go 对照通过。

```sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --locked --no-default-features --features server \
  --bin obobsang-cli --example api_fixture --example api_inventory \
  --example renderer_probe --example renderer_tree_interop \
  --example renderer_recent_probe --example renderer_styles --example renderer_av_write --example renderer_av_ops
python3 -B tests/renderer_native.py --probe "$CARGO_TARGET_DIR/debug/examples/renderer_probe"
python3 -B tests/renderer_recent_native.py "$CARGO_TARGET_DIR/debug/examples/renderer_recent_probe"
python3 -B tests/renderer_styles_native.py "$CARGO_TARGET_DIR/debug/examples/renderer_styles"
python3 -B tests/renderer_tree_compat.py
python3 -B tests/renderer_books_compat.py
python3 -B tests/renderer_nav_compat.py
python3 -B tests/renderer_av_write_native.py
python3 -B tests/renderer_av_ops_native.py
python3 -B tests/renderer_transactions_native.py
python3 -B tests/renderer_formats_native.py
python3 -B tests/api_protyle_native.py
python3 -B tests/api_av_render_native.py
```

编辑器格式专项会用合成数据核对代码块、数学公式、任务列表、基础表格及引用的事务响应与 DOM。它和事务专项都会自行运行需要原版回放数据的 Rust 测试。另一个 `tests/renderer_edit_native.py` 需要同一篇合成文档及匹配的操作记录，普通发布构建不输出正文，不要用用户资料生成跟踪记录。

## 更新接口清单

```sh
cargo run --locked --no-default-features --example api_inventory -- \
  ../siyuanVIP/kernel/api/router.go > docs/api-coverage.csv
git diff -- docs/api-coverage.csv
```

核对行数、AI 排除项及差异，再更新 [统计口径](roadmap.md#接口统计) 和 [迁移记录](../MIGRATION.md)。新建桌面专用能力不应扩大公共接口权限。
