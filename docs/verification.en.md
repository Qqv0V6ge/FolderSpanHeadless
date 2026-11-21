# Stage verification record

This record retains historical results. See “Switching hosts while signed in” below and the capability matrix for the current baseline and verification scope.

Executed on the selected Linux development host `fedora`, directory `/home/webb/FolderSpanProjects/FolderSpanHeadlessRust`, x86_64, Cargo/Rust 1.88.0. The native application does not require Java at runtime.

Pinned upstream: `860e821fabaf3504908da39275e65cfb09fe255d`; corresponding Pro: `84aefe76310da28d92d0b0efe5bb102ff8639536`. Standard Web excludes Pro source. All **3096 original upstream files** were rehashed after building and remained unchanged. The existing client workspace was not modified.

Executed checks:

- `cargo fmt --check`
- `cargo test --all-targets --locked`: native file/protocol/session/identity/compression tests and HTTP/WS integration.
- `cargo clippy --all-targets --locked -- -D warnings`
- `FOLDERSPAN_JAVA=/home/webb/.jdks/corretto-17.0.20.1/bin/java cargo test --test jvm_lock --locked -- --ignored`: bidirectional JVM/native exclusion and normal shutdown.
- `python3 -m unittest discover -s tests -p test_tools.py`: artifact tampering/missing/extra files and wrong native architecture.
- `python3 tools/smoke.py`: release-binary HTTP/WSS probes, certificate fingerprint verification, file reads and one-sample measurements.
- `openspec validate --all --strict`

Web uses production Kotlin JS from the pinned source. Production webpack minimization first exhausted its worker heap; the larger-heap retry was stopped after prolonged processing. The completed artifact uses webpack `--no-optimization-minimize`, followed by:

```sh
./gradlew --no-daemon --max-workers=2 --no-configuration-cache -PincludeProMain=false \
  :app:webApp:jsBrowserDistribution -x :app:webApp:jsBrowserProductionWebpack
```

`tools/web_artifact.py` seals every file; `upstream.lock.json` pins the tree checksum. The preview portable archive includes native executable, matching JS, checksum manifest and license notices.

An isolated agent-browser session rendered the actual Web login page: [screenshot](screenshot-login.png). Authenticated browser business flows were not exercised; protocol probes are not full UI acceptance.

[Measurements](linux-x64-metrics.json) are a single Linux loopback, warm-cache, 16 MiB range-read sample. Idle RSS was measured without active browser business; transfer RSS is sampled, not a continuous peak. No JVM comparison or performance-gain claim is made.

Not verified: the other five targets, macOS/Windows behavior, Wasm, the complete shared JVM protocol suite, cross-language compression/encryption formats, and outstanding capability-matrix protocols. The six-target workflow is configuration only and has not run in CI.


## HTTP, listeners and devices (2026-11-16)

In the same Linux directory, formatting, strict Clippy and locked all-target tests passed: 42 tests, with the JDK lock test ignored by default. Added four outbound HTTP tests, sixteen listener/device integration tests, and frame/FSAR/resource/progress unit checks. Tests use temporary state and local peers without production accounts.

Coverage includes bounded 2 MiB HTTP streams, lengths/headers, redirects disabled, explicit capture/pinning, isolation/cancellation, shared HTTP/HTTPS ports, loopback-only MCP and limits, device ALPN/approval ports, private-path/symlink rejection, forty interrupted approvals and port reuse.

Device tests cover little-endian framing, 64 KiB payloads, 256 streams, exhausted/restored credit, cancelled reservations, control frames, Ping/Pong and reset. Host transfers cover automatic OPEN, pause/resume, terminal-marker commitment, cleanup of new partial targets, retention of existing partial-write evidence, NONE/Zstd FSAR v2, directories/empty/Unicode files, entry approvals, traversal rejection, partial results, late-frame draining and relay. A fixed FSAR byte fixture is checked; Rust round trips do not establish JVM interoperability. Existing partial writes are retained without automatic replay.

Prost handles pinned Protobuf fields without Java/protoc at runtime. The independent repository is non-shallow with no tags or remote; its development version stays 0.1.0, with management v1, FSAR v2 and the identity version unchanged. Network/cloud/content-encryption work and overall acceptance remain incomplete.


## Shared platform protocol checks

tools/platform_conformance.py passed against the pinned standard-edition JVM headless and the corrected Rust release. It exercises sixteen reverse approvals with out-of-order correlation, fixed-length response completion, thirty-two cancelled blocking commands/429 recovery, sixty-four session resources, disconnect cleanup of cache/listeners, UDP event overflow, oversized packets and lease expiry after sixty-five seconds without management heartbeats. JVM uses JDK 17 and the frozen source. Both hosts have isolated home/preferences/data. Rust exited with code zero and removed temporary state.

The shared HTTP/WSS baseline also passed on both hosts. All 3096 original upstream files were rehashed and remain unchanged. A regression fixes early release of a fixed-length response handle before the browser's final POST. The full Rust suite now passes 43 tests, with the JDK lock test run separately.

These checks do not establish network/cloud/content-encryption or cross-platform acceptance, which remain outstanding.


## HTTP directory stage

The pinned parsing vector and three network integration tests pass; the full Rust suite now has 47 passing tests and strict Clippy passes. Coverage includes root/name encoding, safe immediate children, 128-entry pages, metadata, read-only enforcement, session isolation, bounded 2 MiB downloads, independent transfer lifetime, allowed redirects, cross-origin/root/cycle rejection, length changes, non-HTML responses and release cancellation.

The shared suite also exercised real HTTP directory peers against both the pinned standard JVM and the Rust release. Both passed 413 status/body checks, forbidden GET bodies and chunked-upload rejection. Header-rejected requests deliberately do not continue sending a large body. Cross-origin feedback-header exposure is covered by HTTP integration.

An isolated agent-browser session exercised the fixed JS login/onboarding, host directory listing, Unicode file creation and rename, with disk verification; [screenshot](screenshot-files.png). Delete and complete share/MCP/device/network/authorization/Wasm browser flows remain outstanding, so task 4.3 stays open. The browser, both test runtimes and private temporary state were cleaned up; the sealed Web artifact was not changed.

The aggregate network task remains open: this stage connected HTTP directory; other protocols and full NFS v3/v4 parity remain required.

## WebDAV and license packaging stage

Executed in the same selected Linux directory. Added WebDAV, bounded network uploads, five WebDAV integration tests and path/header/XML regressions. All 53 Rust tests, formatting and strict Clippy pass. Coverage includes Basic/Digest/Token, custom authorization overrides, XML/date defaults, Unicode/custom separators, Overwrite:T for COPY/rename and F for move, bounded 2 MiB streams, independent transfers, length failures, redirect rejection, download release and backpressured upload cancellation.

tools/webdav_conformance.py is called by the shared platform suite. It passed against both the pinned standard JVM and Rust release for three authentication modes, Unicode metadata/path encoding, directory/file operations, COPY/MOVE, downloads and Basic/Token uploads. Both observed hosts preserve & in path segments, now asserted as a pinned behavior. A separate Rust test verifies Digest uploads: a read-only PROPFIND obtains the challenge before writing; writes are never replayed after authentication or uncertain server failures. This does not claim JVM streaming-write replay acceptance.

XML is bounded to 8 MiB and 200000 nodes, with external entities rejected. Streaming Digest negotiates auth, rejecting auth-int-only or non-ASCII challenges safely. Additional real-server compatibility remains outstanding; the aggregate network task stays open.

License packaging now pins the target, Cargo.lock SHA-256 and every license file hash, rejecting stale, modified or extra files. The selectors 0.41.0 crate omits its standalone license; the bundle includes Mozilla's original MPL 2.0, original source notice and source download/revision links. Four Python artifact-tool regressions pass. Dependency changes require license recollection.

## FTP/FTPS stage

Implemented in the same selected Linux directory. Added explicit FTPS, active/passive data channels and Auto/Utf8/Gb18030/ShiftJis/Cp949/Windows1251 encodings. Regressions cover bounded Unix/DOS LIST, hidden/symlink metadata, Unicode/trailing-space names, pages, create/delete/empty-directory removal, SITE CPFR/CPTO, rename, move conflicts, 2 MiB streams, unknown-size uploads, cancellation, length failures and no uncertain-write replay. Operations/transfers own separate connections and never reuse failed sockets.

All 60 Rust tests, formatting, strict Clippy and five Python artifact-tool checks pass. Isolated stdlib peers and temporary certificates use no production accounts. Other LIST dialects and real-server acceptance remain open; aggregate task 3.4 is not complete.

Both ftp and ftps in tools/ftp_conformance.py passed against the pinned standard JVM and Rust release, exercising both modes/all six encodings, dates, symlinks, copy/move/conflicts, pages, streams, unknown lengths, 409/500 classification, uncertain writes and certificate policy. They are called by the shared platform suite. FTPS probes need Python SSL and OpenSSL with x509 -not_before/-not_after; this host has OpenSSL 4.0.3. The native runtime requires neither Python nor the OpenSSL executable.

Pinned Commons Net validates supplied certificate dates and the client enables hostname checks, without CA-path validation. Rust therefore accepts valid self-signed certificates matching the endpoint, only for FTP/FTPS. WebDAV, HTTP directory, ordinary outbound HTTP and device fingerprint policies are unchanged. Regressions reject expired/future dates, wrong SAN/CN, malformed DER, expired intermediates and invalid TLS 1.2/1.3 handshake signatures; CN fallback/wildcards are retained. This is not default PKI authentication.

