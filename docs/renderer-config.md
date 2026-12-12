# 原版前端的本地配置

`obobsang::renderer_config::RendererConfig::new(profile)?` 接受宿主选定的现有配置目录。仅供 Tauri 桌面窗口调用。传入完整路径和请求体到 `handle(path, &args)`，返回 `Option<crate::Result<Value>>`。命中时含原版的 code、msg、data。未匹配的请求交给宿主。宿主负责布局和窗口通知，需在 getConf 和 getSection(uiLayout) 成功后填入实际布局。

## 实现范围

- 使用思源 3.9.0-beta.11 新装 Linux 中文配置。getConf 保留启动形状，start 为 true。快捷键初值为空，允许原版 commonHotkey.ts 首次自动保存和后续单行修改。面板、编辑器、搜索、文件树、关系图等设置按字段白名单写入。每次 patch 只能传一个命名空间，对象递归合并，null 还原默认。getSection 保留 Go 零值字段与各段修订号。
- 通过专用接口读取内置表情、版本、启动进度、工作空间信息和未登录状态。系统字体、自定义表情及账户为空，工作空间路径不返回。屏蔽脚本、外部地址、自动更新、远程服务、AI、插件和新手引导。Tauri WebKit 默认关闭 Chrome 提醒。显示配置不授予宿主操作权限。
- 支持设置编辑器只读、外观模式及局部与全局关系图参数。仅接受内置代码高亮样式和已知快捷键命令。未实现的设置会返回错误或交由宿主处理。读写配置不会请求网络、访问原版工作空间、导入用户设置或遍历系统字体。
- 偏好写入配置目录中的 renderer-settings-v1.json，最多 128 KiB。写入时加独立文件锁并重新读盘，同一字段的最后一次保存生效。原子替换前检查完整配置，读取也会重新校验，损坏时保留原件并报错。不同窗口需要通过刷新或宿主通知重新读取。

## 复现

运行环境需要 Linux、libseccomp、同级目录下的 siyuanVIP/app 及 .siyuan-dev/SiYuan-Kernel。原版测试在临时目录运行，复制必要资源，禁止内核主动连接，测试进程只向本机环回地址发送请求。正常运行只对照现有资源。显式指定 --regenerate 才重新生成资源。资源来源包含原版 kernel/api/system.go、app/src/constants.ts、app/src/util/dockKeymap.ts、app/stage/protyle/js/highlight.js/styles 和 app/appearance/emojis/conf.json，沿用原版的 AGPL-3.0-or-later 授权及原资源许可。

```sh
source ../.rust-dev/env
cargo test --offline --locked --no-default-features --test renderer_config
cargo build --offline --locked --no-default-features --example renderer_probe
python3 -B tests/renderer_native.py --probe "$CARGO_TARGET_DIR/debug/examples/renderer_probe"
```

对照脚本过滤动态统计、凭据、机器路径和本地禁用功能。原版内核可能多发启动通知，按段检查修订号单调性。桌面测试程序每次请求重新打开临时 profile，验证跨启动回读。
