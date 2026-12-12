# obobsang 开发文档

| 要做的事 | 从哪里开始 |
|---|---|
| 查看暂停点和验证结果 | [0.2.0 开发版](v0.2.0.md) |
| 会话中断后接着开发 | [交接记录](handoff.md) · [仓库约定](../AGENTS.md) |
| 选择下一个功能，查看剩余工作 | [功能清单与验收条件](roadmap.md) |
| 运行原版界面及复测 | [构建与回归](renderer.md) |
| 核对已实现的内核能力与限制 | [迁移清单](../MIGRATION.md) · [块格式](../BLOCKDOM.md) · [历史性能数据](../PERFORMANCE.md) |
| 按路由查覆盖范围 | [独立接口清单](api-coverage.csv) · [统计口径](roadmap.md#接口统计) |

当前目标是让原版思源界面由 Tauri 和 Rust 独立承载。旧版专题中的操作说明记录当时的实现，能否在新窗口使用请以功能清单和交接记录为准。

## 直接使用原版前端

[obobsang 0.2.0 开发版](v0.2.0.md) · [构建原版思源界面并回归测试](renderer.md) · [原版前端的本地配置](renderer-config.md) · [原版文件树与本地 Store](renderer-tree.md) · [原版笔记本协议](renderer-books.md) · [Protyle 文本事务](renderer-transactions.md) · [离线渲染器的样式与片段](renderer-styles.md) · [思源前端的最近文档、视图状态与文档历史](renderer-recent.md) · [原版编辑器的本地图片](renderer-media.md) · [原版文档导航与本地回收](renderer-nav.md) · [关窗保存与未确认的编辑](renderer-recovery.md) · [原版桌面前端的 AI 功能排除](renderer-no-ai.md) · [原版编辑器的数据库事务](av-renderer-transactions.md) · [原版编辑器的数据库操作](renderer-av-ops.md) · [原版桌面工作空间](renderer-workspace.md)

## 文档、工作空间与导出

[启动工作空间与阅读位置](reopen.md) · [多文档标签与导航](document-tabs.md) · [复制文档和子树](duplicate.md) · [思源 .sy.zip 交换包](sy-package.md) · [Markdown 目录交换](markdown-tree.md) · [离线网页导出](web-export.md) · [从思源找回文件历史](native-history.md)

## 编辑与阅读

[在正文中插入引用、标签和链接](inline-objects.md) · [正文中的列表、任务与引述](outline-edit.md) · [正文跨段编辑与剪贴板](clipboard.md) · [正文跨层选区](cross-range.md) · [在正文中编辑代码和公式](source-editing.md) · [正文斜线命令](slash-commands.md) · [多卡学习](card-rounds.md)

## 原版内核协议

[文档规划、标题预览和块查询](api-doc.md) · [资源与模板只读 API](api-files.md) · [文档加载与反链上下文](api-page.md) · [块查询与嵌入预览](api-sql.md) · [批量属性、标签和指定块替换](tag-api.md) · [本机写入接口](write-api.md)

## 数据库

[读取思源数据库](api-av.md) · [在笔记中创建或插入数据库](av-create.md) · [数据库视图管理](av-manage.md) · [合并选项、删除字段与转换类型](av-field-change.md) · [数据库的筛选新增与行操作](av-row-flow.md) · [数据库的多层筛选](av-nested.md) · [按关联条目或汇总结果筛选](av-related-filters.md) · [数据库公式与显示模板](av-formulas.md)

## 附件与媒体

[定位缺失附件和恢复已清理的附件](asset-cleanup.md) · [整理本地附件](resource-ops.md) · [离线音视频与时间链接](media.md) · [PDF 跨页阅读与思源批注](pdf-annotations.md)

## 备份、同步与加密

[本次会话自动备份](automatic-backup.md) · [从原目录更新文档位置和标题](local-sync-moves.md) · [离线合并三个 DejaVu 快照](merge.md) · [WebDAV 快照传输](webdav.md) · [S3 兼容存储上的 DejaVu 快照](s3.md) · [远端文档的移动和回收](sync-structure.md) · [手动检查远端更新](sync-updates.md) · [本次会话双向自动同步](paired-sync.md) · [Linux 加密笔记本临时编辑](encrypted-session.md)

## 扩展与桌面功能

[命令面板](commands.md) · [编辑器插件命令](editor-commands.md) · [选区、块菜单与插件事件](plugin-events.md) · [本地插件入口与面板](plugin-panels.md) · [本地插件设置与条件命令](plugin-settings.md) · [本地插件安装、更新与回退](plugin-store.md) · [本地主题、外观与代码配色](themes.md) · [Windows x64 试用版](windows.md)
