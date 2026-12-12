# 本地插件入口与面板

## 试用阅读计数

1. 在「插件」中输入本仓库 `examples/panel-plugin` 的绝对路径，安装副本并启用。插件默认禁用。请先检查来源和脚本。
2. 点击「加载入口」，核对插件名和授权范围，再点击「授权加载」。关掉插件管理窗口，左上方会出现带有插件名的入口栏。加载只对当前窗口有效，开新窗口或重启需要重新授权。
3. 点击「阅读计数」打开菜单。在「阅读详情」中查看计数和记录一次阅读。也可直接打开「阅读侧栏」，或者在菜单的「快速记录」下操作。初始计数为零时不能减去一次。
4. 插件消息和面板内容可能已经显示新值。检查宿主列出的 `reading.json`、操作类型和字节数后，点击「确认保存」才会写入。取消或关闭面板放弃更改。保存后点击「刷新入口」，即可用新数据继续。
5. 右键点击「阅读计数」或点击「···」可预览清空计数。点击入口条上的「×」只卸载当前窗口的入口，不删除私有数据。用「读取命令 → 查看阅读次数」也能核对已保存的值。

## 开发接口

示例使用与思源相同的 CommonJS 入口和 `require("siyuan")`。推荐在 `onload` 或 `onLayoutReady` 注册，在明确的点击回调内读取或更新插件自己的数据。示例还演示了复用同一段渲染逻辑生成停靠栏与自定义页签。

| 调用 | 本地支持 |
| --- | --- |
| `Plugin.addTopBar({id, title, icon, position, callback, contextMenu})` | 使用 `iconBook` 等标准图标 ID。宿主显示文字，左侧入口排在前面。同一 ID 再注册会替换，支持 `removeTopBar(id)`。右键菜单回调收到菜单对象。 |
| `new Menu(id, closeCB)` | `addItem`、`addSeparator`、`open`、`close`。支持静态 `submenu`、`index`、`checked`、`disabled`、`ignore`、`click`。子菜单以缩进显示。按钮回调收到虚拟事件，坐标与边界均为零。 |
| `addDock({id,type,config,data,init})` | 使用 `config.title` 生成侧栏入口。默认 ID 是 type，可 `removeDock(id)`。点击时调用 `init(custom)`，其中 `this === custom`。 |
| `addTab({type,init})` 和 `openTab({app,custom:{id,title,data}})` | 仅允许已注册的本插件自定义页签，ID 为 `this.name + type`。在显式操作中打开，显示为独立宽面板。支持 `this.element`、`this.type`、`this.data`。 |
| 面板内容 | 只在面板运行环境中提供简化的 `document`。用 `createElement` 生成标题、段落、常见文本容器、分隔线及纯文字按钮。支持 `textContent`、`innerText`、`append`、`appendChild`、`replaceChildren`。按钮支持 `onclick`、`addEventListener("click", fn)` 和 `disabled`。 |
| `loadData`、`saveData`、`removeData` | 沿用安装副本的私有 JSON 存储。面板操作需要额外确认后才会写入。命令、设置和选区接口沿用各自的授权与保存规则。 |

停靠栏和自定义页签共用一块独立的非模态区域，同一时间显示一个。位置、图标、样式、尺寸、快捷键及原生页签生命周期不还原。没有真实的浏览器 DOM、选区、笔记、文件系统、网络、Node.js 或 Tauri 接口。插件提供的 SVG、HTML、样式、URL 和事件处理代码不会传入 WebView。非空 `innerHTML`、自定义顶栏元素、动态子菜单、任意链接、打开文档等请求不受支持。表单请使用[设置接口](plugin-settings.md)。

## 执行与保存边界

- 加载和每次点击都在新的 QuickJS 子进程中执行。宿主只接受通过 Rust 校验的文字、行类型、缩进和按钮可用状态。入口、菜单和面板均由宿主绘制，插件显示的消息不代表已经提交。
- 每次点击会重放此前操作以重建回调。逐步核对原来显示的内容、点击位置及可用状态，展示不一致时中止。请避免用当前时间或随机值生成按钮和内容。回调中的运行时状态只在这条操作路径内有效。没有常驻后台脚本。关闭宿主面板不会执行插件的关闭钩子。
- 初始化、此前操作及卸载期间的写入不纳入本次确认。仅最后一次用户操作可以申请写入。异常、超时、超限及未处理的 Promise 拒绝均放弃本次结果。确认时不会再次执行插件。宿主用绑定窗口和安装版本的单次凭证保存，凭证有效期 120 秒，每个窗口最多一份，合计最多 32 份。若其他窗口已改写、停用、清空或重新安装插件，请在管理窗口重新加载。
- 每个窗口最多加载 8 个插件。单个插件最多 16 个顶栏按钮、8 个停靠栏、16 个自定义页签。顶栏按钮、快捷菜单与侧栏入口合计不超过 24 个。每屏最多 96 行，菜单最多嵌套 4 层，内容最多 64 KiB。一条路径最多 8 步，合计不超过 192 KiB。超过限制时请从入口重新开始。
- 每个安装副本最多 128 项私有 JSON，单项最多 64 KiB，总计最多 256 KiB。沿用 64 MiB QuickJS 堆、384 KiB 栈和父进程 3 秒超时。Linux 下单次执行的线程 CPU 时间最多 500 毫秒，实际经过时间最多 2 秒。其他平台保留原有 500 毫秒计时。

## 可重复验证

```sh
cargo test --offline --locked --no-default-features --lib plugin_runtime::
cargo test --offline --locked --no-default-features --test plugin_data --test plugins
cargo clippy --offline --locked --no-default-features --lib --test plugin_data --test plugins -- -D warnings
node tests/editor_commands.js
node tests/plugin_panels_ui.mjs
node tests/plugin_panel_native.cjs
python3 -B tests/plugin_panel_desktop.py /path/to/obobsang
```

离线对照脚本依赖相邻的 `../siyuanVIP/app` 源码及其已安装的 TypeScript。它直接转译 `src/plugin/index.ts`、`src/plugin/Menu.ts`、`src/layout/dock/Custom.ts` 和 `src/plugin/API.ts` 的桌面 `openTab` 分支。两边只运行随仓库提供的阅读计数示例，比较入口、菜单、禁用态、停靠栏、标签面板、消息和保存内容。原版窗口、文件、布局和存储使用内存替身。该对照不覆盖原版完整浏览器界面，也不能用来执行外部插件。

桌面脚本需要带 `smoke` 功能的程序，它在临时配置内启动两次，验证授权、菜单、侧栏、取消、保存、重启及停用，并用只读 SQLite 检查最终计数。Linux 另可把测试输出中的 `plugin_data` 可执行文件传给 `python3 -B tests/plugin_budget.py`，核对正常、暂停与超时路径。
