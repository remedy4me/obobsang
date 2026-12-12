# 离线合并三个 DejaVu 快照

本功能在 Linux 上读取三个本地仓库各自的 `refs/latest`，把合并结果写入第四个全新仓库。它不打开真实 WebDAV、不向正在使用的工作空间写入明文，也不改变三个输入仓库。发布前可以单独检查结果。

## 准备仓库

- `BASE` 为上次双方确认一致时保存的独立仓库。只保存快照 ID 不能替代仓库文件。
- `LOCAL` 为此后在本机生成的快照仓库。
- `CLOUD` 为当前完整下载的远端仓库副本。若使用 [WebDAV](webdav.md)，保留本次 `webdav-pull` 返回的远端版本。
- 三个仓库使用同一份仓库密钥。输入应保持静止，放在用户独占目录。输出父目录必须已存在，位于所有输入之外，留出容纳三个快照去重后所有对象的空间。

**请选择可靠的共同基线。** 原版索引没有完整父链和签名。程序可以检查密钥、索引和可达对象，无法证明选中的基线确为两端的祖先，更无法发现伪造的旧快照回滚。选错基线会把缺失文件误判为删除。缺少共同基线时，先保留双方独立副本并核对差异。

## CLI

使用标准输入管道传递密钥，避免将密钥放在参数、环境变量或命令历史中。预览可能含有私人路径，避免记录原始输出。

1. 执行 `obobsang-cli repo-merge-preview BASE LOCAL CLOUD`。标准输入首行为原版仓库口令或 Base64 编码的 32 字节密钥。
2. 读取返回的 JSON。核对 `base`、`local`、`cloud` 三个快照 ID 以及 `changes`。检查变更后的实际路径和 `unscanned` 数量。需要查看内容时用 `repo-restore` 分别还原到新目录，此操作会生成明文。
3. 对每个 `conflict` 非空的条目明确选择保留 `local` 或 `cloud`。冲突项总数见 `conflicts`。保留一侧缺失的版本表示接受该文件删除。若某些条目列出 `related`，应一起审阅。选择互相矛盾、遗漏、重复、额外指定无冲突项或版本过期均会中止。
4. 执行 `obobsang-cli repo-merge BASE LOCAL CLOUD NEW_REPO`。通过标准输入管道提供完整 JSON，随后关闭管道。以下示意只有一个冲突，`token` 是步骤 1 的本地预览令牌，`path` 必须与条目顶层的选择键完全一致。

```json
{
  "key": "<仓库密钥或口令>",
  "token": "<本地合并预览返回的 64 位十六进制令牌>",
  "choices": [
    {"path": "/assets/示例.txt", "side": "cloud"}
  ]
}
```

没有冲突时传空数组。成功结果含 `id`、`files`、`bytes`、`path`。新仓库包含三个输入快照和合并快照，重复索引只保留一份。可以通过 `repo-list NEW_REPO` 查看，通过 `repo-restore NEW_REPO NEW_DATA [快照ID]` 检查任一方。旧仓库中的其他历史、标签、锁和同步状态仍保留在原处。

如需发布，使用 `webdav-push NEW_REPO REMOTE_TOKEN`，标准输入遵循 WebDAV 配置格式。这里的 `REMOTE_TOKEN` 来自下载 `CLOUD` 时的远端响应。远端已发生变化时重新拉取和预览，不能把新的远端版本令牌直接替换到旧结果上。发布只上传合并快照缺少的对象，其他分支的历史不会自动上传。

Rust 调用入口为 `obobsang::repository::merge::preview(base, local, cloud, secret)` 和 `apply(base, local, cloud, output, secret, token, choices)`，其中目录参数为 `&Path`，选择项为 `Choice { path: String, side: Side::Local }` 或 `Side::Cloud`。

## 如何阅读预览

每个条目的 `base`、`local`、`cloud` 为可空版本，包含 `path`、文件对象 `id`、毫秒 `updated` 和字节数 `size`。移动后版本自己的路径可能不同于顶层 `path`。`local_delta` 和 `cloud_delta` 是相对基线的变化。

| 值 | 含义 |
| --- | --- |
| `unchanged` | 内容、路径和秒级时间相同，或两者均缺失 |
| `metadata` | 路径与内容相同，秒级时间不同 |
| `add`、`modify`、`remove` | 新增、内容变化、删除 |
| `move`、`move_modify` | 移动，或同 ID 文档移动并修改 |

