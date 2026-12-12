# 开发交接

**2026-12-12，从 0.2.0 恢复开发。** 仓库保留原版思源前端、Rust 内核和早期回退程序。检查点范围见 [0.2.0 说明](v0.2.0.md)，开发约定见 [AGENTS.md](../AGENTS.md)。

- R05：原版编辑器从保存的滚动位置恢复首屏时，使用当前 Protyle 的独立会话绑定文档修订号。普通滚动查询不因此获得新会话。`node renderer/editor-session.test.cjs` 和 `cargo test --locked --no-default-features --features server --test renderer_split` 已通过；Linux 原版桌面版构建和 10 项宿主测试已通过。
- [Linux CI 48980895011](https://github.com/remedy4me/obobsang/actions/runs/48980895011) 的无界面与桌面作业均通过。同窗双 Protyle 验证了已提交内容不被过时输入覆盖，切页并重启后可从恢复界面复制未保存的输入。未覆盖两个操作系统窗口、输入法、磁盘满及 Windows/macOS。
- [Linux CI 48984051148](https://github.com/remedy4me/obobsang/actions/runs/48984051148) 实测取消、导入合成副本、两次切换重启和隔离写入。列表并发变更会阻止切换；已选数据库缺失时回退且不重建缺失文件。原导入文件未改动。
- [Linux CI 48985488301](https://github.com/remedy4me/obobsang/actions/runs/48985488301) 实测菜单发起 SQLite 备份：取消无输出、备份保留最新编辑和完整数据库，之后的编辑不改变备份文件。
- [Linux CI 48986334940](https://github.com/remedy4me/obobsang/actions/runs/48986334940) 通过原版菜单导出合成资料，使用从固定源码编译的思源内核离线读取，核对了笔记本、文档和最后一次编辑。未覆盖多导入组、压缩包导入和 Windows/macOS。

## 先做什么

1. 在 obobsang 根目录检查分支、版本和未提交改动。原思源仓库只用于读取上游资料和运行对照测试。不要把原仓的私有修改、依赖缓存或个人工作空间带入公开提交。

```sh
git status --short --branch
git log -5 --oneline --decorate
git diff --stat
git diff --cached --stat
git branch --list main 'native-*'
```

2. 依照[构建与回归](renderer.md)准备上游源码，在隔离显示器运行 `obobsang-siyuan`。保留[恢复脚本](renderer-recovery.md)四组 Linux 真窗基线。版本号取自 Cargo.toml 和两份 Tauri 配置；思源前端基准为 3.9.0-beta.11。
3. 继续核对 R06 的 SQLite 备份、思源 `data` 导出及原版内核回读。已通过的图形导入、切换与回滚仍应保留在重跑范围内。
4. 之后核对 R12 的筛选后追加行、撤销和重做。先检查下文独立副本是否存在，避免重复开发。每一步完成后把结论写回[功能清单](roadmap.md)和本页。

## 目前能复现的结果

- Linux、Tauri 2、原版 TypeScript 和 Protyle。启动、展开、输入、标签恢复、搜索、设置、最近文档、标题栏和本地图片已分组实测。原版前端接入从 `ce8d440` 后开始。早期回退界面仍保留。
- `714bcbd` 加入代码、公式、任务与基础表格的编辑协议。与原版内核比较 65 个操作的响应、块及整篇 DOM。普通编辑另有 33 个响应与 32 份 DOM 回读。真实窗口的加粗、斜体、列表缩进记录另回放了 14 个操作。
- `0c38976` 接入[关窗和恢复](renderer-recovery.md)、[工作空间](renderer-workspace.md)。`38acb55` 修复首段为空时第一笔输入失败。实测空白首篇、紧接最后一键关窗、拒绝过期写入并中断后重启。另在菜单创建独立工作空间，重启后新建笔记本和文档，输入标题及正文，再开可读。
- `7738882` 构建时排除 AI 专用命令、菜单、快捷键、设置和资源。检查范围见[排除说明](renderer-no-ai.md)。普通全文检索保留。
- `4fa5c00` 接入[数据库操作](renderer-av-ops.md)。Linux 原版表格修改普通字段和独立行标题，重启后读到新值。点击“添加条目”时默认值和插入事务均成功。两组专项合计 100 次事务，表格、画廊、看板都有原版回读。完整数据兼容性尚待验证。

## 当前缺口

- 恢复记录只覆盖到达宿主且可登记的事务。磁盘不足、输入法、真实并行窗口和连续切页仍需验证。普通工作空间和恢复表含明文，请只用授权副本测试。
- 旧版思维导图只能检测。复杂富文本、结构性数据库撤销、附件全流程、完整历史、跨窗口通知和逐屏交互仍未完成。
- R13 的桌面收集箱依赖上游云服务，本地闪念速记路径属于移动端。不能用本地空数据冒充成功。没有已集成的日历或新增收集箱补丁。
- Windows 和 macOS 尚未在实机完成本版验收。以往[性能数据](../PERFORMANCE.md)使用前期界面，本版不能据此宣称节省内存。

## 保留的独立副本

下表都是未并入 0.2.0 的研究或补丁。原开发环境中目录名为同级的 `obobsang-<名称>`。公开主线不含这些副本。另有本地交接包 `obobsang-pending-020.zip`，含各补丁、原有文件基线、校验值和恢复说明。若换机器且没有交接包，按本表和功能清单对照官方源码，先确认分派器中是否已存在相应实现。

| 任务 | 名称 | 继续前先核对 |
|---|---|---|
| R12 | `rendereravhistory` | 单元格和正文的撤销顺序、版本冲突。检查发起窗口的事务通知，Ctrl+Z 和重做后必须实际刷新表格。 |
| R10 | `renderersearch`、`renderergraph` | 搜索、书签、标签、大纲、反链与关系图。保留文档打开时的会话绑定，图形查询不能取得编辑权。 |
| R13、R08 | `renderercards`、`renderertemplates` | 闪卡和模板的宿主分派、写入版本、菜单与复习进度重开。 |
| R11、R14 | `rendererassets`、`rendererimport`、`rendererexport` | PDF 批注、附件、Markdown 和交换包。文件选择与保存位置由宿主控制，重新验证导出后原版回读。 |
| R15 | `rendererextensions` | 扩展菜单、隔离进程、权限和主题。禁止把第三方代码直接送进主窗口。 |
| R16 | `syncnative`、`syncmarkdown`、`renderersync`、`renderersyncui` | 按左列顺序核对依赖，避免重复应用已有基线。最后一个界面补丁未完成，使用离线测试服务。 |
| R17 | `renderervault` | 独立加密预览、失焦上锁，确认不会写入普通恢复日志或搜索索引。 |
| R19 | `rendererwin` | Windows 选择器与打包。副本曾经交叉构建并在 Wine 下运行无界面测试，仍需 WebView2 和实机测试。 |

这些补丁的基线不同。每项单独检查差异、代码来源、权限、兼容性、界面和回归。不要直接覆盖主分支，也不要把单独副本的测试结果计入已发布版本。
