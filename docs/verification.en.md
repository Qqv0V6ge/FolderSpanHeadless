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
