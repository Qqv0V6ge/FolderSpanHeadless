# FolderSpanHeadless

[English](README.en.md)

FolderSpan 的独立 Rust 无界面宿主，使用配套的 Compose Web。当前基线为 FolderSpan `4a65f1e7` 和 Pro `7f43417`。交付使用 0.1.0 便携预览包。兼容范围、复验结果和历史平台验收见 [能力矩阵](docs/capability-matrix.md) 与 [验收记录](docs/verification.md)。

覆盖管理协议 v1、同端口 HTTP/HTTPS 与 WS/WSS、本机文件与权限、NONE/Zstd、设备发现/TLS/直接文件/FSAR 归档/中继、分享/MCP、出站 HTTP，以及 FTP/FTPS、SFTP v3–v6、SMB 2/3、WebDAV、S3、NFS v3/v4.0、HTTP 目录。Nextcloud、Seafile、Google Drive、Dropbox 的既有授权、续传、历史、原生分享和内容加密契约均有受控对照；官方授权保留 Pro 分发边界。

解压对应便携包，运行 `./folderspan-headless`；Windows 运行 `folderspan-headless.exe`。便携包可携带配套 JS 或 Wasm，默认是 JS。运行时无需 Java、Cargo 或 Python。

Nextcloud 加密历史批量读取和本机文件兼容修补已在 Linux x64 验证。本机文件专项也在 macOS arm64/x64 和 Windows x64 运行。以下为此前 `945e039` 的六目标验收结果。

| 目标 | 默认测试 | 执行方式 |
| --- | --- | --- |
| Linux x64 | 132 通过，8 默认忽略 | Fedora 原生 |
| Linux arm64 | 132 通过，8 默认忽略 | bookworm/ARM64 + QEMU |
| macOS arm64 | 131 通过，7 默认忽略 | M4 原生 |
| macOS x64 | 131 通过，7 默认忽略 | Rosetta |
| Windows x64 | 130 通过，7 默认忽略 | Windows 10/MSVC |
| Windows arm64 | 交叉 release 通过 | 运行豁免 |

专项测试的实际执行另见记录；不能把默认忽略视为通过。Linux 二进制所需最高 GLIBC 符号为 2.34；Windows 两目标静态链接 CRT。六目标包含相应依赖许可和内外 SHA-256 校验。

支持 `--data-dir`、`--web-root`、`--bind-address`（默认监听所有网卡）、`--port`（默认 12043）和 `--reset-web-ui-key`。初次启动和轮换时仅显示一次管理密钥，磁盘保存其哈希；TLS 使用独立持久化自签名证书。系统本地数据目录下的 `FolderSpanHeadlessRust` 用于读取已安装版本的访问密钥、证书和配置。Rust 宿主与 FolderSpan Desktop 共用 `instance.lock`。

外置 JS 或 Wasm 使用本次固定版本的配套资源包，解压后将 `--web-root` 指向其资源目录；不要混用其他提交的 Web。源码仓库可用 `python3 tools/web_artifact.py --verify /path/to/web-root` 校验。

```sh
cargo build --release --locked
target/release/folderspan-headless --web-root /path/to/matching-web
target/release/folderspan-headless --data-dir /path/to/private-state --reset-web-ui-key
```

从旧 JVM Headless 切换时，先停止旧进程并保留原数据，再解压 Rust 包并用首次启动生成的密钥登录。新宿主生成独立 TLS 证书，更新信任记录前先核对新指纹。旧 JVM 数据需单独保留。

官方 OAuth 仅在 Pro 构建启用：将 FOLDERSPAN_STORAGE_BROKER_URL 设置为获准使用的 HTTPS 授权代理，再执行 `cargo build --release --locked --features pro`。普通版不接受运行时 broker 配置；本次未使用生产代理或真实云账号。

Web 端使用官方跨网房间时，运行 `--features pro` 构建的宿主，并用 `--web-root` 指向同一基线的 Pro JS 或 Wasm 制品。管理连接需使用 HTTPS 或本机回环地址。Rust 宿主将官方信令转发到固定的 WSS 网关。默认便携包携带普通版 Web。

storage-accounts.json 是认证加密信封，也保存受保护的续传/任务记录；主密钥位于同目录受限的 storage-account-key.bin，备份需要同时保管。密码位置、逻辑视图、私有暂存、认证历史、原子发布及不确定写恢复已接通；重启后重新输入内容密码。认证元数据不隐藏文件名。旧 Rust 预览的有效明文库会原地升级，不读取 JVM 状态。

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --all-targets --locked
FOLDERSPAN_JAVA=/path/to/jdk/bin/java cargo test --test jvm_lock_portable -- --ignored
python3 -m unittest discover -s tests -p 'test_*.py'
openspec validate --all --strict
```

发行前用 `tools/collect_licenses.py` 收集当前 Cargo.lock 对应目标的许可，再用 `tools/package.py` 打包。传入 `--web-root` 选择已校验的普通版 JS 或 Wasm，或传入 `--no-web-ui` 生成仅含宿主的包。性能原始样本见 [linux-x64-comparison.json](docs/linux-x64-comparison.json)，浏览器实际流程见 [browser-acceptance.json](docs/browser-acceptance.json)。

未验证真实云账号/生产代理、所有服务器/NAS 和硬件组合、GUI 保存选择器。SMB 强制加密共享在固定 JVM/Rust 均拒绝，NFS/Seafile 等保留原实现明确不支持的操作。固定 Web 在替换运行中后端后曾有一次异常页，已有“重启应用”操作恢复。详见矩阵。

许可证为 Apache-2.0，保留上游 NOTICE；不分发 Pro 源码、凭据、缓存或用户旧状态。原客户端工作区已有改动未纳入本仓库。
