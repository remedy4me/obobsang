# WebDAV 快照传输

这里的远端对应思源 DejaVu 数据仓库。每次操作由调用者明确发起，拉取只生成独立的加密仓库，发布只传本地最新快照。没有后台同步、自动合并、远端清理或向当前工作空间写入明文的步骤。实际操作前请保留单独备份，并暂停其他设备对同一目录的自动同步。

## 原版桌面入口（Linux）

在左上角的工作空间菜单选择 **自托管 WebDAV…**。原生对话框仅在本次检查中使用服务地址、目录和 WebDAV 专用凭据，不写入界面设置，也不需要仓库密钥。点击 **只读检查** 才访问指定服务，只读取最新引用和索引列表；取消不发送请求。未发现快照不能证明鉴权成功，也不代表目录已初始化。此入口不会下载、发布或自动写回笔记，不使用官方账号或云同步入口。

同一菜单的 **下载 WebDAV 加密快照…** 在原生对话框中另外要求仓库密钥，再由你选择保存位置。它只下载并核验当前最新快照，在单独目录保存加密仓库，不会导入笔记、覆盖已有文件或写入远端，也不会保存凭据。索引等元数据不加密；显示的索引条目数不代表已下载的历史快照数。需要读取正文时，可用下面的 `repo-restore` 将副本恢复到另一个新目录。

选择 **离线恢复加密快照…**，分别选择本地加密仓库和保存位置，在原生确认框输入仓库密钥并确认生成**明文副本**。不连接 WebDAV、不保存密钥，不会导入当前笔记库、改动密文源或覆盖现有文件。成功后可在选择的目录中找到新建的明文文件夹。恢复时应选择你独占的目录；系统异常退出可能留下未发布的明文暂存目录。

**首次发布 WebDAV 加密快照…** 只接受你明确选择的本地加密仓库。原生窗口先执行只读预览，显示实际目标与快照；只有再次确认才写入。目标仓库已有最新引用、索引列表（包括空列表）或锁时拒绝，不能覆盖已有仓库。未发现这些资源并不代表整个 WebDAV 目录为空。发布可能创建仓库目录、探测文件和密文对象；索引及备注等元数据可能是明文。断线、部分成功或结果未确认时，先用只读检查核对，再决定如何处理，不要直接重试。此功能不写回当前笔记或启用自动同步。

## 输入

三个子命令都从标准输入管道读取一行 UTF-8 JSON，包含行尾最多 8192 字节。下面是字段示意，地址和鉴权字段均为占位符。

```json
{"endpoint":"https://dav.example.invalid/files","directory":"同步/副本","username":"<用户名>","password":"<WebDAV 专用密码>","key":"<仓库密钥或口令>"}
```

- `endpoint` 指向已存在的 WebDAV 根目录。使用 HTTPS、WebPKI 内置根证书及 HTTP Basic，不支持重定向、Digest、代理、自签证书或跳过证书验证。只有数字形式的回环 IP 允许使用 HTTP，供本机测试。
- `directory` 是相对同步目录，程序在其下追加 `siyuan/repo`。最多 12 层，总长不超过 1024 字节。地址与目录路径均填写原始文字，支持中文、段内空格，拒绝空段、点段、控制字符、反斜杠和百分号等。禁止在地址里直接填写账号、密码、查询或片段。
- `username` 和 `password` 只用于指定站点。只连接本人授权且可信的站点。凭据会随首次请求发送。不读取系统代理或已有 WebDAV 配置。
- `key` 只用于本地认证及解密，支持原版 Base64 编码的 32 字节密钥或对应口令。请与 WebDAV 专用密码分开保存。`webdav-head` 可省略此字段。CLI 拒绝从交互终端直接读取这些信息。避免把凭据写入命令行、Shell 历史、环境变量或日志。

例如，调用者可从私密输入获得凭据，用匿名管道查询版本。不要在不可信程序中输入凭据。

