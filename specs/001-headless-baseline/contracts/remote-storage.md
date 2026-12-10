# 远程存储契约

每行给出一个适配器的正向场景与边界。写操作须使用有权限的账号和可写位置。能力查询中的同步字段表示宿主报告的协议能力，实际同步由配套客户端完成。[主规格](../spec.md) [能力分派](../../../src/storage/remote.rs)

## 协议与文件操作（FR-011、FR-023）

| 协议 | 可执行场景 | 能力限制或失败验收 | 实现 |
| --- | --- | --- | --- |
| HTTP 目录 | 从配置的 HTTP(S) 根目录列出子项并下载，可按配置使用 Basic 认证。 | 写入、删除和重命名均不可用。目录结果排除根外条目，下载跳转离开允许来源或根路径时失败。 | [HTTP 目录](../../../src/storage/remote/http_directory.rs) |
| WebDAV | 以 Basic、Digest 或 Token 连接，列目录、下载并在可写端验证创建、删除、复制、重命名和移动。 | 独立的删除空目录操作不可用。移动请求要求服务端禁止覆盖目标。重命名和复制沿用各自的覆盖语义。 | [WebDAV](../../../src/storage/remote/webdav.rs) |
| FTP / 显式 FTPS | 分别验证 FTP 和显式 FTPS 的列目录与传输。支持主动或被动传输及文件名编码配置。 | FTPS 验证端点证书身份和有效期，并保护控制与数据连接。复制依赖服务端扩展，缺少扩展时操作失败。可以显式删除空目录。 | [FTP / FTPS](../../../src/storage/remote/ftp.rs) [证书策略](../../../src/network/tls_client.rs) |
| SFTP | 用密码或私钥连接版本 3 至 6 的服务端，测试列目录、下载和空目录删除。 | 校验配置的已知主机密钥。未配置时通过会话请求确认。错误或已撤销的密钥不能连接。复制要求服务端提供文件复制扩展。 | [SFTP](../../../src/storage/remote/sftp.rs) [版本协商](../../../src/storage/remote/sftp/wire.rs) |
| SMB | 连接指定共享，列目录并读写文件。验证重命名、移动、删除空目录及服务端文件复制。 | 不把重解析点当作普通父目录。服务端无法完成复制时报告失败，目录不能走文件复制流程。 | [SMB](../../../src/storage/remote/smb.rs) |
| S3 | 使用已配置的存储桶与端点列出分页结果，验证对象下载、上传、复制和基于前缀的目录操作。 | 拒绝无效或重复的分页标记。删除空目录前检查前缀下的对象，非空前缀不会被该操作删除。 | [S3](../../../src/storage/remote/s3.rs) |
| NFS | 配置导出路径后，分别以 NFS v3 与 v4.0 列目录、读写、新建、移动和删除。 | 报告同步能力不可用。独立的复制和删除空目录操作不可用。拒绝不受支持的版本或无法确认目标不存在的移动。 | [NFS](../../../src/storage/remote/nfs.rs) |
| Nextcloud | 授权账号后浏览、读写和复制。使用有权限的文件验证历史版本及共享。 | 账号失效时读写能力不可用。账号或位置只读时拒绝修改。独立的删除空目录与高级续传不可用。 | [Nextcloud](../../../src/storage/remote/nextcloud.rs) [高级能力](../../../src/storage/remote/nextcloud/advanced.rs) |
| Seafile | 授权后选择资料库，列目录、读写、移动或删除。用有权限的用户令牌验证版本和共享。 | 资料库令牌不提供高级能力。复制、独立的删除空目录及高级续传不可用。被配置为只读的账号或位置应拒绝写入。 | [Seafile](../../../src/storage/remote/seafile.rs) [高级能力](../../../src/storage/remote/seafile/advanced.rs) |
| Google Drive | 用配置官方授权服务的 Pro 构建连接账号与所选根。通过条目标识读取文件并验证续传查询。 | 同名条目需要可识别的目标。复制和独立的删除空目录不可用。目录、快捷方式和 Google 原生文档不提供本宿主的文件历史能力。 | [云存储](../../../src/storage/remote/cloud.rs) [高级能力](../../../src/storage/remote/cloud/upload.rs) |
| Dropbox | 用配置官方授权服务的 Pro 构建连接账号，在所选根中浏览、读取并验证续传查询。 | 复制和独立的删除空目录不可用。只读条目不可用续传写入。高级共享与版本按所选文件及服务商返回的权限提供。 | [云存储](../../../src/storage/remote/cloud.rs) [高级能力](../../../src/storage/remote/cloud/upload.rs) |