A direct JDK 17 Commons Net/Python FTP_TLS minimal comparison identified Java data-channel TLS shutdown differences. The peer tolerates that EOF, checks committed lengths/SHA-256, and sends the FTP completion response. Temporary runtimes, certificates, private keys and test trust stores were removed.

Async uploads preserve terminal status/error classification instead of flattening failures into generic 500; length errors remain 409. Stat splits the original display path before normalization, matching StorageProvider and avoiding trailing-space/separator aliases.

The suppaftp 12.2.1, asn1-rs-impl 0.2.0 and lazy-regex-proc_macros 3.6.2 crates omit workspace license texts. Original MIT texts, source notices and hashes are pinned to exact Cargo VCS commits; collection checks license identifiers/revisions/hashes and refuses changed overrides. Overall implementation remains incomplete.

## SFTP v3 stage

Implemented on the same Linux host/directory. Russh handles SSH key exchange/signatures/authentication. Host trust uses the browser sftp-host-key SHA256 callback or explicit known_hosts keys, patterns/negation, ports and hashes. Only supplied password/private-key credentials are used. Each operation/transfer owns its TCP socket; close interrupts sockets and pending approval callbacks. Credential request bodies and private-key temporaries are zeroized.

The native v3 codec bounds packets to 256 KiB and validates IDs/types, attribute masks, lengths and trailing bytes. Reads are 64 KiB and writes 32 KiB; directory names are bounded to 8 MiB/100000 entries. Handles/extensions retain opaque bytes. supported/supported2 copy-file capability parsing matches pinned Apache SSHD. Russh-sftp is a development peer only; runtime uses this repository's codec. Fixed vectors cover non-UTF-8 bytes, binary attributes/extensions, IDs, truncation and oversized rejection.

Four SFTP integration and four codec/host-pattern checks pass. The full Rust suite has 68 passing tests and strict Clippy passes. Coverage includes approval-before-auth, allow/deny, forty interrupted approvals, password/private keys, hashed/changed keys, Unicode/trailing spaces, pages, copy/move conflicts, prefix symlink/special-file rejection, 2 MiB streams, unknown lengths, independent transfer lifetime, cancellation and uncertain-write evidence.

tools/sftp_conformance.py passed on pinned standard JVM and Rust release with examples/sftp_peer.rs, covering authentication/approvals, metadata/pages, copy/move, path guards, streams, ownership and failed writes. Build the example with cargo build --example sftp_peer --locked first. It binds loopback and generates temporary test credentials in private state; processes/credentials are cleaned. The shared platform suite now includes it.

This is v3 groundwork: other SFTP versions, certificate known_hosts entries and real-server combinations remain outstanding. Revoked/unsupported trust entries fail closed without falling back to browser approval. SMB/S3/NFS v3/v4 and the remaining overall plan are incomplete.

Missing dependency license texts are pinned by version and bound to Cargo.lock archive checksums/VCS hints/dirty flags. Russh-util 0.52.0 has a dirty VCS hint; its published archive checksum identifies actual source, without claiming Git identity. Apache-2.0 text follows its package declaration. Five artifact-tool regressions cover changed dirty flags, archives and license text.

## S3 stage

Implemented on the same selected Linux host/directory. S3 reuses locked reqwest, HMAC/SHA-256, chrono and XML dependencies. SigV4, explicit session tokens, path/virtual-host addressing and endpoint base paths are implemented. Paths trim leading/trailing whitespace as the pinned implementation does; trailing-space object-name preservation is not claimed. Virtual-host URL/header construction has unit coverage; the shared network peer uses path addressing.

Connected directory markers, ListObjectsV2/cursors, 128-entry platform pages, metadata, create/delete/empty-directory removal, CopyObject and rename/move. Directory rename copies every source before deleting any; partial copy failures retain sources and copied results. Move rejects existing/descendant destinations. Segment encoding preserves Unicode and special characters. Repeated cursors map to 409, malformed listings/lengths to 400, and server failures to 500.

XML is bounded to 8 MiB/200000 nodes, total names to 64 MiB, entries to 500000 and cursors to 64 KiB without repetition. Recursive writes additionally reject unsafe or out-of-prefix server keys. Requests disable redirects, proxies and automatic retries.

