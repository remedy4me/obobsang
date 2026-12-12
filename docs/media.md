# 离线音视频与时间链接

在阅读区找到音视频块或指向本地媒体的链接。点击「打开音频」「打开视频」或链接文字，等待文件名和时长出现，再用播放器的播放键开始。

- 用原生进度条定位，也可以前后跳 5 秒、调整倍速或下载文件。切换文档、关闭或换一个播放器会停止播放并回收临时地址。窗口不可见时暂停。
- 普通文件在本窗口内按文档和附件记住最近 32 个未播放完的位置。带时间的链接每次从指定起点打开。退出应用后进度消失，播放本身不写文档。
- 点「记录此刻」暂停并捕获毫秒位置。可填写简短说明，点「追加到文末」保存。新段落含时间链接，使用普通编辑的修订与历史机制，保留原音视频块和导入快照。未保存的编辑请先处理，版本过期时重新打开文档。
- 播放片段到终点会自动暂停。解码器的跳转精度与播放器事件间隔会影响实际停点，不适合逐帧剪辑。

## 兼容范围

思源的 `NodeAudio` 和 `NodeVideo` 在 `Data` 中存放 HTML。播放器只提取本地地址，优先读取 `src`，空值再取 `data-src`，也可读取单个 `source`。忽略原 HTML 中的行为、封面和字幕，不把它插入页面。支持 `NodeTextMark` 的 `a` 链接及旧版 `NodeLink`。新段落写入 `TextMarkAHref`，例如 `assets/interview.wav#t=72.250`。原版内核可保留链接，原版界面点击后的处理取决于播放器。

还可读 `#t=10`、`#t=1.25,2.75`、`#t=,2` 和 `#t=npt:00:00:01.250,00:00:02.000`，时间上限 100 小时，小数最多三位。对片段做标记保留其终点。仅支持 `assets/` 下已导入或已附加的文件。无查询参数时按文档附件、文档私有、笔记本、工作空间的顺序匹配。`?box=当前笔记本ID` 限定为该本的资源，可在其后加时间片段。拒绝其他查询串、网络地址、外部路径、可疑转义、编码重名和已回收的资源。

预览单文件上限 32 MiB，按需读取整个文件，在窗口中同时仅保留一个播放器。打开和写时间链接时重新检查当前文档版本、节点路径、笔记本状态、资源和文件头。支持尝试解码 WAV、MP3、OGG/OGA、M4A、AAC、FLAC、WEBA 以及 MP4、WebM、MOV、MKV，实际可用的编码取决于系统 WebView 和解码插件。文件头检查不能保证文件完整可播。保守排除播放列表、分片 MP4、带外部引用标记的影片和无法确定时长的流。遇到错误请检查是否导入了资源、文件是否完好以及系统是否提供所需解码器。程序不会为播放下载插件或访问外站。

## 验证

以下命令在项目目录执行。原版回读脚本需要原版应用资源、内核和本地带 libvpx 的 ffmpeg。默认路径可用 `--app` 与 `--kernel` 替换。桌测另需运行中的桌面会话和可用的音频输出或隔离的虚拟音频设备。

```sh
cargo test --offline --locked --no-default-features --test media --test moves --test web_export
cargo clippy --offline --locked --no-default-features --lib --test media --example media_interop -- -D warnings
node tests/media_ui.mjs
python3 tests/media_compat.py --app ../siyuanVIP/app --kernel ../.siyuan-dev/SiYuan-Kernel
cargo build --offline --locked --features smoke --bin obobsang
python3 tests/media_desktop.py "${CARGO_TARGET_DIR:-target}/debug/obobsang"
```

脚本在临时目录合成 8 秒单声道 PCM WAV 和 6 秒 160×90 VP8 WebM，使用纯音与移动色带，无外部素材。先用 ffmpeg 全量解码。原版测试读取音视频块和新时间链接，再让内核改写文档并交给 Rust 读回。桌测检查真实播放进度、视频尺寸、定位与恢复、片段停止、损坏及缺失错误、时间链接保存、历史与原文件不变、切换文档回收 Blob 地址。
