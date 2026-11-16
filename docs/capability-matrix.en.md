# Capability and acceptance status

This preview is not a complete JVM replacement. [routes.json](../compatibility/routes.json) records literal upstream routes/selectors, source lines, and SHA-256 values. Dynamic operations also require the acceptance work below.

| Capability | Status | Evidence / outstanding work |
| --- | --- | --- |
| Independent Cargo/OpenSpec and pinned source/Pro baseline | Implemented | upstream.lock.json; Pro source excluded |
| HTTP/HTTPS, WS/WSS, CLI, origin/authentication checks | Implemented foundations | Linux HTTP/WS integration and HTTP/WSS conformance probes |
| Binary v1 defaults and bounds | Implemented | Unit tests; shared HTTP/WSS/platform checks passed on pinned JVM and Rust; business-format interoperability remains separate |
| Sessions, resource ownership, callbacks, cancellation, expiry | Implemented foundations | Unit tests, capacity and disconnect checks; shared concurrent approvals, cancellation/capacity recovery, resource slots, event overflow, disconnect cleanup and lease expiry passed |
| Local files, metadata, pagination, range I/O, conflicts, path protection | Implemented on Linux | Unicode, symlink, private-ancestor, non-UTF-8 listing and sparse >4 GiB tests; other platforms outstanding |
| NONE/Zstd streaming | Implemented | Round trip, truncation and trailing data checks; JVM archive interchange outstanding |
| Persistent RSA/TLS identity | Implemented foundations | Identity/signature tests and device ALPN/pinning tests; full interoperability outstanding |
| JVM/Rust instance exclusion | Linux verified | Bidirectional FileChannel/native lock test and clean shutdown |
| HTTP directory | Implemented; Linux and pinned JVM shared checks passed | Origin/root boundaries, HTML/Unicode, 128-entry pages, read-only enforcement, bounded downloads/cancellation and credential-safe redirects |
| WebDAV | Implemented; Linux and pinned JVM shared checks passed | Basic/Digest/Token and custom headers, XML metadata, path encoding, streaming I/O, COPY/MOVE overwrite rules, upload lengths/backpressure cancellation and no uncertain-write replay |
| FTP/FTPS | Foundations implemented; Linux and pinned JVM shared checks passed | Active/passive, six encodings, Unix/DOS LIST, hidden/symlink metadata, pages, streams, server copy, move conflicts and cancellation; pinned validity/hostname policy without default CA-path rejection; other LIST dialects, real servers and resume outstanding |
| SFTP v3 | Foundations implemented; Linux and pinned JVM shared checks passed | Browser host-key approvals, password/private keys, explicit known_hosts, prefix lstat guards, bounded streams/codec, opaque handles/extensions; certificate trust entries, other SFTP versions and real services outstanding |
| SMB 2/3 | Base implementation; Linux/Samba and pinned JVM shared checks passed | Five signed dialects, literal names, metadata/pages, bounded streams, server copy, rename/recursive deletion, reparse guards and no uncertain-write replay; required-encryption shares rejected, no DFS following; Windows/NAS/IPv6 combinations outstanding |
| S3 | Base implementation; Linux and pinned JVM shared checks passed | SigV4/session tokens, pages/markers, bounded streams, multipart uploads, server copy, copy-before-delete and cancellation cleanup; real services, ranges/resume and other platforms outstanding |
| NFS v3 and v4.0 | Base implementation; Linux/Ganesha and pinned JVM shared checks passed | Native RPC/XDR, AUTH_SYS, pages/metadata, 64 KiB streams, normal CLOSE/renewal, short/unstable-write checks, cancellation and no uncertain-write replay; pinned sync=false and unsupported copy/delete-empty retained; portmapper tested over simulated TCP, live fixture uses explicit mountPort; other servers, Kerberos and power-loss durability outstanding |
| Cloud accounts | Nextcloud/Seafile authorization and basic file I/O passed shared pinned JVM checks; Pro flow outstanding | Private atomic encrypted state, metadata-only responses, login polling/revocation, reauthorization identity, library/read-only binding, cancellation/expiry/capacity; complete Web flows outstanding |
| Seafile file I/O | Base implementation; Linux and pinned JVM shared checks passed | Both token types, UUID/root binding, pages/literal spaces, credential-free file links, redirects, multipart, rename/delete/cancel and no uncertain-write replay; copy/delete-empty unsupported, cross-directory moves rejected as pinned; advanced features outstanding |
| Nextcloud file I/O | Base implementation; Linux and pinned JVM shared checks passed | Account/server/root binding, stable ID/parent/ancestor guards, HTTP dates/pages, DAV streams/copy/move, read-only/removal; shared versions/native-sharing checks passed; encrypted metadata batches outstanding; legacy name/path trimming retained, with extra ID checks on trimmed paths |
| Official authorization | Ordinary-edition Pro boundary preserved | Google Drive/Dropbox handles open with unavailable capabilities; authorization/I/O returns 409 before network I/O; no broker installed or Pro source distributed; Pro flow unverified |
| Resume, versions and native sharing | Not implemented | Include uncertain-write evidence and prohibit automatic replay |
| Content encryption | Not implemented | Passwords, names, private staging and bidirectional formats |
| UDP, device TLS/framing, direct files, FSAR v2 archives and relay | Implemented; Linux integration passed | ALPN/pinning/signatures, credit/stream limits, pause, terminal markers, incomplete-target cleanup, NONE/Zstd, entry approvals and partial results; JVM/real-device interoperability outstanding |
| Share/MCP/device listeners | Implemented; Linux integration passed | Shared HTTP/HTTPS port, body limits, loopback-only MCP, approval port, file ranges, 40 interrupted callbacks and port reuse; full Web flow outstanding |
| Outbound HTTP | Implemented; Linux integration passed | Bounded bodies, lengths/headers, no redirects or automatic retries, explicit capture/pinning, isolation and cancellation |
| Pinned JS Web | Built and sealed | Production Kotlin JS with webpack minimization disabled; source remained unchanged |
| Six-target checks and portable tooling | Configured | Linux x64 preview built; five other targets not built or behavior-tested |
| Real Web application flows / Wasm / comparative performance | Outstanding | JS login/list/create/rename passed; complete flows and Wasm outstanding; native measurements are one sample without JVM comparison |

Windows handle-relative rename is not implemented and fails explicitly. macOS behavior and capacity privacy branches have not been exercised on hardware. These limitations prevent a full compatibility claim.
