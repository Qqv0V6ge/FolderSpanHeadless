# 快速验收 · SMB → S3 受保护复制试点

本指南用于复现试点验收。命令接口见 [本机复制命令契约](contracts/protected-copy-cli.md)，判据见 [规格](spec.md)，本机结果见 [验收记录](#本机验收记录)。

## 隔离环境与普通复制

在 `FolderSpanHeadless` 仓库根目录构建本次宿主。为试点准备一个获准的 Samba 只读共享和一个授权的实际 S3 通用测试桶及隔离前缀。源共享根对应该获准目录，服务器应禁止越界链接。S3 权限限于试点目标的读取核验与写入、已知自有分片的中止，以及隔离验证对象的必要操作。若服务区分缺失和禁止读取需要列桶授权，只在专用的隔离测试桶内授予必要范围。

```bash
cargo build --locked --bin folderspan-headless

A0_HOST="$PWD/target/debug/folderspan-headless"
A0_LAB="$(mktemp -d)"
A0_DATA="$A0_LAB/headless"
A0_PROFILE="$A0_LAB/profile.json"
install -d -m 700 "$A0_DATA" "$A0_LAB/source"
install -m 600 /dev/null "$A0_PROFILE"

dd if=/dev/zero of="$A0_LAB/source/direct.bin" bs=4096 count=1 status=none
dd if=/dev/zero of="$A0_LAB/source/multipart.bin" bs=1M count=16 status=none
sha256sum "$A0_LAB/source/"*.bin
```

将样本目录作为服务器授权的只读共享使用。用编辑器在 0600 私有配置文件内填入测试环境的值。示例字段如下，会话令牌仅在临时凭据需要时填写。 `endpoint` 填写实际区域的 HTTPS 端点。

```json
{
  "smb": {
    "host": "<authorized-smb-host-and-port>",
    "share": "<read-only-test-share>",
    "username": "<test-user>",
    "password": "<test-password>"
  },
  "s3": {
    "endpoint": "https://s3.<region>.amazonaws.com",
    "region": "<region>",
    "bucket": "<isolated-test-bucket>",
    "prefix": "<authorized-test-prefix>",
    "accessKeyId": "<test-access-key-id>",
    "secretAccessKey": "<test-secret-access-key>"
  }
}
```

```bash
"$A0_HOST" protected-copy qualify --data-dir "$A0_DATA" --profile "$A0_PROFILE"
time -p "$A0_HOST" protected-copy start --data-dir "$A0_DATA" --profile "$A0_PROFILE" --batch nominal
"$A0_HOST" protected-copy status --data-dir "$A0_DATA" --batch nominal
time -p "$A0_HOST" protected-copy resume --data-dir "$A0_DATA" --profile "$A0_PROFILE" --batch nominal
```

资格命令在试点子前缀生成自己的验证对象。资格失败预期阻止批次对象写入。成功后核对两个目标对象的完整内容、源文件摘要和相对路径。用测试端记录每次对象提交，重复恢复已确认完成的批次时提交次数为零。必要的清理由管理员根据试点对象清单进行。

## 故障用例

使用独立隔离前缀或恢复到相同的初始样本。试点实现应提供可控的 Samba/S3 测试端，故障注入留在测试端。普通上传用 4 KiB 样本，分片用 16 MiB 样本。每次记录退出状态、文件结果、目标对象摘要和提交次数。

| 场景 | 操作与预期 |
| --- | --- |
| 目标不满足资格 | 使用缺少匹配资格或回读权限的配置。启动返回 2，批次对象写入为零。 |
| 目录或文件名越界 | 使用越出共享根的路径、重解析点或不能无损映射的名称。报告原因，范围外读取和写入为零。验证共享根 ACL。 |
| 同名对象预先存在或并发创建 | 在普通写入和分片最终提交的两条路径分别安排相同及不同内容。相同内容可核对为已匹配。异内容显示冲突，既有目标摘要保持一致。 |
| 提交前中断 | 在可提交目标的请求发出前终止。用原批次标识恢复，源版本相同且目标确认未提交的文件可整文件重传。 |
| 提交后丢失响应 | 测试端完成对象写入后丢弃响应，重启宿主进程后手动恢复。回读确认匹配后报告已匹配，新增提交为零。普通写入及分片完成各执行一次。 |
| 响应丢失后暂时查无目标 | 让测试端暂时返回缺失，或让读取被拒绝或截断。恢复时保留待核对，新增提交和误报完成为零。 |
| 重启前后改变源版本 | 变更已固定版本的源文件后恢复，报告版本变化。验证不会提交变化后的内容，也不会把旧版本确认应用到新版本。 |
| 重复触发、进程异常或状态保存失败 | 并行触发同批次，或在写入前后模拟进程退出和本地持久化失败。同文件只有一个有效尝试。可能已提交的旧记录可供重启核对，无法确认的状态继续待核对。 |

实现后使用新增验收用例和既有回归。

```bash
cargo test --locked --test protected_copy
FOLDERSPAN_TEST_SAMBA_IMAGE=localhost/folderspan-review-smb-preflight:debian13 \
  cargo test --locked --test protected_copy -- --include-ignored
cargo test --locked --test managed_access
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
```

完整故障矩阵需要本机 Podman、带 `smbd` 和 `smbpasswd` 的 Samba 镜像、C 编译器和 Linux 支持的共享库加载。测试使用临时共享、S3 模拟端点和临时状态目录。C 编译器用于在测试进程的指定目录注入一次同步失败。

## 现有 Web 配对

本机现有两份候选包与 `70a4179:upstream.lock.json` 的普通版 Web 记录匹配。只读检查对照了包内清单、入口及实际树摘要。上游提交为 `4a65f1e7db7d5679ae86ec01ed91230117e65790`，管理协议为 v1。

| 归档 | 文件数 | 树 SHA-256 |
| --- | --- | --- |
| `dist/web-4a65f1e7/FolderSpanHeadless-0.1.0-linux-x64-preview.tar.gz` | 73 | `17d73a393aa51242973d80051e16312e5e1e899d01a0a7a58be47486deacd697` |
| `dist/web-4a65f1e7/FolderSpanHeadless-0.1.0-linux-x64-wasm-preview.tar.gz` | 69 | `6d966ee452a9ccc46860df261fce95b50c16ad1b740c6ff75fdb047665c0e76a` |

现有工作区的锁文件路径已暂存删除，配对出处可用 `git show 70a4179:upstream.lock.json` 只读查看。每次更换归档时复核文件清单和树摘要。提取配套 Web 目录，在隔离数据根为管理员创建测试 Web 密钥，再用新构建的宿主逐一启动两个制品。

```bash
install -d "$A0_LAB/js" "$A0_LAB/wasm"
tar -xzf dist/web-4a65f1e7/FolderSpanHeadless-0.1.0-linux-x64-preview.tar.gz \
  -C "$A0_LAB/js" --wildcards '*/web-ui/*'
tar -xzf dist/web-4a65f1e7/FolderSpanHeadless-0.1.0-linux-x64-wasm-preview.tar.gz \
  -C "$A0_LAB/wasm" --wildcards '*/web-ui/*'
A0_JS_ROOT="$(dirname "$(find "$A0_LAB/js" -path '*/web-ui/index.html' -print -quit)")"
A0_WASM_ROOT="$(dirname "$(find "$A0_LAB/wasm" -path '*/web-ui/index.html' -print -quit)")"
"$A0_HOST" --data-dir "$A0_DATA" --web-root "$A0_JS_ROOT" --bind-address 127.0.0.1 --port 0
```

上面的交互入口用于创建隔离管理员密钥。退出管理台后，以非交互方式分别使用两个 Web 根启动进程。每次只启动一个宿主，浏览器访问宿主打印的地址。在启动期间从另一个本机终端运行复制命令并复验现有流程。

```bash
"$A0_HOST" --data-dir "$A0_DATA" --web-root "$A0_JS_ROOT" --bind-address 127.0.0.1 --port 0 </dev/null
# 完成 JS 验证并停止该进程后运行 Wasm
"$A0_HOST" --data-dir "$A0_DATA" --web-root "$A0_WASM_ROOT" --bind-address 127.0.0.1 --port 0 </dev/null
```

浏览器分别验证登录、目录浏览、常规文件读取与写入。运行中的复制命令和宿主管理使用同一隔离状态根，二者各自完成操作。记录实际使用的二进制、Web 制品摘要及命令结果。 [现有宿主契约](../001-headless-baseline/contracts/host-operations.md)

## 人工对照

使用同一批源内容和同一目标服务下另一获准隔离前缀。将 `A0_RCLONE_SOURCE` 和 `A0_RCLONE_ISOLATED_TARGET` 分别设为已配置的 rclone 源目录和对照前缀。采用使用者当前的 cron 与 rclone 配置，对照触发、定位失败、恢复的操作步骤和时间。按实际规模记录整文件重试耗时。

```bash
: "${A0_RCLONE_SOURCE:?请指定授权的 rclone 源目录}"
: "${A0_RCLONE_ISOLATED_TARGET:?请指定授权的对照目标前缀}"
time -p rclone copy --immutable "$A0_RCLONE_SOURCE" "$A0_RCLONE_ISOLATED_TARGET"
time -p rclone check --one-way --download "$A0_RCLONE_SOURCE" "$A0_RCLONE_ISOLATED_TARGET"
```

记录设备、目录、提交、真实服务、普通及分片样本、各故障下的提交次数、人工介入、恢复耗时及未覆盖项。以 [成功标准](spec.md#measurable-outcomes) 核对结果。

## 本机验收记录

2026-11-24 在 `fedora`（Linux x86_64）的 `/home/webb/FolderSpanProjects/FolderSpanHeadless` 验证，基线提交为 `a07aafc`，包含本功能的工作区修改。最后一轮真实服务复验所用宿主的 SHA-256 为 `11872bc92740e167a38cb6524cdb0466fa385358928e3a863654c6246c19bd28`。

| 验证 | 结果 |
| --- | --- |
| 真实源和目标 | 本机签名必需的 Samba 只读共享与 SeaweedFS 4.55（`a98c9e271`）HTTPS S3 端点。使用隔离的 `test-bucket` 和专用前缀。用同一 SMB 身份读取共享根外样本及向只读共享写入均失败。 |
| 资格与复制 | 认证的普通和分片创建、同名条件拒绝后回读、缺失判定均通过。`qualify`、`start`、`resume`、`status` 全部返回 0，4 KiB 和 16 MiB 两个文件逐字节匹配。最后一轮资格、复制和已完成批次的再核对分别耗时 7.73、5.20 和 0.61 秒。 |
| 同名和故障 | 用真实 Samba 和可控 HTTPS S3 测试端验证预置及并发同名、回读拒绝或截断、分片 HTTP 200 内嵌错误、普通及分片响应丢失、进程重启、源版本变化、重复触发、目录同步失败和损坏记录。零覆盖、已确认文件零重复提交和未核实文件零误报完成。 |
| JS 和 Wasm 配对 | 使用上表所列的两份制品和本次工作区的新宿主。Chromium 分别完成协议 v1 登录、列出授权目录、打开文本文件、修改并确认保存。宿主侧原文件包含两次保存的文本。两个 Web 进程运行期间，`protected-copy` 使用各自宿主的数据根和独立前缀，分别复制 2 个样本。 |
| Rust 回归 | 按 CI 的 Rust 1.88.0 执行 `cargo +1.88.0 fmt --all -- --check`、`cargo +1.88.0 clippy --locked --all-targets -- -D warnings` 和 `FOLDERSPAN_TEST_SAMBA_IMAGE=localhost/folderspan-review-smb-preflight:debian13 cargo +1.88.0 test --locked --all-targets -- --include-ignored`。101 项测试通过，包含既有管理协议的授权、列表和读写。 |
| Python 检查 | 执行 `python3 -m unittest discover -s tests`。当前树没有 Python 测试，发现 0 项并以状态 5 退出。 |

正常样本的 SHA-256 分别为 `725bcd6c66d02acf6ebeab9c92410e010ea22e336876256aaf05a211f4ce1902` 和 `6cc99b7d1016b8d5a6ad53df4aa8c26fe900ea7abba62d396607267ea62c9366`。目标回读用 `cmp` 和 `rclone check --download --one-way` 核对。

### 隔离工具对照

用 Cronie 1.7.2 在隔离环境实际触发 rclone 1.75.2 的 `copy --immutable`。同一 SMB 共享、同一 S3 服务和另一隔离前缀中的两文件基线耗时 1.10 秒。第二轮加 `--max-transfer 8K --cutoff-mode hard --transfers 1` 中断，耗时 1.96 秒并返回 8。日志列出失败的 16 MiB 文件，4 KiB 文件已在目标。人工做了三次操作：列目标、移除额度限制后重跑同一复制命令、下载核对两文件。重跑只传输了 16 MiB 文件，耗时 1.23 秒，最后 0 个差异。

Headless 故障矩阵用逐文件原因区分可重试、冲突和待核对。已确认未提交的 16 MiB 样本由管理员执行一次 `resume` 从头重传，提交结果未知的样本由同一入口回读核对。上述耗时来自不同故障注入和各自默认上传行为，用于复现实验步骤。实际使用者的 cron 配置、文件规模与人工耗时尚未采样。

### Podman 混合负载复验

2026-11-24 在同一台 Fedora 主机以提交 `f95d221` 和本功能的工作区版本构建宿主。Podman 运行签名必需的 Samba 只读共享和 SeaweedFS 4.55 的 HTTPS S3 端点。两个工具共用源共享和专用测试桶，各自使用隔离前缀。用固定种子生成 133 个测试文件，共 142.25 MiB。其中 128 个为 4–64 KiB，4 个为 1–4 MiB，另有一个 128 MiB 的文件。

Headless 使用 `qualify` 验证目标。Cronie 1.7.2 触发 rclone 1.75.2 的 `copy --immutable`，使用 `--transfers 1 --check-first --order-by name,ascending`，分片切换阈值和分片大小分别设为 16 MiB 和 8 MiB。两个进程均在 132 个文件完成、最后一个大文件已开始分片且尚未提交时被终止。

| 工具 | 启动到中断 | 恢复命令耗时 | 失败定位与恢复 |
| --- | --- | --- | --- |
| Headless | 19.26 秒 | 18.96 秒 | 用 `status` 定位 1 个已确认未提交的文件，再用 `resume` 重传该文件。 |
| cron／rclone | 1.57 秒 | 2.33 秒 | 用 cron 日志和 S3 目录列表定位缺失的大文件，手动重跑同一条 `copy --immutable` 命令。 |

两个工具均只重传 128 MiB 文件。恢复后用 `rclone check --download --one-way` 分别核对，各有 133 个文件匹配、0 个差异。表中耗时为回环环境的单次观测，下载比对耗时另计。Headless 的路径包含提交前稳定读取和完整暂存、逐文件状态同步，以及恢复时对既有结果的完整回读。实际生产数据和外部 S3 端点还需在各自环境中验证。

### 数据范围与控制

管理员在本机私有配置选择源共享、S3 服务和隔离前缀，通过命令启动和恢复。宿主只读源文件，按文件暂存到私有临时文件，再通过 HTTPS 发送文件内容和目标键给所配置的 S3 服务。完整性核验会从同一 S3 服务回读对象。私有批次记录保留相对路径、长度、摘要和结果，操作者通过系统文件权限管理这些记录。探针对象和批次对象受管理员所配置 S3 服务的权限与保留策略控制。命令结果排除访问密钥、会话令牌和上传标识。

发布记录核对覆盖 Rust Headless 开发仓库及公开发布仓库可读取的 tag。已发布的 `headless-v1.1.2` 对应客户端仓库的 JVM `app/headlessRuntime`。本次验证沿用管理协议 v1 与现有配套制品，复制目录采用独立版本 1，Rust 包保持开发版本 0.1.0。真实服务验收覆盖本机 SeaweedFS，Amazon S3 和生产环境仍需各自资格验证。
