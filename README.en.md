# FolderSpanHeadless

[简体中文](README.md)

The independent native Headless host for FolderSpan, paired with pinned Compose Web. The current baseline is FolderSpan `4a65f1e7` and Pro `7f43417`. Delivery uses 0.1.0 portable preview packages. See the [capability matrix](docs/capability-matrix.en.md) and [verification record](docs/verification.en.md) for compatibility scope, current checks and historical platform results.

Implemented: management v1, same-port HTTP/HTTPS and WS/WSS, local files/permissions, NONE/Zstd, device discovery/TLS/direct files/FSAR/relay, sharing/MCP, outbound HTTP, FTP/FTPS, SFTP v3–v6, SMB 2/3, WebDAV, S3, NFS v3/v4.0 and HTTP directories. Existing Nextcloud, Seafile, Google Drive and Dropbox authorization/resumable/history/native-sharing/content-encryption contracts have controlled comparisons; official authorization retains the Pro distribution boundary.

Extract the matching portable package and run `./folderspan-headless`, or `folderspan-headless.exe` on Windows. Portable packages can bundle matching JS or Wasm Web, with JS as the default. They require no Java, Cargo or Python at runtime.

The Nextcloud encrypted-history batches and local file compatibility fixes were verified on Linux x64. The local file tests also ran on macOS arm64/x64 and Windows x64. The table records the six-target acceptance results for `945e039`.

| Target | Default tests | Execution |
| --- | --- | --- |
| Linux x64 | 132 passed, 8 ignored | Native Fedora |
| Linux arm64 | 132 passed, 8 ignored | bookworm/ARM64 with QEMU |
| macOS arm64 | 131 passed, 7 ignored | Native M4 |
| macOS x64 | 131 passed, 7 ignored | Rosetta |
| Windows x64 | 130 passed, 7 ignored | Windows 10/MSVC |
| Windows arm64 | Cross release passed | Execution waived |

Explicit specialized runs are documented separately; ignored tests are not implicitly passed. The highest required Linux GLIBC symbol is 2.34. Both Windows targets statically link the CRT. Each package contains target-specific dependency licenses and internal/external SHA-256 checksums.

Options include `--data-dir`, `--web-root`, `--bind-address` (all interfaces by default), `--port` (default 12043), and `--reset-web-ui-key`. The management key is displayed once at initialization/reset; only its hash is stored. TLS uses an independent persistent self-signed certificate. The host uses `FolderSpanHeadlessRust` under the system local data directory to reuse the installed version's management key, certificate, and settings. The Rust host shares `instance.lock` with FolderSpan Desktop.

For external JS or Wasm, extract the matching pinned resource archive and pass its directory to `--web-root`. Do not mix Web revisions. From the source repository, verify it with `python3 tools/web_artifact.py --verify /path/to/web-root`.

```sh
cargo build --release --locked
target/release/folderspan-headless --web-root /path/to/matching-web
target/release/folderspan-headless --data-dir /path/to/private-state --reset-web-ui-key
```

To replace the old JVM Headless, stop it and keep its data as a backup. Extract the Rust package and sign in with its initial key. Verify the new TLS fingerprint before updating trust records.

Official OAuth is enabled only for Pro builds. Set FOLDERSPAN_STORAGE_BROKER_URL to an approved HTTPS authorization broker and run `cargo build --release --locked --features pro`. Ordinary builds reject runtime broker configuration. No production broker or real cloud account was used.

For official cross-network rooms in Web, run a host built with `--features pro` and point `--web-root` at the matching Pro JS or Wasm artifact. The management connection requires HTTPS or local loopback. The Rust host relays official signaling to the pinned WSS gateway. Default portable packages bundle standard Web.

storage-accounts.json is an authenticated encrypted envelope containing protected upload/task records. Its restricted storage-account-key.bin must be backed up with it. Password locations, logical views, private staging, authenticated history, atomic publication and uncertain-write recovery are connected; enter content passwords again after restart. Authenticated metadata does not hide filenames. Valid plaintext state from old Rust previews is upgraded in place; JVM state is not read.

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --all-targets --locked
FOLDERSPAN_JAVA=/path/to/jdk/bin/java cargo test --test jvm_lock_portable -- --ignored
python3 -m unittest discover -s tests -p 'test_*.py'
openspec validate --all --strict
```

Collect current target/Cargo.lock licenses with `tools/collect_licenses.py`, then run `tools/package.py`. Use `--web-root` to select a verified standard JS or Wasm build, or `--no-web-ui` to omit Web assets. Raw performance samples are in [linux-x64-comparison.json](docs/linux-x64-comparison.json); actual browser flows are in [browser-acceptance.json](docs/browser-acceptance.json).

Untested: production cloud accounts/brokers, every server/NAS/hardware combination and GUI save pickers. Enforced SMB encryption is rejected by both pinned hosts; explicitly unsupported NFS/Seafile operations remain unsupported. Replacing a running backend once produced a fixed-Web error page; its existing Restart app action recovered. See the matrix.

Apache-2.0 with upstream NOTICE retained. Pro sources, credentials, caches and prior user state are not distributed. Existing edits in the original client workspace were not included.
