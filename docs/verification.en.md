# Stage verification record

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
