# 本地插件设置与条件命令

在「本地插件」中安装 [示例插件](../examples/settings-plugin) 的目录副本，启用后点「设置」，填写称呼、语气和附言，保存后点「读取命令」和「显示问候」。称呼为空时命令变灰。安装及启用均不会自动运行脚本。

**只安装可信脚本，勿输入密钥、密码或敏感信息。** 设置保存在当前安装副本的私有 JSON 数据中，没有加密。保存会执行插件代码，这些代码可以改动该副本的全部插件数据。插件继续使用独立、一次性的 QuickJS 进程，没有主窗口 DOM、应用 IPC、笔记查询、网络、文件系统或 Node.js 绑定。宿主对交互数据作校验，未提供操作系统级安全沙箱。

## 支持的思源接口

参考原版 `app/src/plugin/Setting.ts` 和 `app/src/plugin/commandAdapter.ts`。

- 从 `require("siyuan")` 导入 `Plugin` 和 `Setting`，设置 `this.setting = new Setting({confirmCallback, destroyCallback})`，使用 `addItem({title, description, createActionElement})`。建议在工厂函数中创建控件，便于同一插件兼容普通命令、选区命令和设置。也支持在设置阶段构造 `actionElement`，以及自定义 `openSetting()` 调用 `Setting.open()`。设置阶段提供模拟的 `document.createElement` 创建表单控件。[插件面板](plugin-panels.md)中的同名接口使用独立的文字和按钮模型。
- 支持单行文本、复选框、多行文本、单选下拉框。用 `document.createElement("option")` 或 `new Option(label,value)` 创建选项，以 `appendChild`、`append` 或 `add` 添加。通过 `value`、`checked` 取值。设置需有确认回调，暂不支持自动保存、动态联动表单、窗口控制、HTML、自定义 DOM、密码或文件控件。
- 宿主使用固定的原生表单元素，标题和说明按纯文本展示。每次打开设置重新初始化脚本，只读取表单并丢弃该次数据变更。取消不会再次执行脚本。保存时重新生成表单并核对各字段，包括初始值和选项。先填入全部新值，再逐项触发发生变化的控件的 `input` 和 `change` 处理器，按顺序等待确认回调、销毁回调和插件卸载。任一步失败均放弃本次写入。动态生成的随机字段或当前时间等初始值可能导致校验失败。
- 多窗口使用安装副本的数据版本作并发校验。数据变化、清空、重新启用或重新安装都会使原表单失效。遇到版本错误，请取消，刷新插件列表后重新打开设置。
- 命令名称依次取 `langText`、`this.i18n[langKey]` 和 `langKey`。沿用本地安装时复制的语言文件。支持 `when(context)` 控制显示，`enabled(context)` 控制可用性，需同步返回布尔值，直接执行时重新校验。普通命令传入 `source="commandPanel"` 和 `focus="global"`，支持 `callback`、`globalCallback` 和未绑定特定界面的 `execute`。具备多种实现时优先 `execute`。不支持文件树命令、停靠栏专用命令回调和全局快捷键。
- 选区命令仍需显式授权。只有在授权的对应命令执行阶段才检查编辑器条件，条件中可以判断 `range.collapsed`，不能获取选中文字、插入内容或读取文档。原有选区回调仍仅能访问已授权的片段，替换需用户预览确认，插件数据变更不保存。

## 限制和验证

单表最多 32 项，每个下拉框最多 128 个值互异的选项。单行和多行文本分别限 4096 和 16384 个 UTF-8 字节，表单定义和提交值的 JSON 各限 64 KiB。沿用插件存储的 128 项、单项 64 KiB、总计 256 KiB 限制。

Linux 按 QuickJS 所在线程的 CPU 时间限制 500 毫秒，并在实际经过 2 秒后中断。其他平台保持原 500 毫秒计时。父进程仍有 3 秒强制超时，JavaScript 堆上限 64 MiB，栈上限 384 KiB。

```sh
cargo test --offline --locked --no-default-features --lib --test plugins --test plugin_data
cargo clippy --offline --locked --no-default-features --lib --test plugins --test plugin_data -- -D warnings
```

Linux 下将 `tests/plugin_data.rs` 运行日志中括号内的可执行文件路径传给 `python3 tests/plugin_budget.py`。脚本只对自行启动的临时子进程模拟调度延迟，验证限额测试、短暂停顿、无限循环与长暂停顿。桌面测试运行 `python3 tests/plugin_settings_desktop.py <带 smoke 功能的桌面程序路径>`，使用独立的临时配置和示例插件。
