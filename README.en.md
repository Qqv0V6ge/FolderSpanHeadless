# FolderSpanHeadlessRust

[简体中文](README.md)

An independent Rust host for the pinned FolderSpan Compose Web application. This is a **development preview**, not a complete JVM replacement. See the [capability matrix](docs/capability-matrix.en.md), [verification record](docs/verification.en.md), and [remaining tasks](openspec/changes/rust-host-parity/tasks.md).

Run `./folderspan-headless-rust` after extracting the portable archive (`folderspan-headless-rust.exe` on Windows). Portable packages need neither Cargo nor Java. Build, check and packaging commands below are for the source repository.

Implemented foundations: HTTP/HTTPS and WS/WSS on one port, protocol v1, independent credentials and sessions, bounded resources, local file operations, streaming Zstd, and persistent RSA/TLS identity. Outbound HTTP with explicit capture/pinning, share/MCP/device listeners, UDP, device TLS/framing and direct file/FSAR v2 archive transfers are connected. Nextcloud login polling and Seafile account/library-token authorization are connected, with AES-256-GCM encrypted host-private credentials and the ordinary-edition Pro boundary. Pro builds implement Google Drive/Dropbox PKCE authorization, basic files, protected resume, history and native sharing, with shared pinned-JVM checks. Nextcloud also has basic file I/O, history and native sharing with stable-reference checks; Seafile has account/repository-token file I/O plus user-token history and native sharing. Linux x64 passed this stage. Linux arm64/QEMU passed 92 defaults at 9d38108. At 9adf8b7 macOS arm64/x64 via Rosetta passed 92 each, Windows x64 passed 91, and Windows arm64 cross-release built successfully; its execution is user-waived. HTTP directory, WebDAV (Basic/Digest/Token) FTP/FTPS (active/passive, path encodings and bounded streaming I/O), SFTP v3–v6 (key approval, known_hosts, private keys and path guards), S3 (SigV4, markers, streaming/multipart uploads and server copy), SMB 2/3 (signing, server copy and reparse guards), and NFS v3/v4.0 (native RPC/XDR, lease renewal and stable-write verification) are connected; other network/cloud providers, advanced storage, content encryption and full Web/interoperability/platform acceptance remain outstanding.

```sh
cargo build --release --locked
target/release/folderspan-headless-rust --web-root /path/to/matching-web
target/release/folderspan-headless-rust --reset-web-ui-key
```

The storage-accounts.json path now contains authenticated ciphertext; keep its restricted storage-account-key.bin alongside backups. No hardware protection is claimed. Valid plaintext state from earlier Rust previews is upgraded in place; JVM state is never read.

Password locations now support initialization, unlock, authenticated history and logical file operations, task/identity-bound private staging, encrypted uploads, and authenticated atomic publication. All four JVM/Rust interchange combinations and failure recovery passed with a controlled Linux peer. Content keys and recovery records use the same independent encrypted store; restarting requires the content password again. Authenticated metadata does not conceal filenames. Full Web and final platform acceptance remain in progress.

Options: `--data-dir`, `--web-root`, `--port` (default 12043). Initial setup and offline key rotation show the management secret once; only its hash is persisted. State resides in the platform local data directory under `FolderSpanHeadlessRust`, with no JVM configuration migration. The original JVM instance lock is acquired as well.

```sh
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --all-targets --locked
FOLDERSPAN_JAVA=/path/to/jdk/bin/java cargo test --test jvm_lock -- --ignored
python3 -m unittest discover -s tests -p test_tools.py
openspec validate --all --strict
```

Web is an external artifact, sealed and verified by `tools/web_artifact.py`. The current JS artifact uses production Kotlin JS without webpack minification. `upstream.lock.json` pins its checksums. Portable packaging requires matching native architecture, verified JS, and a license bundle:

```sh
python3 tools/collect_licenses.py --target x86_64-unknown-linux-gnu
python3 tools/package.py --target x86_64-unknown-linux-gnu --binary target/release/folderspan-headless-rust
```

Packages are explicitly labeled preview. A remote repository and public release have not been created. Pro source and credentials are excluded. License: Apache-2.0, with upstream NOTICE and dependency notices.

Official OAuth requires a Pro distribution build: set FOLDERSPAN_STORAGE_BROKER_URL to the approved HTTPS broker at build time and use `cargo build --release --locked --features pro`. Ordinary builds accept no runtime broker setting. The broker contract passed loopback-model comparison with the JVM; real accounts, production brokers and complete browser flows remain unverified.

The encrypted storage-accounts.json state also contains protected upload records with temporary session URLs, task/connection identity and confirmed offsets. Management responses expose only secret-free upload state. Preserve storage-account-key.bin together with this state when backing it up.