```python
from getpass import getpass
import json
import subprocess

cfg = {
    "endpoint": input("WebDAV 根地址 "),
    "directory": input("相对同步目录 "),
    "username": getpass("用户名 "),
    "password": getpass("WebDAV 专用密码 "),
}

def remote(*args):
    result = subprocess.run(
        ["obobsang-cli", *args],
        input=(json.dumps(cfg, ensure_ascii=False) + "\n").encode(),
        stdout=subprocess.PIPE, check=True,
    )
    return json.loads(result.stdout)

head = remote("webdav-head")
print(head)
```

## 调用顺序

| 命令 | 行为 |
| --- | --- |
| `webdav-head` | 只读主引用和历史列表，返回 `latest`、`token`、`indexes`、`catalog_current`。不验证仓库密钥、全部历史或每个对象。 |
| `webdav-pull NEW_REPO` | 读取并核验最新快照的所有必要对象，返回与查询相同的字段。保留此时的 `token`。目标必须尚不存在，父目录必须已存在。 |
| `webdav-push REPO TOKEN` | 上传 `REPO` 的当前快照。已有远端使用上次拉取返回的版本，空远端使用字面值 `empty`。版本由远端地址、引用、历史列表和强 ETag 计算，无需保密。 |

**首次发布**。先查询，确认选择的目录正确且 `latest` 为 `null`、`token` 为 `empty`。用 `repo-create DATA NEW_REPO` 创建加密仓库，再传入完整 JSON 执行 `webdav-push NEW_REPO empty`。

**已有远端**。用 `webdav-pull BASE_REPO` 创建独立副本。需要编辑时显式执行 `repo-restore BASE_REPO NEW_DATA`，此步会产生明文。编辑后执行 `repo-create NEW_DATA NEXT_REPO BASE_REPO`。用拉取时返回的版本执行 `webdav-push NEXT_REPO TOKEN`。两个本地 `repo-*` 命令的标准输入是仓库口令或密钥本身的一行文本，不接收 WebDAV 配置。

本地仓库必须包含远端当前索引且索引内容与远端一致。该检查可以拦住缺失基准的副本。DejaVu 索引没有完整的父代证明，调用者仍应保留拉取时的版本并按上述顺序创建新仓库。发生分支冲突时，先拉取新的独立副本，核对并合并内容，再生成新一代。不要将新查询到的版本直接套在旧分支上。

## 写入顺序与故障处理

原版依据为思源内核锁定的 `github.com/siyuan-note/dejavu`（`2bde6bb27611`）中的 `cloud/webdav.go`、`sync_lock.go`、`sync_manual.go` 和 `sync.go`。

1. 先验证本地快照和密钥，再读取远端基准。必要时使用 MKCOL 创建同步目录。每次发布在仓库根目录用随机的 `obobsang-check-*` 文件测试强 ETag、`If-None-Match: *`、`If-Match` 和条件 DELETE。忽略先决条件、返回弱 ETag 或不支持这些操作的服务器会被拒绝。掉线或缺少安全删除条件时可能留下测试文件和空目录。
2. 条件创建或接管过期的 `lock-sync`，沿用原版 `deviceID`、毫秒 `time` 与 `leaseID`。租约为 65 秒，在请求之间检查是否已到 20 秒并续约。客户端应保持时钟同步。失锁、时钟回退或过期时停止提交。只在租约和 ETag 都匹配时删除锁。
3. 按 `objects/<前两位>/<其余 38 位>` 验证已有对象，条件创建缺失对象，再写 `indexes/<快照 ID>`。新写入的对象会回读验证。已存在的密文允许随机数不同，解密后必须一致。增量只减少上传量，仍要下载已有对象做核对。
4. 再次检查本地与远端基准和租约，条件写入 `refs/latest` 并回读确认，最后更新 Zstandard 压缩的 `indexes-v2.json`。发布返回 `latest`、`files`、`bytes`、`uploaded`、`reused`、`catalog_current` 和 `lease_released`。上传及复用数只统计对象。