## 连接、流式读写及续传（FR-009、FR-011、FR-024）

- 客户端可打开连接、查询通用能力、分批浏览目录、查询条目信息，并释放资源。远程目录每批最多返回 128 项，结束后释放浏览句柄。按路径查找出现重名时须提供足够的引用信息来确定目标。[远程存储分派](../../../src/storage/remote.rs)
- 普通上传可分块发送并提交结束。声明了长度时，发送过长、结束时写少了或供应方未消费完整数据都不能返回成功。下载分块返回数据、总大小信息和结束标记。[网络上传与下载](../../../src/storage/remote.rs)
- Google Drive 和 Dropbox 的高级续传支持开始、按偏移上传、查询、结束及取消。使用已确认偏移继续，发送到错误偏移须失败。远端最终提交结果不确定时保留可查询状态，后续核对服务端进度而非立即重发提交。保存任务后可按原连接、任务和位置重新载入，载入时核对远端状态。其他适配器的普通流式上传独立于这套续传接口。[续传操作](../../../src/storage/remote/resumable.rs) [云上传](../../../src/storage/remote/cloud/upload.rs) [恢复记录](../../../src/storage/accounts/uploads.rs)

## Pro URL 下载配对契约

使用与私有 Pro 实现配对的公开宿主验证 `downloadManager.cloudDestinations`。授权的 Google Drive 和 Dropbox 目录复用管理协议 v1 的网络连接句柄，目录引用可携带 `directoryId`。恢复时核对原账号、根目录、目录身份和写权限。已校验的源文件由宿主保留，重复交付使用云端确认偏移。配对及验收见同级 `FolderSpanHeadlessPro/specs/archive/2026-12-10-001-pro-url-downloads/tasks.md`。

## 账号、历史版本与共享（FR-012、FR-013、FR-025）

- Nextcloud 和官方云的授权可以发起、轮询和取消。在拒绝、失败、过期或取消后，原授权句柄终止。Seafile 提供直接授权和资料库查询。账号可列出和移除，失效凭据须重新授权。普通版没有官方云授权服务。[账号入口](../../../src/storage/accounts.rs) [官方授权](../../../src/storage/accounts/oauth.rs)
- Google Drive、Dropbox、Nextcloud、Seafile 的高级能力按条目和权限返回。适配器区分可用、权限不足、需要授权和不支持的情况。文件版本可列出和读取，恢复须确认并受写权限约束。服务商提供的共享能力可包含列表、创建链接、邀请或撤销。角色和是否允许到期时间以相应能力响应为准。[高级操作分派](../../../src/storage/remote/advanced.rs) [Google Drive 与 Dropbox](../../../src/storage/remote/cloud/upload.rs) [Nextcloud](../../../src/storage/remote/nextcloud/advanced.rs) [Seafile](../../../src/storage/remote/seafile/advanced.rs)

## 密码位置与私有暂存（FR-014 至 FR-015、FR-026）

- 使用独立内容上下文检查位置、设置密码、解锁、查询状态并锁定。位置绑定远程根、账号及当前授权，密码设置和解锁通过 HTTPS 或本机回环连接提交。位置只读时不能设置密码，错误密码不能取得解锁权限。检测到冲突的初始化材料时须保留并报告冲突。[密码位置入口](../../../src/storage/remote/content.rs) [密码位置初始化](../../../src/storage/remote/content/vault.rs)
- 解锁后可列出或查询逻辑条目、解析下载目标，并在权限允许时新建目录、重命名和删除。暂存支持创建、校验身份、完成和清理，私有读取和写入受所属上下文及任务限制。上传须校验并绑定准备阶段、上传对象及发布到的逻辑目标。任务或内容错配时拒绝发布，恢复时核对已有记录和远端上传状态。[内容操作](../../../src/storage/remote/content/operations.rs) [私有暂存](../../../src/storage/remote/content/stages.rs) [逻辑视图](../../../src/storage/remote/content/logical.rs)
- 下载解密成功后才发布目标文件。截断、损坏、校验错配或取消须保留本机目标的原有内容。旧版恢复文件接口返回不可用。Dropbox 或 Nextcloud 的未迁移分类资料在相应操作上报告需要恢复备份。[内容处理](../../../src/storage/remote/content/operations.rs) [内容入口](../../../src/storage/remote/content.rs) [内容加解密测试](../../../src/storage/content_crypto/tests.rs)
