# 原版编辑器的本地图片

## 范围

原版 Protyle 负责粘贴、定位、生成图片标记与提交事务。[平台适配](../renderer/upstream-loader.cjs) 只替换上传传输和空剪贴板的回退读取。[本地传输](../renderer/bridge.js) 把文档、会话、文件名、长度和二进制内容交给 [Tauri 命令](../src/renderer/media.rs)。[Rust 存储](../src/renderer_media.rs) 检查图片内容、文档的工作空间和资源路径。当前支持静态 PNG、JPEG、GIF、WebP，单文件至多 16 MiB，每次最多 32 个，总计至多 32 MiB。图片以本地资源形式保存。独立查询和 HTTP 服务没有新增上传授权。

- 窗口只加载打包的桌面页面。打开的文档和会话必须匹配，已过时的文档不能继续上传。
- WebKitGTK 偶尔不提供系统剪贴板里的图片。若原版收到可信的空粘贴事件，[Linux 适配](../src/renderer/clipboard.rs) 要求当前窗口在两秒内收到 Ctrl+V，只允许一次 PNG 读取。正常文本、HTML 和文件列表继续使用原版逻辑。其他平台未使用这项 GTK 适配。
- 读取图片时只对路径解码一次，拒绝多次编码、空片段和目录穿越。在启动的工作空间内检查归属和同名冲突，按已验证的图片格式返回数据，禁用嗅探和缓存。
- 上传资源与插入正文是两次操作。若第二步失败，可能留下未引用的资源，不能把上传成功视为正文已保存。任意类型附件、PDF 查看与清理见 [R11](roadmap.md)。

## 回归

```sh
cargo test --locked --no-default-features --features server --test renderer_media
cargo test --locked --features original-ui --bin obobsang-siyuan
```

另需原版程序时，按[构建与回归](renderer.md) 配置测试环境。下列命令调用原版粘贴逻辑并对照上传结果和保存后的文档。

```sh
cargo test --locked --no-default-features --features server --test renderer_media -- --ignored --nocapture
```

窗口复测使用独立的临时配置和临时剪贴板。打开有正文的文档，光标置于第一段末尾，复制一张可辨识的 PNG 并按 Ctrl+V。检查图片显示和状态栏计数，撤销、重做，退出再启动。确认图片仍在原段落，当前文档正文和原生结构都引用相同资源，导入源保持未修改。另测损坏文件、过大文件、已关文档和路径越界。