| 情况 | 处理 |
| --- | --- |
| 主引用写入前失败 | 原有引用保留，可能存在未引用对象。确认远端版本后可重试，已验证的对象可复用。 |
| 提示未能确认发布 | 主引用有可能已生效。查询远端并核对快照 ID，需要时另行拉取验证。禁止盲目重试。 |
| `catalog_current=false` | 先用当前主引用所指的同一仓库和新查询的版本再次发布，修复历史列表。没有该仓库时先拉取对应快照。修复前拒绝发布下一代。 |
| `lease_released=false` | 已提交的主引用依然有效。检查连接和时钟，等待租约到期，不手动清除其他设备的锁。 |

服务器必须提供一致的读后写语义并正确执行每个条件请求。条件写入只保证单个资源，主引用、列表和租约之间没有跨资源事务。实际服务若不一致或其他客户端忽略锁，仍有冲突风险。

## 保护范围

- 拉取检查 `aesKeyVerifyVal`、AES-256-GCM 对象认证、分片散列、文件 ID、路径冲突、文件数量及大小，并在结束时重新确认索引、主引用、列表和锁。仅处理非空且包含密钥校验值的快照。拉取不会下载全部历史、标签和其他不可达对象。
- 索引和列表只经过压缩，可能暴露设备信息、备注、对象 ID 及大小。原格式缺少整个索引的签名，无法证明服务器没有回滚、删除或重新组合已存在的有效对象。重要快照应另存可信副本。
- 拉取仅支持 Linux，使用 `openat2` 拒绝路径中的符号链接，依赖 Linux 5.6 及以上和 `/proc/self/fd`。在固定的父目录内生成权限为 0700 的临时目录，全部核验后用 `RENAME_NOREPLACE` 发布。使用本人独占的父目录和静止的本地源仓库。异常退出可能留下临时目录。
- 单次传输限制为 10 万个不同对象、100 万个分片引用、64 GiB 逻辑数据、256 MiB 累计文件元数据、50 万次请求、128 GiB 请求与响应内容总预算及 6 小时。单个索引和列表上限 64 MiB，对象 16 MiB，解压分片 8 MiB。每次请求超时 15 秒，连接超时 6 秒。当前没有断点续传。

## 离线复现

使用本仓库的 Rust 缓存、相邻的思源内核模块清单和已缓存的 Go 模块。脚本仅启动本机回环 HTTP 服务，使用临时目录、随机凭据和合成数据。测试不连接外部 WebDAV，也不覆盖已存在的报告。

```sh
cargo build --locked --offline --no-default-features --bin obobsang-cli
cargo test --locked --offline --no-default-features --test webdav --test repository --test repo_history
python3 -Bu tests/webdav_compat.py "${CARGO_TARGET_DIR:-target}/debug/obobsang-cli" \
  --renew --report "$(mktemp -d)/webdav.json"
```

`--kernel` 和 `--toolchain` 可分别指定原版内核和含 `go/`、`gopath/`、`go-cache/` 的目录。只验证 Go 环境时使用 `python3 -Bu tests/webdav_compat.py --go-only`。省略 `--renew` 会跳过约 21 秒的慢速续锁测试。

测试使用原版 DejaVu `SyncUpload`、`SyncDownload` 和 `GetIndexes`，逐字节核对文件。Go 的 `x/net/webdav` 默认处理器忽略部分 HTTP 写入先决条件，测试服务用互斥保护的中间件补全强 ETag 校验，同时保留原始处理器验证拒绝发布。测试覆盖初次发布、跨分片和去重、增量、损坏对象、错误口令、重定向、掉线、活锁和过期锁、并发冲突、锁被替换、回执丢失及历史列表修复。此测试不涉及外部 TLS 证书链或特定云服务商。
