# 想法调研：FolderSpanHeadless 独立功能扩展

- **Slug** `ai-task-breakdown`
- **创建日期** 2026-11-24
- **总体证据置信度** `medium`。现有宿主能力和公开替代方案有可查证的依据。FolderSpan 用户需求的广度、频率和优先级仍待验证。
- **调研范围** 跨存储自动化、统一存储入口、多人文件治理。沿用原收录的 slug，范围依据用户在本对话中对三个方向的确认。交付范围限定在 `FolderSpanHeadless`，沿用现有客户端和配套 Web 制品。［cited · high］ [想法收录](intake.md)

## 用户与需求

- **FolderSpan 的直接信号。** 用户明确表示喜欢三个方向。这是一次意向反馈。实际存储组合、操作频率、团队规模和投入意愿仍待验证。本次查看的公开 Issues 页面未返回开放条目，可见范围限于默认公开列表。［cited · high，限事实］ 本次对话及 [FolderSpanHeadless 公开 Issues](https://github.com/Qqv0V6ge/FolderSpanHeadless/issues)
- **跨存储自动化。** 一名 rclone 用户询问如何在目录变化后持续同步，讨论中给出了系统计划任务和脚本等做法。另一个需求报告描述了从 SFTP 向 S3 搬运数据时自行保存上传进度的经历。这两条记录分别说明触发和中断恢复是公开出现过的实际问题。FolderSpan 用户是否遇到相同问题仍待验证。［cited · medium］ [目录变化后的同步](https://github.com/rclone/rclone/issues/5697) · [S3 续传需求](https://github.com/rclone/rclone/issues/8424)
- **统一存储入口。** 有 rclone 用户报告，为避开远程 Mac 上配置内核扩展的困难，改用 NFS 挂载访问 S3，随后遇到 Office 写入问题。这提供了第三方应用直接访问对象存储的具体案例。［cited · medium，单个公开案例］ [rclone #7973](https://github.com/rclone/rclone/issues/7973)
- **多人文件治理。** 小团队或自托管管理员可能需要按操作者、路径和结果追溯文件变更。实际问题发生频率，以及主要关注授权变更、文件修改或下载记录，仍待核实。［ASSUMPTION · low］

## 先例与现有能力

| 方向 | Headless 现状 | 公开先例 |
| --- | --- | --- |
| 跨存储自动化 | SMB 可列目录并读写文件，S3 可列举、下载、上传和复制对象。现有远程连接与传输句柄由管理会话持有，断开管理连接会释放会话。［cited · high］ [远程存储契约](../../../specs/001-headless-baseline/contracts/remote-storage.md#协议与文件操作fr-011fr-023) · [传输句柄](../../../src/storage/remote.rs#L733) · [断开连接](../../../src/management/server/websocket.rs#L29) | `rclone copy` 跳过判定为相同的文件并保留目标端的其他文件。docker-rclone 文档提供了以 cron 定时执行复制和移动的方式。［cited · high］ [rclone copy](https://github.com/rclone/rclone/blob/master/docs/content/commands/rclone_copy.md) · [docker-rclone](https://github.com/wiserain/docker-rclone) |
| 统一存储入口 | Headless 已统一适配多种上游存储。现有 Web 管理入口使用版本校验、会话和 WebSocket 命令，二进制 HTTP 路由另有约定。现有 WebDAV 契约对应连接上游 WebDAV 存储。［cited · high］ [管理 HTTP 入口](../../../src/management/server/http.rs#L143) · [远程存储契约](../../../specs/001-headless-baseline/contracts/remote-storage.md) | rclone 可将指定远程路径作为 WebDAV 提供，也有异步任务控制 API。SFTPGo 可用 SFTP、HTTP/S、FTP/S 或 WebDAV 提供本机及对象存储等后端。［cited · high］ [rclone serve webdav](https://github.com/rclone/rclone/blob/master/docs/content/commands/rclone_serve_webdav.md) · [rclone RC](https://github.com/rclone/rclone/blob/master/docs/content/rc.md) · [SFTPGo](https://github.com/drakkan/sftpgo) |
| 多人文件治理 | 已有独立 Web 访问密钥、功能权限及本机目录读写规则。密钥数据中有稳定 ID 和名称，当前授权方法返回 `Access`，会话保存该权限值。操作归因所需的主体信息仍需核对。［cited · high］ [密钥与授权](../../../src/runtime/access.rs#L124) · [会话](../../../src/management/session.rs#L73) · [本机目录检查](../../../src/storage/files.rs#L76) | Nextcloud 提供可启用的 `admin_audit` 日志。Samba 的 `vfs_full_audit` 可选择将成功和失败的 VFS 操作写入系统日志。［cited · high］ [Nextcloud 日志文档](https://github.com/nextcloud/documentation/blob/master/admin_manual/configuration_server/logging_configuration.rst) · [Samba 审计文档](https://github.com/samba-team/samba/blob/master/docs-xml/manpages/vfs_full_audit.8.xml) |

## 市场与使用环境

- **替代成本。** 已部署 cron 和 rclone 的用户可继续用现有工具做定时复制。已使用 Nextcloud 或 Samba 的团队可启用相应审计。如果新方案能减少额外服务、重复授权或跨工具排查的工作，可能有使用价值。前一句为已核实的替代方案，后一句为待验证的价值假设。［cited · high；ASSUMPTION · low］ [docker-rclone](https://github.com/wiserain/docker-rclone) · [Nextcloud 日志文档](https://github.com/nextcloud/documentation/blob/master/admin_manual/configuration_server/logging_configuration.rst) · [Samba 审计文档](https://github.com/samba-team/samba/blob/master/docs-xml/manpages/vfs_full_audit.8.xml)
- **工具集成和权限是独立诉求。** rclone RC 支持异步调用和任务查询。文档明确描述其认证采用整体访问模型，缺少按端点划分的权限范围。SFTPGo 已有面向标准客户端的多协议入口。目标应用需要怎样的接入和授权粒度，将影响如何比较这些替代方案。［cited · high，限既有能力］ [rclone RC](https://github.com/rclone/rclone/blob/master/docs/content/rc.md) · [SFTPGo](https://github.com/drakkan/sftpgo)
- **成本量级待测。** 现有证据无法估算 FolderSpan 用户做人工复制、维护脚本或核对日志所花的时间，也缺少目标用户的使用规模和迁移意愿。［NEEDS CLARIFICATION: 用户现在用什么工具完成同一工作，最近一次失败或排查花了多少时间？］

## 数据与约束

- **后台执行边界。** 现有宿主能无交互运行，管理会话的心跳租期为 60 秒，远程传输资源随会话清理。以 SMB 到 S3 为例，S3 分片上传 ID 保存在本次调用中，出错时尝试清理。现有持久化高级续传面向 Google Drive 和 Dropbox。应分别核实宿主重启后能否跳过已完成文件，以及中途断开的单个文件能否从已确认位置继续。［cited · high，限现行实现］ [宿主入口](../../../src/host.rs#L12) · [会话生命周期](../../../src/management/session.rs#L18) · [S3 上传](../../../src/storage/remote/s3.rs#L740) · [高级续传契约](../../../specs/001-headless-baseline/contracts/remote-storage.md)
- **统一入口边界。** WebDAV、SMB、S3 等适配器对读写、复制、目录操作和标识的支持各异。要评价某个对外入口，需取得目标工具实际需要的操作，并核对接入授权能否限定到指定的远程存储和路径。现有本机目录权限可作为行为基线。［cited · high，限现行约束］ [协议能力差异](../../../specs/001-headless-baseline/contracts/remote-storage.md) · [授权模型](../../../src/runtime/access.rs#L47)
- **审计可见范围。** 当前管理分派能看到经宿主提交的操作。根据这一入口推断，经原生 SMB 客户端或云服务直接发起的操作需要相应存储侧的日志来源。若多人共用一把密钥，仅凭该密钥最多归因到凭据本身。审计工作还需核实谁能查看或导出记录、保存期限及文件路径的暴露范围。［cited · high，限当前入口；ASSUMPTION · medium，限覆盖推断］ [操作分派](../../../src/management/server.rs#L120) · [密钥与授权](../../../src/runtime/access.rs#L124) · [Samba 审计文档](https://github.com/samba-team/samba/blob/master/docs-xml/manpages/vfs_full_audit.8.xml)
- **交付约束。** 用户要求变更限定在 Headless 仓库。任何涉及现有客户端或管理协议的行为，都需核对已发布契约及配套制品验证要求。工作区指南还要求对新增文件访问、网络传输或同步备份评估协议影响。具体影响取决于最终面向的用户与数据流。［cited · high］ [想法收录](intake.md) · [Headless 宪章](../../memory/constitution.md) · [工作区指南](../../../../AGENTS.md#用户协议与隐私政策)

## 反向证据

- **跨存储自动化。** 定时复制已有可部署的开源组合。看过的公开请求仍无法说明 FolderSpan 用户需要宿主内置任务。S3 示例还表明，加入恢复语义涉及重新核对完成状态以及避免重复提交，在行为设计上超过简单定时触发。［cited · high，限替代方案与现有实现；ASSUMPTION · medium，限额外成本］ [docker-rclone](https://github.com/wiserain/docker-rclone) · [S3 续传需求](https://github.com/rclone/rclone/issues/8424) · [现有 S3 完成与清理逻辑](../../../src/storage/remote/s3.rs#L788)
- **统一存储入口。** 标准协议出口已有 rclone 和 SFTPGo。应用层兼容成本可在真实报告中看到，例如通过 NFS 访问 S3 时，用户报告了 Office 写入失败。这是特定组合的公开案例，能说明应验证具体客户端和操作。［cited · medium］ [rclone #7973](https://github.com/rclone/rclone/issues/7973) · [SFTPGo](https://github.com/drakkan/sftpgo)
- **多人文件治理。** 团队已有存储侧日志时，新的记录可能造成重复排查。如果用户主要绕过 Headless 直接访问存储，宿主端审计的覆盖价值可能有限。现有密钥可区分授权，但共享凭据条件下的个人归因仍待验证。［cited · high，限可用替代方案；ASSUMPTION · medium，限实际覆盖和价值］ [Nextcloud 日志文档](https://github.com/nextcloud/documentation/blob/master/admin_manual/configuration_server/logging_configuration.rst) · [Samba 审计文档](https://github.com/samba-team/samba/blob/master/docs-xml/manpages/vfs_full_audit.8.xml) · [现有授权方法](../../../src/runtime/access.rs#L169)

## 缺口与待确认问题

- [NEEDS CLARIFICATION: 优先面向已经在运行 Headless 的个人、维护多台 NAS 的管理员，还是共用存储的小团队？他们最近一次真实操作是什么？]
- [NEEDS CLARIFICATION: 最常见的源和目的存储组合、单次文件数量、单文件大小、总数据量和可接受完成时间是多少？]
- [NEEDS CLARIFICATION: 自动化最常见的是定时、手动提交还是随变化触发？断开后重新传当前文件的成本能否接受？]
- [NEEDS CLARIFICATION: 想接入哪些具体脚本、应用或平台？它们需要列目录、读取、写入、重命名或文件锁中的哪些能力？]
- [NEEDS CLARIFICATION: 团队使用独立密钥的比例、直连存储的比例、必需的审计事件、访问人员和保留周期是什么？]
- [NEEDS CLARIFICATION: 在仅改 Headless 的范围内，目标用户能否接受通过宿主终端或独立入口配置和使用？]

## 来源

本地依据为 `FolderSpanHeadless/main` 的 `70a4179`、仓库规格和本次对话。核对范围为源码、规格和公开资料。实际 NAS、S3 和第三方客户端工作负载待验证。

- [FolderSpanHeadless 公开 Issues](https://github.com/Qqv0V6ge/FolderSpanHeadless/issues)（host `github.com`，policy `allowlisted`）
- [rclone 目录变化后的同步](https://github.com/rclone/rclone/issues/5697)（host `github.com`，policy `allowlisted`）
- [rclone S3 续传需求](https://github.com/rclone/rclone/issues/8424)（host `github.com`，policy `allowlisted`）
- [rclone 挂载兼容性报告](https://github.com/rclone/rclone/issues/7973)（host `github.com`，policy `allowlisted`）
- [rclone copy](https://github.com/rclone/rclone/blob/master/docs/content/commands/rclone_copy.md)（host `github.com`，policy `allowlisted`）
- [rclone serve webdav](https://github.com/rclone/rclone/blob/master/docs/content/commands/rclone_serve_webdav.md)（host `github.com`，policy `allowlisted`）
- [rclone RC](https://github.com/rclone/rclone/blob/master/docs/content/rc.md)（host `github.com`，policy `allowlisted`）
- [docker-rclone](https://github.com/wiserain/docker-rclone)（host `github.com`，policy `allowlisted`）
- [SFTPGo](https://github.com/drakkan/sftpgo)（host `github.com`，policy `allowlisted`）
- [Nextcloud 日志文档](https://github.com/nextcloud/documentation/blob/master/admin_manual/configuration_server/logging_configuration.rst)（host `github.com`，policy `allowlisted`）
- [Samba 审计文档](https://github.com/samba-team/samba/blob/master/docs-xml/manpages/vfs_full_audit.8.xml)（host `github.com`，policy `allowlisted`）

## SMB → S3 候选场景的补充调研

**日期** 2026-11-24。用户确认以 NAS 上的 SMB 目录到 S3 前缀作为评估样本；复制频率、数据量、现行工具和可接受恢复时间仍待确认。证据来自项目源码和公开文档。［cited · high，限候选范围及下列已核对行为］ [早期决策与证据缺口](decision.md#推进前需补充的证据)

### 现有工具能覆盖的工作

- rclone 支持 SMB 共享及子目录。结合已调研的定时方式，`rclone copy --immutable` 可以复制新增文件并保护已有目标。检测到同名目标与源文件不一致时，操作会报错。相比之下，`--ignore-existing` 会无条件跳过已有名称，需要额外检查才能发现同名异内容。［cited · high，限文档行为］ [SMB 后端](https://github.com/rclone/rclone/blob/master/docs/content/smb.md) · [复制命令](https://github.com/rclone/rclone/blob/master/docs/content/commands/rclone_copy.md) · [全局选项](https://github.com/rclone/rclone/blob/master/docs/content/docs.md) · [定时复制配置](https://github.com/wiserain/docker-rclone)
- rclone 文档区分整体重试和低层重试。后续重新复制时，可依照文件比较规则跳过已确认相同的文件。使用 `rclone check --one-way --download` 可以对照源端数据核验目标内容，适用于双方缺少可比较哈希的场景，代价是读取两端数据。进程重启后继续单个未完成文件的能力仍待实测。［cited · high，限文档行为］ [重试选项](https://github.com/rclone/rclone/blob/master/docs/content/docs.md) · [复制命令](https://github.com/rclone/rclone/blob/master/docs/content/commands/rclone_copy.md) · [文件核验](https://github.com/rclone/rclone/blob/master/docs/content/commands/rclone_check.md)

### Headless 现行写入与冲突边界

- 当前 Headless 的 S3 上传将分片上传 ID 保存在执行过程中，出错时尝试取消未提交的分片上传。普通对象写入和分片最终提交的现有路径没有设置 `If-None-Match`。因此，评估后台复制时，需覆盖另一进程并发创建同名对象和远端已提交但客户端未收到结果两种情况。［cited · high，限所查上传路径］ [现有 S3 上传](../../../src/storage/remote/s3.rs#L740)
- Amazon S3 对 `PutObject` 和 `CompleteMultipartUpload` 都公开了 `If-None-Match: *` 的语义。提交时目标键已存在会返回 412，并发冲突可能返回 409。这个证据适用于 Amazon S3 的上述操作，候选部署使用的 S3 兼容服务需单独核验。［cited · high，限 Amazon S3 文档］ [普通对象写入](https://github.com/aws/aws-sdk-go-v2/blob/main/service/s3/api_op_PutObject.go) · [完成分片上传](https://github.com/aws/aws-sdk-go-v2/blob/main/service/s3/api_op_CompleteMultipartUpload.go)

### 可比较的观察结果

| 场景 | 对照时记录 |
| --- | --- |
| 正常执行后再定时运行 | 已确认相同的文件是否被重复提交，新增文件能否完成，失败后需要几次人工介入。 |
| 同名异内容或传输中并发创建目标 | 原有对象内容是否得到保留，是否能辨认真实冲突。 |
| 写入中或提交后响应前中断 | 恢复时能否辨认已完成文件和结果不确定的文件，验证或重传各花多久。 |

这些是建议观测项，尚无实测值。用于估算整文件重传的简化关系为文件大小除以端到端有效速率。例如按假设的 25 MiB/s，重传 1 GiB 约需 41 秒，重传 10 GiB 约需 6 分 50 秒，另有存储请求、等待和核验开销。用户的实际文件大小、吞吐和恢复时间要求仍待确认。［ASSUMPTION · low，速率与规模为示例］ [原有成功指标](problem.md#成功指标)

### 反向证据与剩余缺口

- cron 与 rclone 已具备定时复制、同名保护和内容核验的工具组合。是否值得内置，取决于当前使用者为配置、失败定位和恢复实际付出的成本。［cited · high，限替代能力］ [定时复制配置](https://github.com/wiserain/docker-rclone) · [全局选项](https://github.com/rclone/rclone/blob/master/docs/content/docs.md) · [文件核验](https://github.com/rclone/rclone/blob/master/docs/content/commands/rclone_check.md)
- [NEEDS CLARIFICATION: 一次代表性复制中实际有哪些文件、最大常见文件有多大、当前如何执行，又在哪一步需要人工处理？]
- [NEEDS CLARIFICATION: 目的端是 Amazon S3 还是其他 S3 兼容服务？可接受的整文件重传耗时是多少？]

### 补充来源

- [rclone SMB 后端](https://github.com/rclone/rclone/blob/master/docs/content/smb.md)（host `github.com`，policy `allowlisted`）
- [rclone 全局选项](https://github.com/rclone/rclone/blob/master/docs/content/docs.md)（host `github.com`，policy `allowlisted`）
- [rclone 文件核验](https://github.com/rclone/rclone/blob/master/docs/content/commands/rclone_check.md)（host `github.com`，policy `allowlisted`）
- [AWS SDK 的 PutObject 文档](https://github.com/aws/aws-sdk-go-v2/blob/main/service/s3/api_op_PutObject.go)（host `github.com`，policy `allowlisted`）
- [AWS SDK 的 CompleteMultipartUpload 文档](https://github.com/aws/aws-sdk-go-v2/blob/main/service/s3/api_op_CompleteMultipartUpload.go)（host `github.com`，policy `allowlisted`）

## SMB → S3 隔离实测

**日期** 2026-11-24。用于核实普通上传和分片上传的写入结果，以及同名目标在写入时才出现的情况。［cited · high，限下列隔离实测］ [复评证据缺口](decision.md#改变决策所需的证据)

### 验证环境与方法

- 在本机 Linux x86_64 的 `FolderSpanHeadless/`（`70a4179`）运行已有的 `target/debug/folderspan-headless`。二进制 SHA-256 为 `2e29dc07ca907a4d73a2fa139429bdf70e564ce7983db40276a2075d441bb302`。启动命令为 `target/debug/folderspan-headless --data-dir <临时状态目录> --web-root <临时页面目录> --bind-address 127.0.0.1 --port 0`。重启时使用第一次分配的端口。测试使用临时状态、测试凭据和回环地址。 [进程入口](../../../src/main.rs) · [宿主入口](../../../src/host.rs#L12)
- 源端用本机已有 Samba 镜像 `localhost/folderspan-review-smb-preflight:debian13`（镜像 ID `ca5a4af520e1`）提供只读共享。Headless 通过 SMB 读取 4,096 字节的样本，逐字节与源文件一致。样本 SHA-256 为 `c8f5d0341d54d951a71b136e6e2afcb14d11ed8489a7ae126a8fee0df6ecf193`。16 MiB 上传样本由同一组字节重复生成。 [SMB 下载](../../../src/storage/remote/smb.rs#L430)
- 目的端用 Python 标准库 HTTP 服务模拟 S3 普通写入和分片提交。服务可在处理写入时先存入另一写入者的同名对象，或在保存对象后断开连接，使宿主收不到提交响应。通过现有管理协议发起传输和回读，记录响应状态、写入请求次数与对象内容。模拟范围为协议和故障行为。真实 S3 服务的签名校验、写入条件与吞吐待实测。 [管理协议](../../../src/management/wire.rs) · [传输操作](../../../src/storage/remote.rs) · [S3 上传](../../../src/storage/remote/s3.rs#L740)

### 实测结果

| 场景 | 观察结果 |
| --- | --- |
| 正常复制 4,096 字节 | 宿主返回 200，目标内容匹配 Samba 源，源文件保全。 |
| 4,096 字节写入时出现另一写入者的同名对象 | 模拟服务先保存另一写入者的内容。Headless 写入未携带 `If-None-Match`，宿主返回 200，模拟目标中的原内容被覆盖。 |
| 4,096 字节普通上传已写入，随后连接断开 | 宿主返回 500，模拟目标已保存完整对象。该对象只观察到一次写入请求。 |
| 16 MiB 分片上传已提交，随后连接断开 | 宿主返回 500，模拟目标已保存完整对象。最终提交未携带 `If-None-Match`，只观察到一次提交请求。 |
| 两次提交响应丢失后重启宿主 | 旧会话返回 401。新会话从同一模拟目标回读两个对象，内容均与各自样本一致。从重启到两次回读结束，新增写入请求为零。 |

测试结束后已清理 Samba 容器、Headless 进程和临时目录。本轮使用现有上传路径和新会话回读，候选后台任务的自动恢复行为仍待验证。

### 对评估的影响与剩余缺口

- **同名保全。** 隔离实测表明，当前普通写入路径在没有目标端写入条件时会覆盖同名对象。将零覆盖作为验收条件时，要验证实际目标服务并发写入下的行为。Amazon S3 的公开说明仍可作为对照。［cited · high，限实测路径］ [现行写入与冲突边界](research.md#headless-现行写入与冲突边界)
- **提交结果核验。** 普通与分片两个样本都复现了「宿主返回失败，目标已完整保存」。恢复验证需要覆盖错误响应后判定已提交、确未提交或结果待确认。新会话的两次回读只验证了隔离样本可以核对结果。［cited · high，限实测路径］ [成功指标](problem.md#成功指标与现状基线)
- **现有工具基线。** 本机未安装 rclone，本轮未执行它的对照，也没有测真实工作负载或耗时。现有工具的定时复制和核验行为仍以文档为依据。［cited · medium，限文档基线］ [现有工具能覆盖的工作](research.md#现有工具能覆盖的工作)
- [NEEDS CLARIFICATION: 实际目的端是哪种 S3 服务，能否在授权的隔离前缀验证普通写入与分片提交的同名保护？]
- [NEEDS CLARIFICATION: 一次真实复制的工作量、当前最费人工的一步和可接受的恢复时间是什么？用这些信息比较现有做法与宿主内置方案的收益。]
