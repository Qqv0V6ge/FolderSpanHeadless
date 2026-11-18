# Capability and acceptance matrix

This matrix covers the host contracts of pinned ordinary upstream `860e821f` and Pro `84aefe76`. Implementation, controlled protocol comparisons and the six JS/Wasm browser flow categories are complete; Windows arm64 execution is explicitly waived by the user. Delivery remains a 0.1.0 portable preview, without a public remote or release tag. These results do not establish compatibility with every production account, server product or hardware combination.

See [routes.json](../compatibility/routes.json) for source locations/hashes, [verification.en.md](verification.en.md) for commands/devices/evidence, and [browser-acceptance.json](browser-acceptance.json) for browser results.

| Capability | Result | Evidence and pinned behavior |
| --- | --- | --- |
| Independent Cargo/OpenSpec, ordinary/Pro pins, external Web | Passed | No Pro sources distributed; 3096 original files unchanged; individual JS/Wasm hashes pinned |
| HTTP/HTTPS, WS/WSS, CLI, management v1 | Passed | Same port, default 12043, defaults/version errors, header/body bounds and offline key reset; v4 documentation differences retained |
| Host/Origin/CORS, explicit tokens, ownership | Passed | Origin/duplicate-header rejection, session-scoped handles and private-path guards |
| Requests, approvals, cancellation, expiry, disconnect, exit | Passed | Shared concurrent approval/capacity/resource/event/lease/cleanup checks; uncertain writes are never automatically replayed |
| Local files, metadata, directories, permissions, ranges | Passed | Unicode/trailing spaces, 5 GiB ranges, conflicts, symlink/reparse/private-ancestor guards; directory handles on Unix and atomic no-replace NT rename on Windows; dedicated coverage for extension filters, file ownership, and timestamps on directories and read-only files |
| NONE/Zstd and bounded temporary streams | Passed | Bidirectional JVM/Rust cross-decoding of empty/boundary/multi-chunk data; truncation/trailing-data regression tests |
| RSA/TLS identity and signatures | Passed | Persistence, ALPN, fingerprints, valid/invalid signatures and platform suites |
| Direct-invite host capability v1 | Shared JVM and Rust contract passed | The authenticated session returns the public certificate and version. The extracted RSA key matches the host identity. Pinned connections negotiate `folderspan/1` and reject the wrong fingerprint. Handles are scoped to the session. Logging out or closing the management connection releases handshake sockets, including dials waiting for a TLS reply. Wasm shows an upgrade prompt when connected to the older host. |
| JVM/Rust instance exclusion | Passed with waiver | Two-way system locks/release on Linux x64, macOS arm64/x64 and Windows x64; Windows arm64 not executed |
| FTP/FTPS | Shared contracts passed | Active/passive, six encodings, Unix/DOS LIST, paging/streams/copy/move/cancel; pinned JVM validity/hostname policy retained without adding CA-chain rejection |
| SFTP v3–v6 | Shared and real protocol servers passed | Eight Apache SSHD and eighteen OpenSSH certificate combinations; approvals, known_hosts, credentials, lstat and host-certificate validation |
| SMB 2/3 | Samba/JVM comparison passed | Five dialects, signatures, copy/move/metadata/streams/reparse guards; enforced encryption rejected by both pinned hosts, DFS referrals not followed |
| HTTP directory | Shared contracts passed | Origin/root boundaries, HTML/Unicode/paging, readonly streams and redirect credential protection |
| WebDAV | Shared contracts passed | Basic/Digest/Token/custom headers, XML, COPY/MOVE, streaming, cancellation and uncertain results |
| S3 | Shared contracts passed | SigV4/session tokens, paging/markers, bounded ranges/multipart streams, copy-before-delete and cancellation |
| NFS v3/v4.0 | Ganesha/JVM comparison passed | Native RPC/XDR/AUTH_SYS, paging, short writes/COMMIT/verifiers, renewal/cancellation/normal CLOSE; sync=false and unsupported dedicated copy/empty-directory operations retained; no Kerberos or power-loss durability claim |
| Nextcloud/Seafile authorization | Shared contracts passed | Identity, protected credentials, refresh/revoke/cancel/expiry/capacity; real synthetic Nextcloud approval page, connection, root listing, directory changes and revocation in JS/Wasm |
| Nextcloud files and advanced operations | Shared contracts passed | Account/instance/root/IDs, paging/WebDAV/history/sharing and direct reads for old classification guards; TAR batches and per-file fallback for encrypted history metadata; upstream trimming retained with mismatched-ID refusal |
| Seafile files and advanced operations | Shared contracts passed | Account/library tokens, paging/space names, file-service credential isolation, history/sharing; pinned unsupported copy/dedicated empty-directory removal/cross-directory moves retained |
| Google Drive/Dropbox and official Pro authorization | Shared synthetic contracts passed | PKCE/scopes/identity/refresh/revoke/files/resumable/history/sharing; ordinary build disabled, approved HTTPS broker fixed at Pro build time; no production broker/accounts used |
| Resumable uploads, history, native sharing | Four providers passed | Task/identity/connection/source-version binding, restart recovery, uncertain-commit queries, verification/evidence and compensation |
| Content encryption, password locations, logical views, private tasks | Shared contracts and format interop passed | Bidirectional FSPANENC/FSPANKEY/FSPANCAT/FSPANVLT/FSPANCMT, authenticated history, legacy guards, private staging, atomic authenticated publication and uncertainty recovery; passwords require HTTPS or actual local Runtime |
| UDP, device TLS/framing/direct transfers | Passed | Credit/stream limits, pause/heartbeat/cancel/terminal/cleanup; two-way 8 MiB equality with pinned JVM from JS/Wasm; late start after fast completion regression |
| FSAR v2 NONE/Zstd and relay | Passed | Four native JVM/Rust direction/codec combinations with Unicode directories/files and empty files; boundary/approval/partial/draining/relay regression coverage |
| Share/MCP/device listeners and outbound HTTP | Passed | Same-port HTTP/HTTPS, default loopback, reverse approvals, size/range/port rules, certificate capture/pinning; browser downloads, MCP permissions/revocation/stop |
| Six JS/Wasm browser flow categories | Passed | Login/onboarding/files/Nextcloud/devices/sharing/MCP/authorization revocation; headed Chrome also saved a JVM directory as a ZIP from Wasm and verified its bytes |
| Six target builds, behavior, portable packages | Passed with waiver | 945e039: Linux x64/arm64-QEMU 132 each, macOS arm64/x64-Rosetta 131 each, Windows x64 130; Windows arm64 cross-built only; per-target licenses/internal/external checksums verified |
| Fair performance comparison | Passed | Five alternating samples each on one host, identical JS, default JVM heap, warm 128 MiB ranges and observed RSS every 10 ms; raw comparison JSON, no public-network/provider extrapolation |

Execution limits: Linux arm64 uses QEMU, macOS x64 uses Rosetta, and Windows arm64 has no execution environment. Production cloud accounts/brokers, all server/NAS products and all hardware combinations were not tested. Replacing a running backend once produced a fixed-Web Wasm error page; its existing Restart app action recovered. Same-machine device peers need distinct shared ports and must be re-added before approval after restart.