依据原版 DejaVu 的 `sync_merge.go`、`diff.go` 和 `sync.go`，先比较字节数和有序分片 ID，即使同秒、同长度也能识别内容变化。单侧内容变化优先于另一侧时间变化。同内容采用较新的毫秒时间，时间相同时优先较大的 ID。两端均未变化的文件保留本地版本。原版 `file_state.go` 在同一仓库增量索引时会复用仅修改时间的旧对象，因此单纯触碰文件有时不会产生新条目。

| `conflict` | 含义与建议 |
| --- | --- |
| `local-upsert-cloud-upsert` | 双方新增或修改成不同内容。原版仅当本地落后严格超过七分钟时建议远端。 |
| `local-remove-cloud-upsert` | 本地删除、远端修改，原版建议本地。 |
| `local-upsert-cloud-remove` | 本地修改、远端删除，原版建议本地。 |
| `divergent-move` | 双方对同一文件选择不同位置或一方移动、另一方编辑。 |
| `linked-path` | 分开选择可能破坏关联或使路径冲突。 |
| `syncignore-remove` | 云端忽略文件有变，需确认是否接受远端删除。 |

`suggested` 只是冲突建议。工具不会替调用者接受冲突。原版对远端 `.tmp` 写入优先保留本地，本工具沿用该规则。对本地仅调整折叠属性、远端编辑正文的情况，只有能解析出文档且去掉块的折叠和更新时间属性后整棵树仍相同时才自动采用远端。未复刻 Lute 的所有语义归一化或 Git 忽略匹配器，有疑义时可能要求额外选择。

## 移动和关联保护

- 原版按路径比较。这里额外识别有效笔记本路径下 ID 相同的活动 `.sy` 文档，回收站与历史文件独立处理。普通非空文件只在原路径消失、新路径先前不存在、双方分片内容唯一且相同时推断移动。重复内容、空文件、普通文件移动后又编辑时可能显示为删除和新增。
- 对混合结果检查文件与目录重名、大小写别名、重复活动文档 ID、文档父子关系、笔记本文档与配置、密钥备份变更和能解析的块引用、附件、数据库引用。附件按文档、笔记本、全局顺序考虑同名遮蔽。只有存在于本侧且能定位的关系参与约束。合并按整文件选取，不能把双方编辑自动拼接成同一文档。
- 依赖检查不能代替应用内完整性检查。只解析有界的文档和属性视图 JSON，包括直接路径和部分编码路径。不解析任意 Markdown、HTML、脚本、加密笔记本内容和全部插件格式，不修补已有断链或旧式路径。超出扫描限制或无法解析的文件计入 `unscanned`，按三个快照分别计数。涉及加密本换钥、跨笔记本移动或复杂引用时，发布前应先验证还原副本。
- 预览令牌绑定三端的输入顺序、真实路径、压缩索引和可达密文。执行时重新核验整个快照图，同 ID 对象使用不同随机数时会验证解密后的内容。提交前再次读取输入对象和最新引用。无法读取、同 ID 内容冲突、结果为空或发现变化时停止。合并过程只暂存加密对象和原版压缩索引，索引中设备信息、备注、大小等仍可见。
- Linux 5.6 及以上，需要 `openat2` 和 `/proc/self/fd`。源路径和目标父目录拒绝符号链接，输出经权限 0700 的临时目录和 `RENAME_NOREPLACE` 原子发布。崩溃时可能遗留临时目录。应避免任何程序同时改写输入，验收检查无法为多个本地仓库提供跨目录事务。
- 三端合计最多 6 万个文件、15 万个不同对象、64 GiB 逻辑数据、64 GiB 输入对象读取预算、64 MiB 文件路径及分片 ID。单个快照还受 WebDAV 图校验上限约束。依赖扫描只读取单个不超过 4 MiB、累计不超过 128 MiB 的 JSON，最多解析 50 万条引用和标识，保留 10 万个不兼容组合。CLI 应用请求最多 16 MiB。

## 本地复测

```sh
cargo test --locked --offline --no-default-features --test repo_merge --test webdav --test repository --test repo_history
cargo build --locked --offline --no-default-features --bin obobsang-cli
python3 -Bu tests/merge_compat.py "${CARGO_TARGET_DIR:-target}/debug/obobsang-cli" \
  --report "$(mktemp -d)/merge.json"
```

Python 脚本复用 [WebDAV 测试环境](webdav.md) 中的离线 Go 缓存。可用 `--kernel` 和 `--toolchain` 指定本地路径。它在临时目录创建两台虚拟设备、随机测试密钥和合成文档。原版 Go DejaVu `Sync` 使用本地目录后端生成真实冲突结果，Rust 读取独立仓库并用明确选择合并。测试还通过数字回环地址上的临时 WebDAV 发布增量，由原版 Go 解密回读并逐文件核对，绝不使用现有个人工作空间。
