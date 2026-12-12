# Linux 单窗口内存对照

比较启动后打开同一篇文档时的进程树 PSS。测试样本来自原项目 c970e2c 的五套指南，434 份文档和 183 个资源。打开文档 ID 为 `20261122113000-oey5dc8`。每组启动三次，每次在启动后约 9、11、13 秒采样。下表单位为 MiB，列出每次启动的三次采样中位数，最后一列取该组全部九个样本的中位数。

| 已有索引 | 第一次 | 第二次 | 第三次 | 总中位数 |
|---|---:|---:|---:|---:|
| 思源 3.9.0-beta.11，Electron 44.11.5 和 Go 内核 | 614.63 | 620.98 | 619.78 | 619.78 |
| obobsang ef9058a，Tauri 2、WebKitGTK 和 Rust，开发构建 | 342.19 | 343.99 | 343.46 | 343.46 |

这次测试中 obobsang 的进程树 PSS 低 44.6%。进程树包含渲染、网络、GPU 或独立内核等子进程。共享内存按使用比例计入 PSS。数据不含其他系统服务或全部 GPU 显存，也不代表峰值、长时间编辑、加载插件或同步中的表现。

两组都在同一台 Linux 云端机器的隔离 X11 显示器运行。原版使用生产前端和原版 Go 内核，使用独立端口和临时用户配置。原版退出时会清理内置指南，故在临时副本里给五个笔记本目录换成普通 ID，保留文档 ID 和内容。先分别建库，再复用三个已有索引的工作空间，每次使用新的桌面配置。原版首次建库的九次采样中位数为 668.29 MiB，不计入上表。重构版使用同一预导入副本重启。窗口尺寸分别为 1091 × 819 和 1120 × 760。两版功能覆盖、索引和渲染模式不同，不能据此推断完整迁移后的节省比例。

## 复测步骤

先准备临时指南副本并建立索引。重构版在有 Rust、Tauri 开发库及图形会话的 Linux 上可运行以下命令。脚本只读本次启动进程及其子进程的 /proc 数据，退出由测试者控制。

```sh
profile="$(mktemp -d)/profile"
cargo run --locked --no-default-features --example seed_benchmark -- ../siyuanVIP/app/guide "$profile"
cargo build --locked
OBOBSANG_PROFILE="$profile" "${CARGO_TARGET_DIR:-target}/debug/obobsang" 'siyuan://blocks/20261122113000-oey5dc8' &
python3 tests/measure_pss.py "$!" --require WebKitWebProces
```

原版用独立临时配置启动 Electron 主进程，传入相同的文档链接。对其 PID 使用 `python3 tests/measure_pss.py "$pid" --require SiYuan-Kernel`。确保内核由本次启动的进程创建。核对标题和内容后再纳入样本，空库、恢复提示页和缺失子进程的样本无效。
