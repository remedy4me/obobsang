# 原版桌面工作空间

在左上角主菜单打开 **工作空间列表**。当前项排在最上方，其他项按名称自然排序。标题栏显示当前名称。菜单、输入框、二次确认和进度通知都使用思源组件。

- **导入思源工作空间副本…** 先给副本起名，再在本机选择工作空间根目录、`data` 或单个思源笔记本目录。Linux 使用 GTK 的本地单目录选择器。选择器取消后没有导入记录。按“导入副本”后，桌面程序调用现有的 `Store::import_workspace`，只读源目录。完成后显示导入的笔记本和文档数，询问是否切换。取消切换仍保留刚导入的副本。
- **新建工作空间** 在当前应用配置根下建立独立空本。名称必须唯一，最长 64 字，禁止路径分隔符、控制符和 HTML 特殊字符。最多 256 项，含默认项。
- **切换** 在当前编辑与布局成功保存后写入下次启动选择，正常启动的应用随即重启。保存失败或取消时保留当前选择。原目录移动、断开或删除后，导入的副本仍可独立使用。这里没有双向同步、删除或覆盖命令。
- **备份当前笔记库…（Linux）** 先确认所有编辑已保存，再在原生选择器中选一个应用配置之外的本地目录。程序为当前 `notes.sqlite` 创建并校验独立副本，不覆盖同名文件。取消不生成文件；有未确认编辑时停止，不会报告备份成功。SQLite 副本不等于完整工作空间备份，不包含独立设置、界面布局和未确认的编辑记录，也不代替思源 `data` 导出。
- **导出思源数据…（Linux）** 保存后生成新的 `obobsang-export-…/data` 目录，不覆盖既有输出，也不回写源库。导出支持一个本地笔记本或单个导入组；多个独立范围、原版不会识别的笔记本目录均明确拒绝，不默默漏本。导出是明文，需要本地临时 SQLite 副本和目标盘可用空间。此操作不迁移账号、设置或未确认的编辑，不是全量资料恢复。

导出选择器可新建目标目录。导入选择器继续只读，不允许新建目录。备份及导出都在保存检查通过后显示进度，并在取消、失败或成功后关闭进度提示。

## 范围和保护

原版 `app/src/menus/mainMenu.ts` 在 `workspaceList` 菜单使用 `/api/system/getWorkspaces`，并通过 Electron 选目录、调用 `checkWorkspaceDir` 和 `setWorkspaceDir`。原版 Go 在 `kernel/api/workspace.go` 返回路径及是否关闭。这里通过构建时模块替换菜单的数据来源，沿用原版组件。只对本机主窗口开放 `renderer_workspace`，没有新增 HTTP 接口、任意路径参数、远程连接或原件删除权限。网页仅能发送以下请求对象。

```json
{"action":"list"}
{"action":"create","name":"私人笔记"}
{"action":"import","name":"归档副本"}
{"action":"switch","id":"default"}
{"action":"backup"}
{"action":"export"}
```

`list` 返回当前标识、显示名称列表、自动重启标志和回退标志。新配置标识为 Rust 在私有配置目录中创建的 32 位随机字母数字串。切换时只接受已登记的标识。名称不是路径。源目录不会返回网页。导入仅覆盖现有导入器支持的文档和资源，不复制原版账号、插件、全部历史和用户设置。原生目录选择器目前仅支持 Linux。

原有 `notes.sqlite` 等文件保留原位置。新增副本放在配置根下的 `.renderer-profiles/<id>/`，各自保存数据库、最近文档、外观、设置和布局。设置 `OBOBSANG_PROFILE` 时只使用给定配置根下的列表。显式 `--import-workspace` 保持原命令行行为，使用根配置，避免把命令行导入送到某个上次选中的副本。该模式切换后退出，须去掉此参数再启动，避免自动重放导入。

同一配置根只允许一个桌面进程管理列表。创建先用独立随机目录导入，成功后校验原列表并原子替换 `.renderer-profiles/index.json`。名称冲突、导入失败、目录链接和列表损坏时拒绝写入。启动会检查已选副本的关键文件和 SQLite 表，缺失或异常时回到默认配置并提示，不自动重建同名数据库。检查不替代完整数据库校验。列表本身损坏或默认配置也不可用时会停止启动，须恢复备份。进程被强制终止可能留下未登记目录，不会自动删除。导入期间请保持原目录不变，并预留足够的可用空间。

## 当前实现

构建时由 [上游适配](../renderer/upstream-loader.cjs) 接入工作空间菜单。[桌面入口](../src/renderer/main.rs) 打开配置列表并确定工作空间，再用选中的目录建立数据库、[恢复记录](renderer-recovery.md)、偏好、最近文档和样式。对支持此接口的平台，WebView 数据目录也分开保存。

[工作空间命令](../src/renderer/workspace.rs) 只接受本地窗口的操作请求。切换先登记目标，再经过正常的[关窗保存](../src/renderer/close.rs)。成功后写入下次启动项并按当前模式重启或退出。取消或保存失败时清除本轮切换意图。Linux 离线窗口已实测菜单中新建工作空间，重新启动后在副本中新建笔记本、输入首篇标题和正文、退出后再读。图形选择器的导入和自动重启还需逐项实测。

## 回归

```sh
cargo test --offline --locked --no-default-features --test renderer_workspace
cargo clippy --offline --locked --no-default-features --test renderer_workspace -- -D warnings
node renderer/workspace.test.cjs
```

最后一条需已准备原版源码及依赖，也可传入本地 `app/` 目录。桌面验证请使用临时 `OBOBSANG_PROFILE` 和合成工作空间，观察导入取消、导入统计、拒绝重名、文本编辑后切换、重启显示目标本、切回后编辑内容保留、带命令行导入时不自动重启。不要使用真实笔记做破坏性测试。

Linux CI 在各自独立的显示和 D-Bus 会话中执行[图形导入与重启](../tests/renderer_workspace_desktop.py)、[失败回滚](../tests/renderer_workspace_rollback_desktop.py)和[笔记库备份](../tests/renderer_workspace_backup_desktop.py)。本机复测也应使用独立 Xvfb，并传入原版桌面二进制；不要让测试操作日常桌面。

```sh
for script in renderer_workspace_desktop.py renderer_workspace_rollback_desktop.py renderer_workspace_backup_desktop.py; do
  dbus-run-session -- xvfb-run -a -s "-screen 0 1366x850x24 -nolisten tcp" \
    sh -c 'python3 -B "tests/$1" --binary "$2" --private-display "$DISPLAY"' \
    sh "$script" "${CARGO_TARGET_DIR:-target}/debug/obobsang-siyuan" || exit 1
done
```

独立的[导出回读脚本](../tests/renderer_workspace_export_desktop.py)使用原版窗口生成 `data`，随后让从固定源码构建的思源 Go 内核读取另一个临时副本，核对笔记本、文档和最后一次输入。测试内核不随程序分发。这些检查不代替完整配置备份、复杂资料迁移或其他系统的桌面验收。
