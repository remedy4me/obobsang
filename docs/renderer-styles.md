# 离线渲染器的样式与片段

`RendererStyles::new(profile)` 打开已存在的本地资料目录，在其中建立私有的 `renderer-styles.sqlite`。多个窗口可共用克隆的句柄。向 `handle(path, &args)` 传入完整 API 路径和 JSON 对象。匹配的路由返回 `Some(Result<Value>)`，成功和参数错误都包含 `code`、`msg` 和 `data`。未识别的路由返回 `None`，存储故障返回 `Err`。仅供受信任的本地桌面渲染器调用。该模块没有发布模式或远程授权检查。

| 接口 | 本地行为 |
| --- | --- |
| `/api/storage/getInlineStyles` | 返回第 2 版内联样式、内置样式、排序和数据库调色板 |
| `/api/storage/setInlineStyles` | 第 1 版仅更新自定义内联样式，第 2 版替换完整配置 |
| `/api/storage/setWorkspaceAVPalette` | 更新自定义色、顺序及指定的内置颜色，保留其他设置 |
| `/api/snippet/getSnippet` | 支持类型、启用状态、关键词过滤，返回完整列表的原版 SHA-256 版本号 |
| `/api/snippet/setSnippet` | 全量保存禁用的 JS 和 CSS 文本，建议始终携带最近读取的 `revision` |
| `/api/snippet/removeSnippet` | 按 ID 移除片段 |
| `/api/setting/setSnippet` | 两个开关始终关闭，启用请求被拒绝 |

## 数据边界

- 通过 `import_data(data)` 显式读取指定原工作空间的 `data/storage/inline-styles.json` 和 `data/snippets/conf.json`。仅初始化尚未保存的对应分区。一次导入中任一部分出错就回滚全部写入。原目录保持原样，后续启动不跟踪原路径。
- 样式文件上限 1 MiB，内联样式最多 64 种，仅允许浅色与深色主题的六位十六进制色值。数据库自定义编号为 15 至 78。原生导入的色号可调整或隐藏，禁止移除，因为原工作空间可能仍在使用它们。移除本机新增色号时只读检查资料目录内 `notes.sqlite` 的当前数据库资源。上限 4096 个文件和 64 MiB，超限或无法解析时请改用隐藏。检查范围为当前资料目录，不能阻止其他进程随后写入新的数据库引用。
- 原生片段配置上限 4 MiB、256 项，每项正文最多 1 MiB。导入时强制关闭启用项，保存只接受禁用项。名称和正文仅供纯文本控件使用，不得插入 HTML、脚本或样式标签。模块不会执行片段、联网或改写原版配置。冲突检查和保存处于同一事务内。与原版旧调用兼容，省略 `revision` 时允许全量替换，删除接口没有版本条件。
- 链接路径、重复 JSON 键、未知结构、危险 ID、无效颜色等会被拒绝。内部存储独立于笔记导出、快照和同步。接口本身不广播跨窗口刷新消息。

## 本机验证

从仓库根目录运行下列命令。对照脚本使用临时合成数据，默认读取相邻的 `../siyuanVIP/app` 和 `../.siyuan-dev/SiYuan-Kernel`。可用 `--app`、`--kernel` 自行指定路径，`--report` 仅新建报告。

```sh
cargo test --offline --locked --no-default-features --test renderer_styles
cargo build --offline --locked --no-default-features --example renderer_styles
python3 -B tests/renderer_styles_native.py "${CARGO_TARGET_DIR:-target}/debug/examples/renderer_styles"
```

脚本对照原版内核 3.9.0-beta.11 的响应，导入原版生成的配置，再让独立内核回读由 Rust 返回值组成的原生 JSON 文件。另行验证已启用片段被禁用，以及两个独立进程同时保存时检测版本冲突。
