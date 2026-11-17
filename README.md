# FolderSpanHeadlessRust

[English](README.en.md)

独立 Rust 无头宿主，复用固定版本 Compose Web。当前是**开发预览，尚未完成批准计划的完整兼容验收**；具体未完成项见 [能力矩阵](docs/capability-matrix.md) 和 [任务表](openspec/changes/rust-host-parity/tasks.md)。

解压便携包后运行 `./folderspan-headless-rust`（Windows 为 `folderspan-headless-rust.exe`）。便携包无需 Cargo 或 Java；下面的构建、验证和打包命令均用于源码仓库。

已实现 HTTP/HTTPS 与 WS/WSS 同端口服务、v1 管理协议、独立凭据/会话/资源、本地文件操作、流式 Zstd、独立 RSA/TLS 身份。另已接通出站 HTTP 及证书固定、分享/MCP/设备监听、UDP、设备 TLS/帧传输、直接文件与 FSAR v2 归档传输。网络盘现已接通 HTTP 目录、WebDAV（Basic/Digest/Token）及 FTP/FTPS（主动/被动、路径编码和有界读写）、SFTP v3–v6（密钥审批、known_hosts、私钥认证与路径检查）、S3（SigV4、目录标记、流式/分片上传和服务器复制）、SMB 2/3（签名、服务器复制和逐级重解析点检查）及 NFS v3/v4.0（原生 RPC/XDR、续租与稳定写入校验）。另已接通 Nextcloud 登录轮询与 Seafile 账号/资料库令牌授权，凭据以 AES-256-GCM 保存在宿主私有目录，普通版保留官方授权的 Pro 限制；Pro 构建已接通 Google Drive/Dropbox 的 PKCE 授权、基础文件、受保护续传、历史版本和原生分享，并通过固定 JVM 共用检查；Nextcloud 另已接通带文件 ID 校验的基础文件操作、历史版本与原生分享，Seafile 已接通账号/资料库令牌下的基础文件操作，以及账号令牌下的历史版本和原生分享。Linux x64 已通过本阶段验收；Linux arm64（QEMU）在 9d38108 通过 92 项默认测试；9adf8b7 的 macOS arm64/x64（Rosetta）各通过 92 项，Windows x64 通过 91 项，Windows arm64 交叉 release 已构建；Windows arm64 实机验收已按用户要求跳过；其余网络协议、云盘、存储高级功能、内容加密及完整 Web/跨语言/跨平台验收仍未完成，不可直接替换生产 JVM 宿主。

```sh
cargo build --release --locked
target/release/folderspan-headless-rust --web-root /path/to/matching-web
# 离线轮换管理密钥
target/release/folderspan-headless-rust --reset-web-ui-key
```

官方 OAuth 仅在 Pro 分发构建中启用：构建时设置 FOLDERSPAN_STORAGE_BROKER_URL 为获准使用的 HTTPS 授权代理，并传入 `cargo build --release --locked --features pro`。普通版不接受运行时 broker 配置。代理协议已用本机模拟服务对照 JVM；真实账号、生产代理及完整浏览器闭环仍待后续验收。

账号库 storage-accounts.json 现为认证加密信封；该库还保存含临时会话 URL、任务/连接绑定和确认偏移的受保护上传记录，管理接口只返回不含秘密的上传状态。主密钥在同目录的受限文件 storage-account-key.bin。备份需一并保管，这不提供硬件保护。旧 Rust 预览的有效明文库会原地升级，不读取 JVM 状态。

密码位置已接通初始化、解锁、认证历史与逻辑文件操作，以及绑定任务/身份的私有暂存、密文上传和认证后原子发布；四组 JVM/Rust 互通和失败恢复在 Linux 受控对端通过。内容密钥与恢复记录保存在上述独立加密库，重启后须重新输入内容密码解锁；认证元数据不隐藏文件名。完整 Web 和最终跨平台复验仍在进行。

支持 `--data-dir`、`--web-root`、`--port`（默认 12043）。初次运行及轮换时仅显示一次管理密钥，磁盘只保存其哈希。TLS 使用独立持久化自签名证书。默认数据目录为系统本地数据目录下的 `FolderSpanHeadlessRust`，不读取/迁移 JVM 设置；同时锁定 JVM 的 instance.lock 保留互斥语义。

```sh
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --all-targets --locked
FOLDERSPAN_JAVA=/path/to/jdk/bin/java cargo test --test jvm_lock -- --ignored
openspec validate --all --strict
```

Web 制品必须来自 [固定源码](docs/protocol-baseline.md)，打包工具验证逐文件校验值。远程仓库创建及公开发布尚未执行。上游现有未提交改动未纳入本仓库。

许可证：Apache-2.0；上游派生行为保留其 NOTICE。Pro 源码不随本仓库及普通版 Web 分发。

验证记录与构建限制见 [verification.md](docs/verification.md)。便携打包前执行 `python3 tools/collect_licenses.py --target x86_64-unknown-linux-gnu`，再执行 `python3 tools/package.py --target x86_64-unknown-linux-gnu --binary target/release/folderspan-headless-rust`。