Known-length uploads switch to multipart at 16 MiB, normally use 8 MiB parts and at most 10000 parts. The native reader consumes at most 64 KiB from a single-slot channel without whole-part buffers, and waits for browser EOF/length confirmation before completion. Copy responses reject embedded errors; multipart completion requires successful XML and a nonempty ETag, also rejecting [S3 errors embedded in HTTP 200](https://docs.aws.amazon.com/AmazonS3/latest/API/API_CompleteMultipartUpload.html). This completion check is deliberately stricter than the pinned JVM's status-only check.

Upload resource shutdown signals cancellation and awaits bounded task cleanup; other existing resources retain their abort policy. Cancelled/failed multipart operations attempt AbortMultipartUpload for at most ten seconds, without deleting or replaying uncertain object writes. An initiation response lost before obtaining its upload ID cannot be actively aborted; real services still need orphan-upload lifecycle rules.

The path/XML/cursor/addressing unit check and three integration groups pass; all 72 Rust tests pass with the JDK-specific test ignored by default. Coverage includes 2 MiB streams, three-part 16 MiB + 17-byte uploads, independent transfer lifetime, failed parts, embedded completion errors, uncertain committed writes, cancellation after all declared bytes but before EOF, out-of-prefix listings and no replay. Formatting, strict Clippy, five Python artifact checks and strict OpenSpec validation pass.

tools/s3_conformance.py is called by the shared platform suite and passed against both the pinned standard JVM and Rust release. An independent stdlib peer validates actual SigV4/HMAC, tokens, canonical Host/path/query, 300-entry pagination, markers, Unicode/special characters, copy/move/conflicts, copy-before-delete, streams, multipart byte lengths/ETags/hashes and uncertain failures without retry. Temporary hosts/peers were cleaned up, with no production accounts or sealed Web changes.

Real S3 services, ranges/persistent resume and advanced storage remain outstanding, as do SMB/NFS and the rest of the approved plan. Aggregate task 3.4 stays open and Linux packages remain previews.

## SMB stage

Implemented on the same Linux host/directory with exactly pinned smb2 0.26.0 and Rust 1.88.0; the system default toolchain is unchanged. Low-level Connection/Session/Tree messages reuse NTLM, signing, correlation, remote copy and socket lifetime without automatic name mapping, DFS following or reconnect. Credentials are explicit and host-owned password values are zeroized. The native runtime needs no Java, Samba, Podman or OS mounts.

Connected signed SMB 2.0.2/2.1/3.0/3.0.2/3.1.1, metadata/hidden/reparse flags, pages, create/delete/empty-directory removal, rename/move, recursive deletion and FSCTL server copy. Operations/transfers own separate connections. Every path prefix, including the share root, is opened with FILE_OPEN_REPARSE_POINT and checked; reparse/unsafe parents yield 403 before opening the leaf. The final open retains the flag. Both source and destination are checked and move verifies conflicts.

Streams use at most 64 KiB, directory responses 64 KiB per round and 8 MiB/100000 total, with at most 256 path components. Parsing validates offsets, UTF-16, sizes, commands, status, structures and I/O lengths. Close/flush/set-info require real responses. Uploads flush before close; cancellation marks the connection dead and wakes waiters. Default config still opens a handle; an actual operation missing its share returns 409 as on the pinned JVM.

The private rootless fixture runs Samba 4.22.11 on Debian 13 and builds from tools/smb-test.Dockerfile with only tools as build context. No upstream/Pro/Web source or private credentials enter it. Accounts/shares are temporary, host ports bind loopback and cleanup removes containers/directories. Readiness performs SMB negotiation, after preparing Samba's container runtime directory.

Two wire/path/mock checks pass; all 74 default Rust tests pass, with JDK/Samba-specific checks ignored by default. Explicit Samba checks pass across all five signed dialects for pages, Unicode/dates, copy content, mutations, recursive deletion, streams/unknown lengths, transfer lifetime, wrong passwords and real symlink denial. Mock tests verify that reparse parents stop before opening the leaf, every CREATE carries the no-follow option, and connection shutdown wakes outstanding requests.

tools/smb_conformance.py joins the shared platform suite and passed the same matrix on the pinned standard JVM and Rust release. Required-encryption shares under SMB3.0/3.1.1 return 500 on both hosts; these are explicit rejection checks, not successful encrypted I/O. Other NAS/Windows/IPv6/platform combinations and advanced storage remain open.

A fault proxy drops the acknowledgement after the server confirms its first WRITE. Both hosts return failure, retain the committed abc bytes and record exactly one WRITE/one successful server response without replay. The pinned JVM takes about sixty seconds in this case; only this wait uses a 75-second socket window, still handling management heartbeats.

Formatting, strict Clippy, five Python artifact checks, strict OpenSpec and release builds pass. Licenses were recollected for 369 production dependencies with current-lock/file hashes and no new overrides. Packages remain Linux x64 previews; aggregate task 3.4 and the rest of the approved plan stay open.

To reproduce the Linux Samba check:

```sh
podman build -t localhost/folderspan-headless-rust-smb-test:debian13 -f tools/smb-test.Dockerfile tools
cargo test --test networks_smb --locked -- --ignored --nocapture
```

Select a dialect through FOLDERSPAN_SMB_TEST_PROTOCOL (SMB2_02/SMB2_10/SMB3_00/SMB3_02/SMB3_11); FOLDERSPAN_SMB_TEST_ENCRYPT=1 checks rejection of required-encryption shares.


## NFS v3/v4.0 stage

Implemented on the same Fedora Linux development host and repository. The pinned behavior is ported using native TCP ONC RPC/XDR and AUTH_SYS, v3 MOUNT/GETPORT, and v4.0 COMPOUND, client identity, OPEN/confirmation, delegation return, renewal and CLOSE. No Cargo dependency was added, and runtime needs neither system mounts nor NFS tools. Operations/transfers own independent connections. RPC validates transaction IDs and acceptance/authentication status, with 128-fragment/8 MiB bounds. Cancellation/incomplete responses close the connection without reconnecting or replaying. An independent TCP test checks the mount v3/TCP portmapper request and rejects zero/invalid ports. Live Ganesha tests use explicit mountPort; host port 111 was not bound.

Pinned defaults (v4, root export, uid/gid 0 and at most 16 groups), literal trailing spaces and prefix symlink checks are preserved. Protocol errors return 500, path/type/conflict failures 409, and unknown upload sizes 400. Directory metadata includes creation time 0 and actual modification time; platform pages contain at most 128 entries. sync remains false; unsupported copy/delete-empty-directory return 500, and directory deletion issues RMDIR without recursive emulation.

Streams are bounded to 64 KiB. Known-length uploads advance only by acknowledged short-write counts and require browser EOF/length agreement. FILE_SYNC is requested; unstable replies retain a verifier and require matching final COMMIT. Changed verifiers fail without replay. V4 renews every 15 seconds and grants CLOSE up to five seconds after completion/cancellation. A lost OPEN confirmation cannot provide a known state handle for cleanup.

The real peer is rootless Podman Ganesha 6.5-5 with FSAL_MEM, image cbf3e9222276d08c40179fd795c3e0e836fdd38462f4b8552613240aac9209ac. Private temporary exports and loopback random ports are cleaned afterward. An independent Python RPC seeder verifies actual bytes by reading them back. Files of 1 MiB + 4/17 bytes were exercised within the MEM fixture's Inode_Size=1114112 limit; that is not a host file-size limit or a power-loss durability result.

The explicit networks_nfs integration passed v3/v4.0 metadata, 300 entries, Unicode/trailing spaces, symlink guards, CRUD/moves/conflicts, nonempty-directory rejection, streaming, parent-handle release, cancellation and invalid lengths. Shared nfs_conformance checks passed on pinned ordinary JVM and Rust release, including forced unstable WRITE replies, COMMIT/WRITE verifier changes and discarded successful WRITE confirmation. Actual data remains and WRITE counts prove no replay. Both peers showed renewal and normal CLOSE. This cancellation fixture did not observe successful JVM CLOSE; Rust additionally requires successful cancellation CLOSE. Both retain partially written data. This observation does not claim the JVM lacks finally cleanup.

Strict Clippy, formatting and the complete Rust suite passed; JDK/Samba/Ganesha integration tests are explicitly ignored by default. Python artifact checks, strict OpenSpec validation and release results are recorded in stage logs. Pinned Web/Pro sources are unchanged. Aggregate task 3.4 remains open, including SFTP versions/certificate entries; cloud, advanced storage, encryption and platform acceptance also remain outstanding.

```sh
podman build -t localhost/folderspan-headless-rust-nfs-test:debian13 -f tools/nfs-test.Dockerfile tools
cargo test --test networks_nfs --locked -- --ignored --nocapture
```


## Cloud account authorization stage

Implemented on the same Linux host. Added storage accounts/start/poll/cancel/seafile/libraries/remove routes, Nextcloud Login Flow v2 and Seafile account/repository-token authorization using existing HTTP dependencies. Ordinary-edition Google Drive/Dropbox authorization returns 409 before network I/O. No broker, production endpoint, credential or Pro source is installed/distributed. Cloud file operations and the Pro authorization flow remain outstanding; task 3.5 is not checked off.

Version-1 state lives in data-dir/storage-accounts.json and uses atomic replacement, Unix directory mode 0700/file mode 0600. Symlink, oversized, malformed and unsupported state fails closed without clearing existing accounts. State is bounded to 32 MiB; authorization JSON to 1 MiB and library responses to 8 MiB/500000 entries. Browser responses contain metadata only. Owned credential values and serialization buffers are zeroed; no claim is made about every HTTP-library/OS copy. Platform permissions still require hardware validation.

Nextcloud login/poll URLs must stay on the configured origin and within its instance path. There are no redirects or write retries. At most 32 authorizations exist for 20 minutes, scoped to their management session. Cancellation, expiry, success or rejected resource ownership releases capacity. App passwords are checked against OCS identity before installation; failures/cancellation attempt revocation for up to three seconds without installing an account. Cleanup tasks are tracked, and orderly shutdown waits for stopped management operations and started bounded revocations. Unavailable peers or forced process termination can prevent revocation.

Reauthorization preserves provider, provider account ID and canonical server. Seafile repository tokens are bound to actual repo_id and server read-only permission. Install/reauthorize/remove retires the authorization generation for later content-unlock invalidation. Failed persistence leaves memory unchanged. Nextcloud removal persists local deletion first; remote revocation rejection preserves deletion and returns pinned JVM status 409.

Four Rust account/state regressions cover restore/private permissions, account/server/library isolation, atomic failures, expiry and password recovery after request cancellation. The complete default Rust suite has 84 passing tests; strict Clippy and formatting passed. Shared storage_conformance probes passed on pinned ordinary JVM and Rust release with an independent loopback standard-library peer: secret-free metadata, session/retired handles, identity/reauthorization checks, URL boundaries, no redirects, response limits, invalid JSON, revocation failure, library/read-only binding, 32 authorizations and recovered capacity. Missing handles are 400; known handles with the wrong resource type are 409. All credentials are synthetic; temporary runtimes/state are cleaned.

The shared probe is integrated into platform_conformance.py. Pinned Web/Pro sources remain unchanged. Cloud file I/O, advanced storage, content encryption, platform behavior and complete browser acceptance remain in progress; the host remains a development preview.


## Nextcloud basic file stage

Implemented on the same Linux host using existing DAV transfer/copy/move code, with no new dependency. Each operation reads current account state and validates provider/server/root and read-only permission. Transfers outlive their parent handle; account removal immediately invalidates old-handle capabilities and subsequent operations. Ordinary Google Drive/Dropbox handles now match the pinned source: read/write/delete/rename=false, sync=true, and authorization/I/O fails with 409 without pretending the feature is available.

Listings request fileid/permissions and HTTP modification dates. Stable decimal IDs are taken only from successful 200 propstat blocks. Selected file, parent and ancestor IDs/path scope are checked before operations. XML limits remain 8 MiB/200000 nodes and 100000 directory entries; DTD/entities and missing/invalid IDs fail. Generic DAV and Nextcloud now preserve pinned isSymbolicLinkKnown=false rather than claiming unprovided link information is known.

Legacy DAV trims paths/display names. That behavior is retained for parsing/basic transfers, so trailing-space names are not claimed to round-trip completely. Rust additionally validates the actual trimmed path against any selected stable ID before read/write/copy/move; a mismatch returns 400. This is deliberately stricter than the pinned source. A Rust-specific probe uses distinct space/space-with-trailing-space file IDs and verifies no wrong-file read/write. Nextcloud stat uses the original path.

Shared nextcloud_conformance checks passed on pinned ordinary JVM and Rust release: account/server/root, capabilities, 300 entries, Unicode/special characters, CRUD/copy/move/conflicts, unsupported delete-empty-directory, HTTP dates/IDs, parent/ancestor rejection, 2 MiB + 4 bytes, transfer ownership/cancellation, read-only/removal, invalid IDs/DTD and preserved accepted writes after server 500 with exactly one write. Alternate path separators are checked too. The independent loopback standard-library peer validates Basic credentials, DAV requests, actual bytes and mutation counts; it uses synthetic accounts and does not constitute real-server acceptance.

The complete default Rust suite remains 84 passing tests; strict Clippy, formatting and release build passed. Shared generic DAV Basic/Digest/Token and account authorization regressions passed on both hosts. The probe is integrated into the platform suite. Nextcloud versions/native sharing/encrypted metadata batches, Seafile file I/O and aggregate tasks 3.5/3.6/3.7 remain outstanding; this remains a preview.


## Seafile basic files and credential encryption

On the same Linux host, account/repository tokens support metadata/pages/root stat, creation, same-directory rename/move, deletion and streams, with UUID/account/server/library/read-only binding. Directory JSON is limited to 8 MiB/500000 entries. Copy/delete-empty return pinned 500; cross-directory move returns pinned 400. Advanced cloud features remain open.

API calls carry Bearer; file transfers carry no account Authorization. Initial URLs require the same hostname, no userinfo/fragment or HTTPS downgrade, while allowing a separate file-service port. Downloads allow six requests within the initial transfer origin, validate cycles/lengths and stream 64 KiB. Multipart uploads require known size and browser EOF before the suffix, then verify one matching filename/size. Rust additionally rejects early success without observed EOF. Uncertain writes are never replayed or deleted.

Shared pinned JVM/Rust checks passed both tokens/read-only, 300 entries, Unicode/quotes/trailing spaces, operations/conflicts, redirects/cycles/escape rejection, 2 MiB + 4 bytes, ownership/cancellation, invalid sizes/names and retained accepted writes after 500/wrong metadata with exactly one write. Rust's early-success check passed. UTF-16 callbackId limits are checked with 64/65 emoji; malformed references cannot reach deletion. Synthetic peers are not real-server acceptance.

Earlier previews only restricted filesystem permissions; pinned desktop FileAesGcmSecretVault prompted correction. Account state now uses locked aes-gcm 0.11.1 with zeroize. The storage-accounts.json path retains an FSAC-v1 envelope: five-byte magic/version, OS-random 12-byte nonce, AES-256-GCM ciphertext and 16-byte tag, with magic as AAD. The OS-random 32-byte master key lives in storage-account-key.bin; Unix modes are 0700/0600 and key persistence precedes conversion. Keep the co-located key with backups; no hardware protection is claimed.

Valid plaintext state from this project's previews upgrades atomically in place, retaining schema 1 without reading JVM state. Lost keys, corruption/truncation or authentication failures preserve files and fail closed without replacement/reset. Tests cover fresh nonces, no disk plaintext tokens, restore, tampering/truncation/wrong/missing keys and preserved preview credentials. Owned plaintext buffers/keys/credentials are zeroed, not every OS/library copy. Other platform ACLs remain unverified.

All 87 Rust defaults, strict Clippy, formatting and release build passed; shared Nextcloud/account/WebDAV regressions passed. License inventory refreshed to 369 packages. Seafile is in the platform suite. Existing pinned legal text covers third-party storage, Runtime processing and encrypted local credentials; no new recipient/production-retention claim or fixed Web legal resource was introduced. Pro, advanced storage, file-content encryption and complete platform/browser acceptance remain open; tasks 3.5/3.6/3.7 stay unchecked.


## Nextcloud history and native sharing

On the same Linux host/directory with fixed upstream/Pro/Web unchanged. Advanced routes reuse session resources, download channels, accounts and HTTP. Ordinary unsupported providers retain empty capabilities and pinned errors; version reads fail lazily through their transfer. The protected upload-owner UUID is atomic and stable across connections/restarts. Empty-record load/delete validate Runtime, connection and endpoint shape; real resumable save/query/recovery still require the outstanding backend implementation.

Nextcloud probes distinguish 401/403/404/405/501. Versions bind stable file IDs and configured account/connection/root. The existing Seafile download loop is shared for 64 KiB streaming, same-origin redirects and exact lengths. Restore requires confirmation, proves the revision, performs MOVE and checks its result without replay after failure. Shares validate file/role/recipient/revoking owner and connection. State conflicts return pinned 409, unsupported features 500.

Locked chrono-tz 0.10.4 supplies IANA rules absent from existing fixed-offset handling. OCS confirms the server zone; whole-day expiry cannot extend the requested deadline. Overlaps use the earlier instant and gaps the pre-transition offset, matching Kotlin. Validation failure/cancellation after a confirmed new grant ID triggers up to five seconds of revocation, tracked for orderly shutdown. Unknown creation identities never cause blind deletion. Unavailable peers/forced termination can still prevent cleanup.

The same advanced_conformance probes passed pinned ordinary JVM and Rust release: capability statuses, read-only/directories, unsupported resumable upload, versions/read/restore/duplicates, identity/binding rejection, exactly one uncertain restore write, roles/invitations, zone/deadlines, confirmation, compensation/unknown IDs, defaults and upload-owner isolation. The independent standard-library peer uses synthetic accounts, not a real server/browser acceptance environment. Rust also tests cancellation after a known grant, atomic protected-owner restore, and DST gaps/overlaps.

All 91 default Rust tests, formatting, strict Clippy and release build passed. Shared ordinary Nextcloud/account/Seafile and three DAV authentication regressions passed both runtimes. License inventory is now 372 packages. Aggregate 3.6 remains open for Seafile advanced features and Pro resumable backends; content encryption remains outstanding.

Cross-platform baseline e4c6a8b compiled all test targets on macOS arm64 (Mac.lan, /Users/webb/IdeaProjects/FolderSpanHeadlessRust) and Windows x64 (DESKTOP-2VFG8ON, C:\\Users\\Win10\\IdeaProjects\\FolderSpanProjects\\FolderSpanHeadlessRust), using Rust 1.88.0 and cargo test --locked --offline --all-targets --no-run with Cargo-verified vendor inputs. No Pro, credentials or original workspace caches were synchronized. Initial execution exposed APFS rejecting an invalid-UTF-8 fixture and Windows cancellation raising ConnectionAbortedError inside the peer. Fixture fixes await target reverification; behavior is not claimed passed. Windows handle-relative rename, the other three architecture targets, full JS/Wasm and performance remain outstanding.


## Seafile history, native sharing and cross-platform progress

Same Linux host with fixed upstream/Pro/Web unchanged and no new dependency. User-token capabilities use current library permission/endpoint probes; repository tokens retain empty advanced capabilities. History cursors are limited to 32 Ki UTF-16 units and bind logical file/history root. Commit and historical file IDs require 40 hex digits; pages hold at most 50 unique entries. Reads/restores prove revision/file ID/path/known size in the selected history. Pre-rename revisions remain readable but native restore is rejected as pinned. Restore requires confirmation and an extant commit, issues one revert and verifies the result.

Public links allow read-only download. Invitations require directories, reject duplicate recipients and expiry, and verify returned role/recipient. Both providers share bounded known-grant compensation and probe mapping. Unknown identities never cause blind deletion. Failed cleanup returns 409 with uncertainty; unavailable peers/forced termination can prevent revocation.

Shared seafile_advanced_conformance passed pinned JVM/Rust: capability statuses/token boundaries, paged pre-rename history, malformed/forged/out-of-root references, duplicate/oversized pages, confirmation/read-only/connection restore guards, exactly one uncertain revert, link roles/expiry/pages, invitations/duplicates, compensation failure and unknown identities. The independent standard-library model and separate credential-free file server do not establish real-service acceptance. All 93 default Rust tests, strict Clippy, formatting and release passed. Shared Nextcloud advanced, Seafile basic and Nextcloud/account/DAV regressions passed both hosts. Probe integrated; aggregate 3.6 remains open for Pro resumable contracts.

At 9d38108 on Mac.lan (/Users/webb/IdeaProjects/FolderSpanHeadlessRust), Rust 1.88 default tests passed 91 on arm64 and 91 with --target x86_64-apple-darwin via Rosetta; both release builds passed. Commands used offline/locked inputs and one test/build thread. Temporary fixtures canonicalize the system /var alias without relaxing production nofollow. APFS's invalid-UTF-8 rejection is checked before iteration.

At efd6bae on DESKTOP-2VFG8ON in its Rust checkout, Rust 1.88/MSVC passed 90 default tests and strict Clippy; x64 release with -C target-feature=+crt-static passed. Windows 10 rejected directory-relative Win32 rename with error 87; NtSetInformationFile/FileRenameInformation now retains destination handles and atomic no-replacement. File/directory/cross-directory/conflict/private-ancestor/junction regressions pass. Pending kernel I/O retains buffers until observed completion and is never replayed. ARM64 standard/MSVC components exist; ring additionally requires Clang, now being installed. Windows arm64 execution was explicitly user-waived on 2026-11-17; cross-build/package remain required.

Linux arm64 snapshot 9d38108 passed 92 defaults and release after Rust 1.88/GCC cross-build and QEMU 11.1.3 user-mode execution in rootless Podman. Tool image: 05c51c0b125691ef1f734b3bcaf7166c7df0dcd446b2fdda5f72c1f53641e419. Limits: 4 CPUs/8 GiB, loopback-only network and task snapshot/vendor/output mounts. QEMU -L shadows / with its sysroot, breaking directory-handle-relative paths; a container-local ARM64 loader link and guest LD_LIBRARY_PATH resolved it without skipping file tests. This is emulation evidence, not ARM64 hardware. Platform snapshots precede Seafile advanced changes and need final-source reverification.


## Official OAuth broker contract and six-target build progress (2026-11-17)

Implemented on the same Linux main development host and Rust checkout. Ordinary builds accept no runtime broker configuration. Pro builds install a validated HTTPS/exact-loopback broker from build-time FOLDERSPAN_STORAGE_BROKER_URL, corresponding to the pinned public installBroker hook. No original Pro source, real credential or production broker configuration is copied.

PKCE uses a cryptographically random 32-byte verifier and SHA-256 challenge. Start/poll/cancel preserve broker-origin authorization URLs, expiry, accepted permissions and actual scopes; only account metadata crosses the management API. Reauthorization preserves provider/account/server identity. Failed grants are revoked within a bound, using forgetOnly for Google rollback. Session close/cancel/expiry/capacity rejection release tickets and slots. Per-account refresh serialization applies the 60-second threshold; 401 persists a reauthorization requirement and retires unlock generations. Successful refresh preserves the generation, and generation comparison prevents concurrent removal/reauthorization from being overwritten. Removal persists deletion before remote revocation, preserving deletion on remote failure.

Commands:
- python3 tools/oauth_parity.py --java-home /home/webb/.jdks/corretto-17.0.20.1
- cargo test --locked --all-targets: 98 passed; five new OAuth tests also rechecked separately.
- cargo clippy --locked --all-targets -- -D warnings
- FOLDERSPAN_STORAGE_BROKER_URL=https://broker.example.test cargo clippy --locked --all-targets --features pro -- -D warnings
- Formatting, five Python artifact tests, strict OpenSpec validation and diff checks passed.

The same oauth_conformance.py passed pinned JVM and Rust Pro test builds: PKCE, permission elevation, metadata isolation, reauthorization identity, known-grant compensation, session-owned handles, cancellation/denial/32-slot capacity and local removal after failed revocation. A separate Java launcher invokes the JVM's public hook without changing pinned source. The runner rebuilds the default ordinary binary in its finally block, excluding the loopback test broker from the default distribution. Evidence: .cache/shared-oauth-final.log; test-oauth-all.log, test-oauth-final.log, clippy-oauth-final.log and clippy-oauth-pro.log. All services/accounts are loopback models; production brokers, real cloud accounts and browser OAuth are unverified. Task 3.5 is complete; Google Drive/Dropbox file I/O, resume, content encryption and full Web acceptance remain tracked in 3.6/3.7/4.3.

Platform snapshot 9adf8b7 separately passed 92 defaults on each Mac.lan arm64 and x64/Rosetta target in /Users/webb/IdeaProjects/FolderSpanHeadlessRust, and 91 x64 defaults on DESKTOP-2VFG8ON in its Rust checkout. The same Windows commit successfully built aarch64-pc-windows-msvc release with MSVC x64_arm64, LLVM Clang 19.1.5 and static CRT in 8m13s (18,235,904 bytes); its execution is user-waived. Combined with earlier Linux/macOS/Windows-x64 releases, all six targets have successful build evidence at different snapshots. This is not final-source acceptance; new OAuth code needs platform reverification.

Shared Nextcloud/accounts/three-mode WebDAV regressions also passed pinned JVM and default Rust release (.cache/shared-cloud-regression-oauth.log). SHA-256 checks confirm all 3096 pinned upstream files remain unchanged.


## Google Drive/Dropbox file I/O and protected resume (2026-11-17)

Implemented on the same Linux main host and Rust checkout; ordinary builds still reject official authorization before network I/O. Reuses existing no-proxy/no-automatic-retry HTTP transport, exact-length streaming and credential storage without new Cargo dependencies. Google stable IDs/parent chains, Dropbox IDs/case-insensitive namespace, selected ancestors, ambiguous names, immutable roots and regular-file guards follow pinned source. Operations preserve Unicode/trailing spaces and selected identity independently of display paths.

Google resumable PUT uses 256 KiB alignment and Range confirmation. Dropbox uses start/append_v2 confirmed offsets and a separate finish. Failed final responses preserve UNCERTAIN and permit queries without automatic write replay; Dropbox closed remains uncertain. Cancellation locally bans the session secret, as pinned. Only Dropbox retries idempotent reads with 250/500 ms backoff before any data delivery. Google metadata adds no such retry. CDN redirects strip original-origin credentials; unrelated domains are rejected. Management data chunks are at most 64 KiB.

Session secrets enter existing AES-256-GCM protected state and never management/task references. Records bind task, Runtime owner, connection, endpoints, source version, backend account/root, length and confirmed offset; loading queries the backend before returning a new handle. Failed persistence preserves memory, with restart tests. Upload resource close waits for its writer; session ownership and wrong-kind-before-offset behavior are checked. StorageReference output now preserves pinned default fields and rejects undeclared input fields.

Shared command: python3 tools/cloud_parity.py --java-home /home/webb/.jdks/corretto-17.0.20.1. All four pinned JVM/Rust × GoogleDrive/Dropbox combinations passed basic I/O, stable ID/root/ancestor guards, duplicate names, literal Unicode/trailing spaces, rename/move, resumable offsets, protected-record binding/reconnection, uncertain-commit queries, cancellation and bounded read retries. The external Kotlin test bridge invokes unchanged public providers/models with transport injection; original Pro source and endpoint validation are untouched. Rust's bridge is test-only, ignored by default, and requires an explicit test environment flag. Evidence: .cache/shared-cloud-provider-final.log.

A separate Rust socket-disconnect-after-final-write regression verifies exactly one final write and queryable state for both backends (.cache/test-cloud-fixed.log). Full defaults, ordinary/Pro strict Clippy, formatting and release passed. Shared Nextcloud/Seafile advanced regressions and Nextcloud/accounts/WebDAV regressions passed in .cache/shared-nextcloud-advanced-cloud-regression.log, shared-seafile-advanced-cloud-regression.log and shared-storage-cloud-final.log. Ordinary-edition gating precedes missing-account validation and has a regression test.

These synthetic contracts do not establish real-service, browser, full permission-combination or final-platform acceptance. Official versions/native sharing remain unconnected, so aggregate 3.6 remains open. Content encryption remains outstanding; encrypted credentials/upload records are separate. New code needs final-platform reverification.

Process-exit/restart recovery also passed all four combinations using isolated JVM Preferences and a Rust private directory (.cache/shared-cloud-provider-restart.log). Rust defaults passed 109 tests; the separately invoked, ignored-by-default bridge is excluded from that count.


## Official cloud history and native sharing (2026-11-17)

Implemented Google Drive/Dropbox history and native sharing on the same Linux host/checkout using existing providers, protected uploads, bounded streaming and sharing compensation without new Cargo dependencies. Revision pages bind account/connection/root and stable file identity. Google requires keepForever for reads; confirmed restoration retains the revision and checks MD5. Dropbox restores through a selected-ID upload conditional on current rev, then verifies identity, size and available content_hash. Two 64 KiB channel slots feed the existing bounded upload stream without whole-file staging. Version download redirects follow pinned policy.

Native sharing preserves Google reader/commenter/writer, inherited/owner non-revocation, invitation-expiry/folder-role rules and public URLs. Dropbox preserves viewer/editor, link/member pagination, permission probes, email/account/group selectors and exact revocation. Creation requires confirmation and rejects duplicate recipients. Bounded compensation applies only to identified new permissions/links or an unambiguous successful invitation; unknown/existing identities are not blindly revoked. Post-delete queries report a conflict if disappearance cannot be established. Simple Unicode case matching follows pinned recipient behavior without folding multi-character names together.

tools/cloud_parity.py passed all four pinned JVM/Rust × provider combinations: pages/revision bindings, retention/confirmation/directory differences, scope rejection, restored bytes/checksums, shares/invitations/duplicates, owner/connection/role guards, compensation for incorrect new grants, existing/unknown identity preservation, failed cleanup and still-visible deletion conflicts, plus basic I/O/resume/process restart. Evidence: .cache/shared-cloud-sharing-initial.log. Default history/sharing/Unicode-recipient regressions, full defaults, ordinary/Pro strict Clippy and release passed (test-cloud-advanced-all.log, clippy-cloud-advanced.log, clippy-cloud-advanced-pro.log, build-cloud-advanced.log).

Task 3.6 implementation and controlled contract validation are complete. Real services and full browser/platform flows remain in overall acceptance. Content encryption is outstanding; 3.7 remains open.

## 2026-11-17 Content format primitives

Implemented on fedora Linux x64 at /home/webb/FolderSpanProjects/FolderSpanHeadlessRust; aggregate task 3.7 remains open. FSPANENC v1 uses bounded 1 MiB frames, authenticating scope, wrapped file key, frame order/length, terminal record and EOF. Decryption writes only an owner-private temporary file and atomically replaces its sibling destination after full authentication and cancellation checks. Corruption, truncation, reordering, trailing bytes, source errors and cancellation preserve the previous target and remove temporary files.

FSPANKEY v1, FSPANCAT v2 classification-anchor recovery and FSPANVLT v1 password-location envelopes retain PBKDF2-SHA256 600000 iterations, AES-256-GCM, HMAC domains, exact sizes and UTF-16 password lengths. Existing locked ring/tempfile packages are reused without version upgrades. Production license inventory is now 373 packages. A shared private-permission entry point covers temporary/state files; its Windows implementation installs a protected current-user SID DACL, pending actual Windows reverification.

python3 tools/content_crypto_parity.py --java-home /home/webb/.jdks/corretto-17.0.20.1 passed all four formats in both JVM/Rust directions plus pinned independent Node v1/v2 vectors. An external JVM bridge calls the unmodified pinned core-jvm.jar; the Rust bridge is test-only, ignored by default and explicitly environment-gated. Checks include empty, exact-block and multiblock files, Unicode/emoji/NUL passwords and failure without publication. Evidence: .cache/shared-content-crypto-initial.log.

All 117 default Rust tests passed, plus the added private-path type/permission regression. Formatting, strict Clippy, Python compilation and diff checks passed; logs are test-content-crypto-all.log, test-private-permissions.log and clippy-content-crypto-final.log under .cache. Password-location discovery/initialization, authenticated history, logical views, Web routes, stage ownership and uncertain-write recovery remain unconnected. The current Web contract uses location passwords and keeps recovery-file Web operations unavailable; legacy recovery support here is for format interoperability.

## 2026-11-17 Windows private ACL and authenticated publication

On DESKTOP-2VFG8ON at C:\Users\Win10\IdeaProjects\FolderSpanProjects\FolderSpanHeadlessRust, tested 4c7fd14 plus this src/private_windows.rs fix. An independent native probe covered ten access-mask/protection combinations: SetSecurityInfo returned error 5 with WRITE_DAC alone (including FILE_READ_ATTRIBUTES), while READ_CONTROL made it succeed. The implementation now requests WRITE_DAC | READ_CONTROL | FILE_READ_ATTRIBUTES, retaining reparse/no-follow checks and contextual failure diagnostics.

cargo test --offline --locked --lib config::tests passed 2 tests; content_crypto:: passed 5, with the bridge ignored by default. Strict all-target Clippy passed. tools/check_windows_content_acl.ps1 exercised actual encryption/decryption and atomic replacement using that test binary: expected plaintext and a protected, non-inheriting DACL with exactly one current-user FullControl Allow rule. Synthetic files were removed. Logs: .cache/windows-private-permissions-final.log, windows-content-crypto-final.log and windows-crypto-clippy.log. This proves this Windows x64 format/permission stage, not remaining-platform or full Web acceptance.

## 2026-11-17 Password-location authenticated commits and history

FSPANCMT v1 now bounds JSON to 64 KiB and verifies domain-derived HMAC-SHA256, version/total length, UTF-8, schema and vault UUID. Unknown formats retain UnsupportedFormat; other damaged records return DamagedLocation. Directory bindings reuse validated/defaulted network references and reject nested content references or local ancestor paths. Ciphertext object scope binds vaultId/objectId.

Replay is bounded to 100000 records and validates a parent-revision DAG. Listing order and timestamps choose no winner: concurrent heads remain Conflict, deletion consumes only observed parents, and an explicit merge must reference each branch. Duplicate operations, cross-entry/missing parents, cycles, name collisions and live children of deleted parents fail closed. Directory renames retain child identity/hierarchy. Validated history exposes only read accessors.

The same tools/content_crypto_parity.py now additionally checks cross-runtime commit decoding, authenticated invalid fields, input-order independence, concurrency/merge/deletion, rename/hierarchy corruption and boundary validation against pinned JVM/Rust. Evidence: .cache/shared-content-history-initial.log. Five dedicated history tests and all 123 default Rust tests passed, plus strict Clippy. Network password-location discovery/initialization, logical views, Web and private-stage identity/recovery remain unconnected; task 3.7 remains open.

## 2026-11-17 Independently protected content-key state

Content settings reuse authenticated storage-accounts.json encryption and the existing persist-before-memory atomic transaction; no plaintext key store is added. The already locked zeroize package now enables serde so content-setting/key-record strings are wiped when replaced, removed or dropped. No dependency versions changed; production licenses remain 373 packages.

PasswordKeys separates persisted key identity from memory-only unlocks. A location cannot replace a different key. Unlocks are scoped to content context, location and authorization owner/generation; a new unlock retires that owner's older generations, while lock/close wipe memory grants. Restart preserves hasKey without restoring unlocked. Account mutations retain independent content settings; actual account-generation binding will be connected in the upcoming Web/host context.

Two dedicated regressions cover restart, context/authorization isolation, key replacement rejection, locking and persistence-failure atomicity. All 125 default cargo test --locked checks passed, plus strict default and pro Clippy (the latter uses synthetic broker.example.test build configuration). Logs: .cache/test-content-keys-all.log, clippy-content-keys.log and clippy-content-keys-pro.log. Password-location Web flows and overall acceptance remain in progress; this does not complete task 3.7.


## 2026-11-17 Password locations and private content tasks

Linux primary host fedora, same directory, this phase after base 4098214. Pinned upstream/Pro and ordinary Web artifacts are unchanged. Content commands use the existing WebSocket dispatcher. Passwords require actual TLS, or an explicit loopback Host plus the actual loopback peer; forwarded headers grant no trust. Legacy recovery-file Web operations still return Unavailable.

Connected discovery, initialization, unlock/lock, authorization generations, read-only checks, logical listing/metadata, directory creation, stable-reference rename, ordinary-file classification and logical deletion. Initialization persists independent AES-protected recovery material before writes and reconciles the original descriptor/root after failure. Authenticated history retains concurrent heads and rejects collisions, tampering and rollback. Logical deletion retains immutable objects/commits. Authentication does not conceal filenames. The pinned generic DAV provider reports directory dates as -1 and rejects binding those existing directories; the same rejection is preserved without clamping dates.

Stages bind persisted taskReference/UI-task mappings, content context, file identity and their immediate task directory. Ranges remain limited to 1 MiB; cipher sources are read-only. Replacements require stage-complete. Consumed sources cannot be read again, while deletion is repeatable. Publication uses a no-follow parent-directory handle and atomically replaces the target only after complete authentication in a private file; corruption preserves the previous target. Detached blocking work retains a lease so close and subsequent operations wait until file handles finish.

Uploads persist a cipher spool; begin persists target/commit intent; record persists publicationStarted before remote IO. Re-unlocking reconciles original object digests and operation IDs; completed uploads return uploaded/committed without replaying writes. Source changes, missing published objects and uncertain commits preserve recovery evidence. Cleanup rejects pending records and known uncertain tasks.

Validation:
- tools/content_location_parity.py calls the pinned JVM's real handler/session and Rust production handler with synthetic DAV data. Initialization/read-only/isolation/ranges/replacement/symlink checks and all four JVM/Rust upload/commit/list/decrypt combinations passed. It also covers stable-reference relocation, ordinary FSPANENC-prefix classification, backing-directory bindings, post-delete concurrent data, corruption preserving old targets, restart unlock, uncertain-publication reconciliation and rollback rejection. Log: .cache/shared-content-routes-final.log.
- cargo test --locked --all-targets: 127 passed, 6 specialized checks ignored by default and excluded from the pass count. Log: .cache/test-content-routes-final.log. Cancellation/cleanup ordering has .cache/test-content-cancellation.log.
- tests/runtime.rs uses actual same-port HTTP/HTTPS and WebSocket transport to check private IO/metadata, consumed sources, repeat deletion, direct HTTP rejection, unknown commands and missing upload results. Log: .cache/test-content-websocket-runtime-final.log.
- Strict ordinary/pro Clippy (synthetic broker.example.test), formatting, git diff --check, five Python tool regressions and Python compilation passed. Logs: .cache/clippy-content-routes-final.log and clippy-content-routes-pro.log.

Task 3.7 remains open: legacy cloud-classification guards still need direct-provider-read verification; current guards reject discovered existing manifests. SFTP/SMB aggregate items, final platform validation, JS/Wasm browser flows and fair performance measurements remain pending. Real accounts, production brokers and ignored specialized checks are not implied to pass.


## 2026-11-17 Legacy classification guards and platform revalidation

Dropbox/Nextcloud guards now read .folderspan-content.json directly beneath the selected provider root instead of relying on listing permissions or hidden entries. Dropbox validates the native root, missing-path error, revision and bounded read retries. Nextcloud validates the configured root, Basic credentials and strong ETag. Bounded response reads are consolidated in the storage HTTP layer without changing JSON behavior. Existing classification still requires recovery material; no empty catalog is initialized and ordinary data is not classified by guessed ciphertext prefixes.

Two dedicated tests cover missing/present/empty bodies, invalid revisions/weak ETags, permission errors, declared-length and chunked overflow; Dropbox also covers bounded read retries. All four tools/cloud_parity.py JVM/Rust × GoogleDrive/Dropbox combinations passed, including the added direct-read Dropbox matrix (.cache/shared-cloud-manifest.log). All 129 default tests passed with 6 ignored specialties; strict ordinary/pro Clippy passed (.cache/test-legacy-manifest-all.log, clippy-legacy-manifest.log, clippy-legacy-manifest-pro.log). The real WebSocket integration additionally checks private-stage atomic publication over an existing target and Unix mode 0600 (.cache/test-content-atomic-runtime.log). Task 3.7 completes implementation and controlled contracts; final platform/browser acceptance remains in 4.2/4.3.

Platform evidence uses distinct source revisions: Windows DESKTOP-2VFG8ON passed 125 defaults with 5 ignored at 470dcbc; the cancellation fixture and strict Clippy passed at 9f39fda. macOS Mac.lan/M4 passed 126 defaults with 5 ignored on both arm64 and x64/Rosetta at 9f39fda. The earlier Mac fixture was correctly rejected by no-follow for the /var alias; 9f39fda canonicalizes only the fixture's temporary root. Repositories are C:\Users\Win10\IdeaProjects\FolderSpanProjects\FolderSpanHeadlessRust and /Users/webb/IdeaProjects/FolderSpanHeadlessRust. Commands use cargo test --offline --locked --all-targets (explicit Mac targets, one job, no incremental/debug info). These results do not cover the subsequent new guards or final unified revision.


## 2026-11-17 SFTP v3–v6 negotiation and packets

The pinned JVM's Apache SSHD 2.19.0 uses CURRENT selection starting at v6. The existing bounded Rust v3 codec now negotiates and decodes v3/v4/v5/v6: versioned attributes, mandatory file types, 64-bit/subsecond times, bounded ACL/extensions, v4 attribute requests/default types, v5/v6 OPEN access/disposition and RENAME flags, and v6 NAME/DATA end indicators. Unsupported versions, reserved flags, truncation/oversize, mismatched response IDs and unknown path types still fail; component-by-component no-follow checks remain.

tools/sftp_version_parity.py forces each version on the same real Apache server and runs both fixed production JVM/Rust providers. All eight combinations passed Unicode/hidden metadata and dates, empty directories, symlink rejection, trailing spaces, copy/rename/delete and 2 MiB uploads/downloads (.cache/shared-sftp-versions-final.log). It reuses provider IO and compilation from the existing content test bridge, with no production test switch. AuthorityException maps to 403 as in the real WebUiRequestHandler.

The original four v3 integration tests and five codec vectors passed, covering rich/64-bit/subsecond attributes, ACL/extensions, every-byte truncation, non-guessed types, versions and end indicators. All 131 defaults passed with 6 ignored specialties; strict default/pro Clippy passed. Logs: .cache/test-sftp-v3-after-version-negotiation.log, test-sftp-version-vectors.log, test-sftp-versions-all.log, clippy-sftp-versions.log, clippy-sftp-versions-pro.log. Host-certificate negotiation/validation/pinning remains in progress; task 3.4 stays open.


## 2026-11-17 SFTP host certificates and network implementation completion

SFTP now explicitly negotiates the pinned JVM's preferred ECDSA/Ed25519/RSA SHA-2 host certificate algorithms through the already locked russh/ssh-key dependencies. Certificates require host purpose, a valid time interval, a valid signature, a nonempty matching principal and no unknown critical options. Certificate principal matching is case sensitive; ordinary known_hosts retains ASCII case-insensitive patterns, hashes, port scoping and negation. Pins compare complete certificates; a raw host key or CA key does not replace an exact certificate pin. Unpinned keys still require the existing browser fingerprint approval. Revoked public keys remain rejected.

tools/sftp_certificate_parity.py uses synthetic keys and a temporary loopback OpenSSH peer advertising certificate algorithms only. All 18 pinned JVM/Rust comparisons passed across nine cases: valid pin, changed certificate, raw-key pin, CA-key pin, wrong principal, expiry, empty principal, unknown critical option and tampered signature. Rejected cases contained no Accepted publickey server event. Each pair of host bridges closes before its SSH peer is terminated; system SSH configuration is untouched. Evidence: .cache/shared-sftp-certificates-final.log. After consolidating the bridge setup, all eight real Apache v3–v6 comparisons passed again in .cache/shared-sftp-versions-after-certificates.log.

Default cargo test --locked --all-targets passed 131 tests, with 8 specialized tests ignored by default. Strict Clippy passed for both ordinary and Pro builds, the latter using FOLDERSPAN_STORAGE_BROKER_URL=https://broker.example.test. Logs: .cache/test-sftp-certificates-all.log, clippy-sftp-certificates.log and clippy-sftp-certificates-pro.log. New tests/jvm_lock_portable.rs runs production InstanceLock and a real Java FileChannel in child processes, checking exclusion and release in both directions on a Unicode/space-containing path. It passed on Linux and, as a copied fixture on macOS source 9f39fda, on arm64 and x64/Rosetta. Logs: .cache/test-jvm-lock-portable.log, macos-9f39fda-arm64-jvm-lock.log and macos-9f39fda-x64-jvm-lock.log. Mac results cover the unchanged lock module at that snapshot, not this entire revision.

Task 3.4 now completes the network host implementation and recorded controlled comparisons. Required-encryption SMB shares preserve the measured 500 rejection on both the pinned JVM and Rust; this is not a claim of encrypted-share IO support. DFS referrals are not followed automatically. The plan is at 19/23. Final consistent-source six-target artifacts, JS/Wasm browser flows, fair measurements and the complete matrix remain tracked in 4.2–4.5; distributions remain development previews.


## 2026-11-17 Six-target artifacts, Wasm and host measurements

Runtime source is consistently 968245de21a694baf4b65ab0edd87ec8531d6616; pinned ordinary/Pro source remains unchanged. Linux fedora x64 passed 131 default tests with 8 specialized tests ignored. A rootless bookworm ARM64 toolchain/QEMU 11.1.3 run passed the same 131/8 and built release successfully. Its source is .cache/arm64-968245d/source; the reused target directory still carries the older snapshot name. Evidence is .cache/linux-arm64-968245d-job.log and exit code 0. QEMU is not physical ARM hardware.

On macOS Mac.lan/M4 at /Users/webb/IdeaProjects/FolderSpanHeadlessRust, both arm64 and x64/Rosetta passed 130 default tests with 7 ignored, both JVM/Rust lock checks, release builds and actual --help launches. Windows DESKTOP-2VFG8ON at C:\Users\Win10\IdeaProjects\FolderSpanProjects\FolderSpanHeadlessRust passed 129 default tests with 7 ignored, the bidirectional lock check and x64 release launch. Both Windows release targets built; dumpbin found no dynamic C runtime dependency in either. Windows arm64 execution remains explicitly waived by the user. Evidence is in each device's .cache logs containing 968245d and tests, jvm-lock, release or release-smoke.

All six portable archives are under the main Linux machine's dist/968245d/: tar.gz on Linux/macOS, zip on Windows. Each includes the pinned 73-file JS tree, licenses, independent-state instructions and internal/external SHA-256. Every archived file, Web inventory, lock/license manifest and outer checksum was read and verified; archive-verification.json records the results. Production license package counts are Linux x64/arm64 373/371, macOS arm64/x64 370/372 and Windows x64/arm64 384/383. The pageant 0.2.2 crate omits its workspace license; the existing override mechanism now supplies the Apache-2.0 text/provenance from a3766cca2223f851df786e88f823ea08dabfbdea, retaining crate/VCS/text hash checks. Standard ZIP timestamp clamping handles pre-1980 license files without changing content or hashes. A complete packaging regression covers this case; all 7 Python tool tests passed.

Pinned ordinary Wasm built with --no-daemon and includeProMain=false in 7m48s. An external init script only disables webpack minimization; pinned source is untouched. The external .cache/web-ui-wasm-860e821f tree passed per-file verification. Its SHA-256 11b31c1b53aa69703122957b665b2d2a5bd5cece4c73410113ab4edccef8fd1a is recorded in upstream.lock.json; default packages still carry JS. Browser acceptance remains tracked in 4.3.

Raw same-machine measurements are in linux-x64-comparison.json, produced by tools/benchmark_hosts.py after this task's builds finished. Five alternating samples per host use the same JS, private fresh/existing state, loopback HTTP, 1 MiB ranges and a warm-cache 128 MiB source. Idle RSS follows authenticated WSS; transfer RSS is observed every 10 ms. JVM uses its pinned production AppImage, bundled trimmed JDK17 runtime and default heap settings; full JDK size is not substituted for the actual distribution. Medians, JVM/Rust: fresh-state startup 1.910s/0.118s; existing-state startup 1.742s/0.0067s; idle RSS 220.0/16.3 MiB; observed transfer RSS 358.8/18.4 MiB; reads 201.1/810.0 MiB/s. The measured archives with identical JS are about 179.2/24.3 MiB. Readiness polling is 5 ms and throughput varies across samples. These warm-cache local range reads do not establish public-network, all-protocol or real-cloud performance.

Tasks 4.2 and 4.4 are complete for this stage, bringing the plan to 21/23. Complete JS/Wasm browser flows and final matrix 4.3/4.5 remain unfinished; the product stays a development preview.

## Final controlled acceptance — 2026-11-18

Runtime source is consistently `945e039e44703fa38afc956e9408c1c29a0c12e5`. Subsequent commits contain acceptance tools/documentation/records only. Pinned ordinary/Pro sources remain unchanged; all 3096 original inventory files were individually rehashed. See [platform-acceptance.json](platform-acceptance.json).

- Linux fedora, `/home/webb/FolderSpanProjects/FolderSpanHeadlessRust`: Rust 1.88; `cargo test --locked --all-targets` passed 132 with 8 default ignores. Ordinary and Pro strict Clippy (the latter with `FOLDERSPAN_STORAGE_BROKER_URL=https://broker.example.test`), formatting and release passed.
- Same host, rootless Podman bookworm/ARM64 with QEMU 11.1.3: identical-commit offline locked suite passed 132/8 and release succeeded. Source is `.cache/arm64-945e039/source`; reused target path still contains 9d38108. Job exit 0, container removed. Both Linux binaries require at most GLIBC_2.34.
- Mac.lan, `/Users/webb/IdeaProjects/FolderSpanHeadlessRust`: `cargo test --offline --locked --all-targets --target <target>` passed 131/7 each for arm64 and x64/Rosetta, using the existing vendor and one compiler job. Both releases and actual --help execution passed; two-way JVM lock checks passed once per architecture. Job result `.cache/macos-945e039-result.txt` is 0.
- DESKTOP-2VFG8ON, `C:\Users\Win10\IdeaProjects\FolderSpanProjects\FolderSpanHeadlessRust`: `cargo test --offline --locked --all-targets` passed 130/7 and the explicit JVM lock test passed. x64/arm64 locked releases use `-C target-feature=+crt-static`; dumpbin confirms no dynamic CRT dependency. Actual x64 --help passed; `.cache/windows-945e039-result.txt` is 0. ARM64 execution remains explicitly waived.

Browser acceptance used Chrome for Testing 157.0.8103.38 on the Linux development host and isolated agent-browser sessions, with no real user device/account. Pinned JS (73 files) and Wasm (69 files) were reverified. [browser-acceptance.json](browser-acceptance.json) records actual steps; the [Wasm device screenshot](screenshot-wasm-device.png) shows the real UI:

- Both Web variants completed login/onboarding/local listing and Unicode directory creation/rename/deletion, checked against actual disk state; JS additionally created an empty file.
- Both variants clicked the synthetic Nextcloud authorization page in the browser, connected to a restricted root, listed/created/deleted directories and removed authorization. The peer confirmed two successful revocations and no failures.
- JS sharing covered automatic download/manual approval/rejection; Wasm covered download. All 8 MiB content matched. MCP covered anonymous 401, readonly tools/reads, disabled-token 401 and stopping. JS additionally checked split 8 MiB reads and write permission refusal.
- JS/Wasm each copied 8 MiB both ways with pinned JVM; SHA-256 is `7d212b9c884f5c77896de960ae17cc341cda43b14d6a971f34ca29ebd4badf7f`. Same-machine peers used separate 12040/16040/16060 ports and 127.0.0.2. Re-add a restarted peer to the device list before notification approval.

Wasm revealed a real race: a fast native receive completed before the explicit start arrived, after Rust removed pending OPEN. Correct data was reported failed. The regression deterministically failed before the fix with unknown pending stream and passed afterward. Terminal handling now retains one start acknowledgement, rejects duplicate/reset acknowledgements and bounds pending entries. All 18 device/listener tests passed. Both Wasm copy directions were rerun against the fix, with successful UI completion and byte equality.

`tools/compression_parity.py` cross-decodes NONE/Zstd between the actual two hosts, covering empty/65537-byte/multi-chunk data. `tools/archive_parity.py` invokes production device listeners, TLS/framing and native SendArchive/ReceiveArchive: all four JVM/Rust direction × NONE/Zstd combinations passed Unicode directories/files, empty files and committed-byte checks. Logs: `.cache/shared-compression-final.log`, `.cache/shared-archive-final.log`. Rust self-round-trips are not substituted for JVM interop.

A fixed-Web directory download invokes showSaveFilePicker; headless Chrome cancelled that picker, so that UI download variant was not completed. Native archive results are verified separately above. Replacing a running backend once produced a Wasm error page, recovered with the existing Restart app action. Pinned Web was not modified to bypass either behavior. Production cloud accounts/brokers, all server/NAS/hardware combinations and GUI pickers remain untested.

Final performance was rerun with the 945e039 binary after task builds, browsers and test hosts stopped: five alternating samples each. Full method/raw samples are in [linux-x64-comparison.json](linux-x64-comparison.json). JVM is the pinned production AppImage with its trimmed JDK17 and default heap. Inputs: identical JS, warm 128 MiB file, 1 MiB loopback ranges, 5 ms readiness polling and observed RSS every 10 ms.

| Median | JVM | Rust |
| --- | --- | --- |
| Fresh-state startup | 1.963 s | 0.200 s |
| Existing-state startup | 1.762 s | 0.00645 s |
| Idle RSS | 236.9 MiB | 16.4 MiB |
| Observed transfer RSS | 369.8 MiB | 18.3 MiB |
| Warm-cache reads | 190.1 MiB/s | 1061.2 MiB/s |
| Stage archives with identical JS | 179.2 MiB | 24.3 MiB |

RSS is observational rather than an exact kernel peak; Rust throughput ranged roughly 696–1514 MiB/s. Do not extrapolate to public networks/all protocols. Size comparison used the stage documentation package; final delivery sizes are in its separate manifest. Comparison processes exited normally. Owned browser sessions, synthetic accounts/files, credentials and listeners were cleaned. No public remote, push or release tag was created.

All six final portable packages were individually verified: every internal SHA256SUMS entry, external digest, native-binary provenance, pinned JS inventory, Cargo.lock and target license bundle matched. License package counts: Linux x64/arm64 373/371, macOS arm64/x64 370/372, Windows x64/arm64 384/383. Packages contain no Java runtime, Pro sources, credentials, dependency caches or prior state. Delivery also includes matching external Wasm, build-manifest.json, archive-verification.json and SHA256SUMS. The task list is complete at 23/23 including the explicit waiver; no public release was performed.

## Nextcloud encrypted history batches (2026-11-18)

The pinned Kotlin Runtime (`860e821f`) and Rust used the same synthetic Nextcloud DAV peer on the Linux development host. Each encrypted-history request can fetch up to 32 descriptors, root records, or commit records. The client reads files individually when the server explicitly lacks batch support or returns a non-TAR media type. Permission failures and invalid archives stop the operation. The client checks names, sizes, USTAR checksums, and regular-file types before authenticating every encrypted record.

`tools/nextcloud_metadata_conformance.py` verified that 33 metadata files use two batch requests and no individual GETs. Both hosts passed fallback and rejected permission failures, missing or duplicate members, out-of-scope paths, links, truncation, invalid header checksums, oversized archives, and altered ciphertext. A subsequent valid read produced the original listing, and the peer data remained intact. The existing `tools/content_location_parity.py` passed all four JVM/Rust combinations for encrypted interoperability, restart unlock, and rollback detection.

A separate Rust release run against an isolated Nextcloud 34.0.5 instance (SQLite, loopback only) passed browser authorization, encrypted directory writes, unlock after Runtime restart, and account revocation. The Nextcloud HTTP access log confirmed two successful DAV TAR requests and no per-file GETs for the final read of 33 metadata files.

In an isolated X11 session on the same host, headed Chrome used the GTK save picker to save a directory with Chinese names from the pinned JVM peer to a ZIP in Wasm. The check verified both member names, the empty file, and exact file content. The pinned Web artifact was unchanged.

The updated portable archive was verified on Linux x64. The previous six-target acceptance results apply to `945e039`. Production cloud accounts and brokers remain untested.

## Local file compatibility fixes (2026-11-18)

On the Linux development host (x86_64), `tools/local_file_conformance.py` passed on pinned Kotlin `860e821f` and the Rust `71b50a1` release binary. It covered extensions and extensionless files, owner and group names, unknown directory sizes, modification times for regular files, read-only files and directories, missing ancestors, directory writability, directory count parameters, and file range parameters. Timestamp updates reject symbolic links. Windows uses file attribute permissions for timestamps and resolves the owner's SID. Recursive directory creation returns success for an existing regular file and preserves its permissions.

The pinned JS Web fixture contained a `.JPG` sample and a text sample. The Image filter counted one entry and displayed only the image sample when selected. The isolated browser and Runtime were stopped afterward.

On Linux x64, `cargo test --offline --locked --all-targets` passed 133 tests with 8 ignored by default. Strict Clippy for both editions, the release build, and the shared Nextcloud batch regression passed. On the M4 Mac, `cargo test --offline --locked --target <target> --test files_mutations` passed two tests each on native arm64 and Rosetta x64. On Windows 10 x64, all three file tests passed with MSVC and test debug info disabled. The updated Linux x64 portable archive requires GLIBC symbols through 2.34. The six-target acceptance table records the earlier `945e039` results.

## JVM Headless synchronization

Standard and Pro JS and Wasm artifacts were built locally on Fedora x86_64 from Git archives of FolderSpan `ab581881` and Pro `7f43417`. Gradle used JDK 17, `--no-daemon`, `--no-configuration-cache`, and an external initialization script that disabled webpack minification. All 3129 upstream files and 257 Pro files matched the archives after building. All four Web artifacts passed checksum verification and JVM `:app:headlessRuntime:test` passed one test.

Rust follows JVM in removing the old direct-invite version declaration and adding the Pro gateway declaration, signed WSS relay and resource cleanup. A synthetic local peer covered text in both directions, frame limits, cross-session handle rejection and cancellation of pending reads on close. Management tests for both editions also checked their respective capability declarations and rejection of other gateways.

Standard Rust passed 135 tests under `cargo test --offline --locked --all-targets`, with eight ignored by default. Pro passed one test under `cargo test --offline --locked --features pro --test runtime`. All eight Python tests and strict OpenSpec validation passed. Clippy on Rust 1.94 passed with the existing `collapsible_if` and `manual_is_multiple_of` findings suppressed. Standard and Pro JS and Wasm each signed in from Chromium, opened the management WebSocket and requested the file roots. The matching Linux x64 release binaries passed the HTTP/WSS v1 probes with all four artifacts.

Official room entry and cross-network transfer were not tested with a production account. The six-target acceptance results refer to the earlier baseline.


## Switching hosts while signed in

Built standard and Pro JS/Wasm locally on Fedora Linux x86_64 from Git archives of FolderSpan `4a65f1e7` and Pro `7f43417`. All four Web artifacts passed checksum verification, and the source hashes for all 148 host route and selector records matched the previous baseline. The preview builds used JDK 17, one Gradle worker, in-process Kotlin compilation, and disabled webpack minification.

Ran `scripts/verify_webui_browser.cjs` against two isolated native FolderSpanHeadless hosts for each standard Web target. JS and Wasm each switched from signed-in A to B in one reload. Before signing in to B, the old A token returned HTTP 401 at A's protected endpoint. File operations, per-host browser state isolation, offline recovery, and session cleanup also passed. The same assertion caught the old JS build switching back to A.
