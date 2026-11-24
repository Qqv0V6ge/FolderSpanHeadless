# 本机复制命令契约 · A0

适用于一个获准的 SMB 共享根到一个经过验证的 S3 隔离前缀。命令作为现有 Headless 二进制的本机管理员入口，操作者为 Headless 数据目录的 OS 属主。数据保全和用户目标见 [规格](../spec.md)，状态定义见 [数据模型](../data-model.md)。

## 命令

```text
folderspan-headless protected-copy qualify --data-dir PATH --profile FILE
folderspan-headless protected-copy start   --data-dir PATH --profile FILE --batch ID
folderspan-headless protected-copy status  --data-dir PATH --batch ID
folderspan-headless protected-copy resume  --data-dir PATH --profile FILE --batch ID
```

- `qualify` 在该配置的获准隔离子前缀验证普通写入、分片提交、同名拒绝及目标回读，检查该授权上下文下的缺失判定。资格成功后可用该配置运行复制。资格测试对象由本次调用创建，清理仅限管理员确认属于试点的对象。
- `start` 固定一份批次清单并手动开始单向复制。重复的批次标识返回现有处理状态或提示使用 `resume`。即使另一个进程使用不同标识，同一个数据根在同一时段也只允许一个批次写入。
- `status` 显示持久化的批次摘要和可核查的逐文件结果。可在复制进行中读取已经保存的结果。
- `resume` 以原批次标识与原范围继续处理。对已确认完成的文件保留结果并跳过写入，对已确认未提交且原源版本一致的文件可整文件重试。提交结果仍待核对的文件只能核对并报告状态。

批次标识由试点管理员提供，仅允许 ASCII 小写字母、数字和连字符，长度为 1 至 64。数据目录与配置路径使用本机路径。凭据值从私有配置文件读取，同一文件描述符校验属主、类型和权限。拒绝不合规配置、不支持的状态版本和不匹配的范围。 [范围绑定](../data-model.md#试点配置与资格)

## 私有配置字段

| 对象 | 必填字段 | 可选字段 |
| --- | --- | --- |
| `smb` | `host`、`share`、`username`、`password` | `domain` |
| `s3` | `endpoint`、`region`、`bucket`、`prefix`、`accessKeyId`、`secretAccessKey` | `forcePathStyle`（缺省为 false）、`sessionToken`、`caCertificate`（私有 S3 服务的 PEM 根证书） |

源根以共享名限定。试点的 S3 端点使用 HTTPS 和现有 TLS 验证。S3 前缀规范为非空、以路径段组成的固定前缀，在相同 S3 桶内授权。资格探针使用该前缀下的保留子前缀 `_folderspan-a0-probe/`。接受经验证权限的目标。对凭据更新或权限变化重新做资格验证。 [私有配置与资格](../research.md#目标服务资格与同名保护)

配置 `caCertificate` 时，该 S3 连接使用指定的信任根，并验证端点名称。数据目录须已存在，且仅本机属主可访问。

## 结果与退出状态

命令结果使用 UTF-8 JSON。批次结果包含 `batchId`、`counts`、`files`。每条文件结果提供源相对路径、状态以及必要的稳定原因码和可核查说明。资格验证提供目标验证结果及对应失败原因。结果报告与诊断均排除凭据、令牌、签名头和私有上传标识。诊断使用标准错误。 [文件状态](../data-model.md#文件状态与恢复)

资格失败的原因码包括 `missing_check_failed`、`direct_probe_failed`、`multipart_probe_failed`。结果中的 `probeKeys` 列出本次尝试提交的探针键，便于管理员核对和清理。

| 退出状态 | 含义 |
| --- | --- |
| 0 | 调用成功。对 `start`、`resume` 表示所有入批文件已复制或目标已匹配。对 `status` 表示成功读取记录。对 `qualify` 表示目标资格已验证并保存。 |
| 1 | 执行或本地状态失败。有效记录仍可通过 `status` 检查。 |
| 2 | 参数、配置、安全范围或目标资格不满足要求，本次批次对象写入次数为零。 |
| 3 | 同一数据根的批次写入正在进行，或本次处理完成后仍有待核对、冲突或不可处理的文件。结果说明类型及当前状态。 |

## 兼容基线

现行启动参数、TTY 管理台、HTTP/WebSocket 管理协议 v1、Web 访问密钥和会话的用法仍沿用仓库基线。宿主复制命令使用独立状态与锁，和管理端并行验证。既有 Web 写入及 SMB 下载各自保留原调用行为。试点所有写入限于专用目标前缀，配对验证使用已核对摘要的 JS/Wasm 制品。 [宿主操作契约](../../001-headless-baseline/contracts/host-operations.md) · [配对验证](../quickstart.md#现有-web-配对)
