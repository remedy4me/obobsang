# 选区、块菜单与插件事件

## 试用

在「插件」安装本地目录 [examples/event-plugin](../examples/event-plugin/)，核对来源后手动启用「选区与块菜单」。安装默认停用。启用后也不会订阅编辑器变化、监听键盘或在右键时运行插件。

1. 在纯文本笔记选中一段文字，打开「选区命令」，选择 `obobsang-events`。核对将授权的文字，点击「授权选区并读取菜单」。
2. 选择「给选区加引号」或「文本工具」下的「转为大写」。对照原文与结果，可展开转义文字查看换行、空白及方向控制符。取消将放弃预览。点击「替换所选文字」才会生成新修订，可在历史中恢复。相同的加引号回调也能通过「读取命令」运行。
3. 在结构化文档的块编辑器里，先保存当前改动。全选顶层段落或标题内唯一文字片段的内容，查看将一并授权的块 ID、类型，点击「授权整块并读取块菜单」。可选择「查看块信息」或「标记待核对」。应用后可用块编辑器的撤销和重做。
4. 只需要文字时仍可点选区菜单。光标处的空选区不会发送正文，示例的两个选区操作此时均禁用。

授权只涉及所选插件。插件可读取自身的本地 JSON 数据，无法从这些接口读取其他插件或笔记。生成菜单及预览期间的插件数据修改一律丢弃。插件消息和菜单标签均由插件提供，不能作为保存凭据。请只授权可信插件读取敏感文本。

## 开发接口

原版参照为 `app/src/plugin/EventBusCore.ts`、`app/src/plugin/EventBus.ts` 的 `emitOpenMenu`、`app/src/menus/Menu.ts` 的 `subMenu`，以及 `app/src/menus/protyle.ts` 和 `app/src/protyle/gutter/index.ts` 的事件调用点。

| 接口 | 当前支持 |
| --- | --- |
| `this.eventBus.on(type,fn)`、`once`、`off`、`emit` | 同一实例内按注册顺序同步调用，按函数身份去重，单次监听在调用前移除。支持嵌套派发、移除监听、`event.detail`、`preventDefault` 和 `stopImmediatePropagation`。取消默认行为使 `emit` 返回 false。可用 `new EventBus()` 创建独立的内部总线。 |
| `open-menu-content` | `detail.menu`、`protyle`、`range`、`element`。元素只提供授权文字的 `textContent`、`innerText`。不给块 ID、类型、相邻文字、标题或真实偏移。 |
| `click-blockicon` | `detail.menu`、`protyle`、`blockElements[0]`。额外提供块全文、`dataset.nodeId`、`dataset.type`、对应的 `getAttribute`。仅一个带标准 ID 的非空顶层段落或标题，必须全选唯一的普通文本或基础样式片段。 |
| `menu.addItem`、`addSeparator` | 位置索引、文本标签、忽略、勾选、禁用、分隔线、静态嵌套菜单、同步或异步 `click`。注册菜单的事件监听器须同步完成，返回 Promise 会中止本次操作。 |
| 选区与替换 | `getSelection()`、`getActiveEditor()`、`protyle.toolbar.range` 仅提供授权选区的有限替身。派发菜单事件时只读。菜单项回调可用 `insertContent({data,range})`、`range.deleteContents()` 等提出纯文字变更，遵守与选区命令相同的限制。 |

宿主每次只向一个插件的主总线发送用户授权的事件。没有跨插件广播、后台订阅、原生菜单注入、真实 DOM、外部请求、系统命令或文件访问。自定义事件目标、浏览器事件传播树、绑定 DOM、动态子菜单、任意脚本或 HTML 渲染不受支持。不能在一次操作中处理多个块、复合片段、标签、链接、折叠内容或任意文档路径。

## 宿主校验与资源限制

- 打开菜单和点击菜单项各使用新的 QuickJS 子进程。点击时仅重放同一安装版本、同一选区与事件，校验整份菜单的可见文字、顺序、层级、类型和可用性。请不要用时间或随机数生成标签。重新运行的回调仍可能产生不同内容，因此宿主始终展示实际替换结果。应用时不再次运行插件。
- 菜单凭证只允许预览一次，写入凭证只允许应用一次。每个窗口最多保留一份选区授权，最多 64 个窗口，凭证各自有效 3 分钟。切换插件、切换操作、取消、关闭或授权过期后请重新开始。文档版本、所选文字、插件安装或数据版本变化时会拒绝过期结果。提交时在 SQLite 事务中再次核对。
- 选区和替换文本各最多 64 KiB。每个执行实例最多 256 个活动监听器、1024 次派发。菜单最多 96 行、4 层嵌套、64 KiB，每行标签最多 512 字节。插件只向宿主提供受校验的数据，标签和消息按纯文字绘制。
- 沿用 64 MiB QuickJS 堆、384 KiB 栈、父进程 3 秒超时。Linux 限制单次执行线程 CPU 时间 500 毫秒、实际时间 2 秒。异常、超限、未处理的 Promise 拒绝或未完成任务均放弃结果。错误不会清空笔记或提交插件存储。

## 复验

```sh
cargo test --offline --locked --no-default-features --test plugin_data --test plugins
cargo test --offline --locked --no-default-features --lib plugin_runtime::
cargo clippy --offline --locked --no-default-features --lib --test plugin_data --test plugins -- -D warnings
node tests/plugin_events_native.cjs
node tests/plugin_events_ui.mjs
node tests/editor_commands.js
node tests/plugin_panel_native.cjs
node tests/plugin_panels_ui.mjs
python3 -B tests/plugin_events_desktop.py /path/to/obobsang
```

原版对照使用相邻 `../siyuanVIP/app` 已安装的 TypeScript 和提供 CustomEvent 的 Node，实际转译原版事件总线及子菜单。只运行仓库自带示例，比较派发轨迹、两类菜单、嵌套项、禁用状态、回调和命令结果。原版编辑器和插件基类使用内存替身。UI 单测模拟对话框节点，覆盖重复点击、纯文本显示和失效菜单。桌面脚本使用带 `smoke` 功能的程序和临时配置，结束后只读检查本次生成的 SQLite 文件。Linux 可将测试输出的 `plugin_data` 可执行文件传给 `python3 -B tests/plugin_budget.py` 复核进程时间限制。
