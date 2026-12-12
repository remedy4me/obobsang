# 原版桌面工作空间

在左上角主菜单打开 **工作空间列表**。当前项排在最上方，其他项按名称自然排序。标题栏显示当前名称。菜单、输入框、二次确认和进度通知都使用思源组件。

- **导入思源工作空间副本…** 先给副本起名，再在本机选择工作空间根目录、`data` 或单个思源笔记本目录。Linux 使用 GTK 的本地单目录选择器。选择器取消后没有导入记录。按“导入副本”后，桌面程序调用现有的 `Store::import_workspace`，只读源目录。完成后显示导入的笔记本和文档数，询问是否切换。取消切换仍保留刚导入的副本。
- **新建工作空间** 在当前应用配置根下建立独立空本。名称必须唯一，最长 64 字，禁止路径分隔符、控制符和 HTML 特殊字符。最多 256 项，含默认项。
- **切换** 在当前编辑与布局成功保存后写入下次启动选择，正常启动的应用随即重启。保存失败或取消时保留当前选择。原目录移动、断开或删除后，导入的副本仍可独立使用。这里没有双向同步、删除或覆盖命令。

## 范围和保护

原版 `app/src/menus/mainMenu.ts` 在 `workspaceList` 菜单使用 `/api/system/getWorkspaces`，并通过 Electron 选目录、调用 `checkWorkspaceDir` 和 `setWorkspaceDir`。原版 Go 在 `kernel/api/workspace.go` 返回路径及是否关闭。这里通过构建时模块替换菜单的数据来源，沿用原版组件。只对本机主窗口开放 `renderer_workspace`，没有新增 HTTP 接口、任意路径参数、远程连接或原件删除权限。网页仅能发送以下请求对象。

```json
{"action":"list"}
{"action":"create","name":"私人笔记"}
{"action":"import","name":"归档副本"}
{"action":"switch","id":"default"}
```

`list` 返回当前标识、显示名称列表、自动重启标志和回退标志。新配置标识为 Rust 在私有配置目录中创建的 32 位随机字母数字串。切换时只接受已登记的标识。名称不是路径。源目录不会返回网页。导入仅覆盖现有导入器支持的文档和资源，不复制原版账号、插件、全部历史和用户设置。原生目录选择器目前仅支持 Linux。

原有 `notes.sqlite` 等文件保留原位置。新增副本放在配置根下的 `.renderer-profiles/<id>/`，各自保存数据库、最近文档、外观、设置和布局。设置 `OBOBSANG_PROFILE` 时只使用给定配置根下的列表。显式 `--import-workspace` 保持原命令行行为，使用根配置，避免把命令行导入送到某个上次选中的副本。该模式切换后退出，须去掉此参数再启动，避免自动重放导入。

同一配置根只允许一个桌面进程管理列表。创建先用独立随机目录导入，成功后校验原列表并原子替换 `.renderer-profiles/index.json`。名称冲突、导入失败、目录链接和列表损坏时拒绝写入。启动会检查已选副本的关键文件和 SQLite 表，缺失或异常时回到默认配置并提示，不自动重建同名数据库。检查不替代完整数据库校验。列表本身损坏或默认配置也不可用时会停止启动，须恢复备份。进程被强制终止可能留下未登记目录，不会自动删除。导入期间请保持原目录不变，并预留足够的可用空间。

## 宿主接线

在 `renderer/upstream-loader.cjs` 解析出 `file` 后执行 `source = require("./workspace.cjs")(file, source);`。webpack 随即引入 `workspace.js`。在 `src/renderer/main.rs` 声明 `mod workspace;` 并将 `workspace::renderer_workspace` 加入 `tauri::generate_handler!`。在解析应用数据目录或 `OBOBSANG_PROFILE` 后、打开数据库之前执行以下操作。

```rust
let cli_import = std::env::args_os().skip(1).any(|v| v == "--import-workspace");
let profiles = workspace::Workspaces::open(&dir, cli_import)?;
let dir = profiles.dir().to_owned();
app.manage(profiles);
```

后续按选中的 `dir` 建立 Store、偏好、最近文档和样式。给 WebviewWindowBuilder 设置 `.data_directory(dir.join("webview"))`，使支持该接口的平台也隔离 WebView 数据。切换请求调用标准 `window.close()`。在主程序处理关闭请求时，保存失败或用户取消后调用 `profiles.finish(false)`。确认保存成功后、实际关闭前只调用一次 `profiles.finish(true)`。返回 `Ok(true)` 应调用 `app.request_restart()`，`Ok(false)` 走正常退出，`Err(message)` 应保留本窗口、解除关闭锁并提示。不要在失败后强制销毁窗口。

## 回归

```sh
cargo test --offline --locked --no-default-features --test renderer_workspace
cargo clippy --offline --locked --no-default-features --test renderer_workspace -- -D warnings
node renderer/workspace.test.cjs
```

最后一条需已准备原版源码及依赖，也可传入本地 `app/` 目录。桌面验证请使用临时 `OBOBSANG_PROFILE` 和合成工作空间，观察导入取消、导入统计、拒绝重名、文本编辑后切换、重启显示目标本、切回后编辑内容保留、带命令行导入时不自动重启。不要使用真实笔记做破坏性测试。
