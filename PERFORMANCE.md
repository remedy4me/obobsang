# Linux 单窗口内存对照

## 一万篇合成笔记

2026-12-12，在同一台 Linux 云端机器上，原版 3.9.0-beta.11 和 obobsang `6b1e992` 优化构建分别完成建库，再用各自的已有索引启动三次。两版都打开「项目笔记 005000」。每轮核对窗口标题，第一轮同时核对正文截图。按启动后约 9、11、13 秒的顺序列出进程树 PSS，单位为 MiB。

| 启动轮次 | 思源 Electron 与 Go | obobsang Tauri 与 Rust |
|---|---|---|
| 1 | 633.90、627.72、627.72 | 343.06、343.05、340.42 |
| 2 | 604.08、593.34、593.36 | 343.29、341.63、341.13 |
| 3 | 604.53、597.34、596.67 | 344.91、344.91、342.40 |
| 九次采样中位数 | **604.08** | **343.05** |

这组测量少用 261.03 MiB，降低约 43.2%。原版窗口为 1091 × 819，每次使用独立端口和新的桌面配置。重构版为 1120 × 760，三轮复用隔离配置。两版功能和索引内容有差异。此样本只有短文本和块引用，无法估算真实附件库、冷启动建库、持续编辑、插件运行、同步峰值和其他系统的开销。

样本含 10,000 篇文档、60,000 个块（含文档块）、10,000 条引用和一个笔记本配置文件，合计 15,007,827 字节。生成器依序对相对文件名、零字节、文件内容、零字节计算 SHA-256，结果为 `1801c0d93276a83e58438f1f67a9ab0d4aafba8112c678f4b59b25be942cf83a`。

```sh
sample="$(mktemp -d)"
python3 -B tests/large_library.py "$sample/data"
mkdir "$sample/profile"
cargo run --locked --no-default-features --example api_fixture -- "$sample/data" "$sample/profile/notes.sqlite"
cargo build --locked --release --features server
OBOBSANG_PROFILE="$sample/profile" "${CARGO_TARGET_DIR:-target}/release/obobsang" 'siyuan://blocks/20261020123000-d005000' &
python3 tests/measure_pss.py "$!" --require WebKitWebProces --require WebKitNetworkPr
```

原版在新的测试工作空间复制同一份 `data` 目录。等待建库完成并关闭后，使用同一链接启动，再按文末方法采样。原版逐轮确认笔记本 `20261020120000-bench01` 的 `blocks` 表中文档数为 10,000，重构版核对导入后 `notes` 中带源 ID 的文档数。启动或采样时避免打开其它使用相同配置的实例。

## 内置指南样本的早期基准

比较启动后打开同一篇文档时的进程树 PSS。此轮采样在修正链接滚动位置后、追加换行符保护和重复 ID 校验前完成。测试样本来自原项目 c970e2c 的五套指南，434 份文档和 183 个资源。打开文档 ID 为 `20261122113000-oey5dc8`。每组启动三次，每次在启动后约 9、11、13 秒采样。下表单位为 MiB，列出每次启动的三次采样中位数，最后一列取该组全部九个样本的中位数。

| 已有索引 | 第一次 | 第二次 | 第三次 | 总中位数 |
|---|---:|---:|---:|---:|
| 思源 3.9.0-beta.11，Electron 44.11.5 和 Go 内核 | 614.63 | 620.98 | 619.78 | 619.78 |
| obobsang 0.1.0，Tauri 2、WebKitGTK 和 Rust，优化构建 | 338.05 | 336.97 | 337.37 | 337.37 |

这次测试中 obobsang 的进程树 PSS 低 282.41 MiB，降幅约 45.6%。进程树包含渲染、网络、GPU 或独立内核等子进程。共享内存按使用比例计入 PSS。数据不含其他系统服务或全部 GPU 显存，也不代表峰值、长时间编辑、加载插件或同步中的表现。

两组都在同一台 Linux 云端机器的隔离 X11 显示器运行。原版使用生产前端和原版 Go 内核，使用独立端口和临时用户配置。原版退出时会清理内置指南，故在临时副本里给五个笔记本目录换成普通 ID，保留文档 ID 和内容。先分别建库，再复用三个已有索引的工作空间，每次使用新的桌面配置。原版首次建库的九次采样中位数为 668.29 MiB，不计入上表。重构版使用同一预导入副本重启。窗口尺寸分别为 1091 × 819 和 1120 × 760。两版功能覆盖、索引和渲染模式不同，不能据此推断完整迁移后的节省比例。

## 逐次采样

| 启动轮次 | 原版 PSS（MiB） | 重构版 PSS（MiB） |
|---|---|---|
| 1 | 615.71、614.61、614.63 | 338.20、338.05、337.07 |
| 2 | 622.06、620.95、620.98 | 337.67、336.97、336.49 |
| 3 | 620.64、619.78、619.74 | 337.54、337.37、336.29 |

此前版本 ef9058a 的开发构建在相同文档中为 343.46 MiB。另一次优化构建从文档中间打开，观测到 346.62 MiB。修正链接滚动定位后，上表重测时两版均从顶部打开。数 MiB 的变化可能来自页面渲染、缓存和系统负载，不能单独归因于编译选项。

## 复测步骤

先准备临时指南副本并建立索引。重构版在有 Rust、Tauri 开发库及图形会话的 Linux 上可运行以下命令。脚本只读本次启动进程及其子进程的 /proc 数据，退出由测试者控制。

```sh
profile="$(mktemp -d)/profile"
cargo run --locked --no-default-features --example seed_benchmark -- ../siyuanVIP/app/guide "$profile"
cargo build --locked --release --features server
OBOBSANG_PROFILE="$profile" "${CARGO_TARGET_DIR:-target}/release/obobsang" 'siyuan://blocks/20261122113000-oey5dc8' &
python3 tests/measure_pss.py "$!" --require WebKitWebProces
```

原版用独立临时配置启动 Electron 主进程，传入相同的文档链接。对其 PID 使用 `python3 tests/measure_pss.py "$pid" --require SiYuan-Kernel`。确保内核由本次启动的进程创建。核对标题和内容后再纳入样本，空库、恢复提示页和缺失子进程的样本无效。
