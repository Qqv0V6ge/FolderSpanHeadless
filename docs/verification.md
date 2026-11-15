# 阶段验证记录

本轮在 Linux 主力开发机 `fedora`、`/home/webb/FolderSpanProjects/FolderSpanHeadlessRust` 执行。宿主为 x86_64，Cargo/Rust 工具链为 1.88.0；单 Cargo 应用，运行时无需 Java。

固定源码来自上游 `860e821fabaf3504908da39275e65cfb09fe255d` 与对应 Pro `84aefe76310da28d92d0b0efe5bb102ff8639536`。外部 Web 使用普通版，未纳入 Pro 源码。构建后逐项复核原始归档中的 **3096 个文件**，内容均未变化。原客户端工作区未修改。

实际执行并通过：

- `cargo fmt --check`
- `cargo test --all-targets --locked`：本地文件、协议、会话、身份、压缩及 HTTP/WS 集成；JDK 专项默认忽略并单独执行。
- `cargo clippy --all-targets --locked -- -D warnings`
- `FOLDERSPAN_JAVA=/home/webb/.jdks/corretto-17.0.20.1/bin/java cargo test --test jvm_lock --locked -- --ignored`：JVM/Rust 双向互斥及正常退出。
- `python3 -m unittest discover -s tests -p test_tools.py`：制品缺失/篡改/额外文件和二进制架构拒绝。
- `python3 tools/smoke.py`：真实发布二进制的 HTTP/WSS 探针、证书指纹核对、原生文件读取和单样本测量。
- `openspec validate --all --strict`

Web 构建使用固定源代码的生产 Kotlin JS。生产 webpack 的压缩 worker 首次堆内存不足；增加堆后仍长时间执行，已停止该进程。最终使用已生成的生产 JS 和 webpack 5 的 `--no-optimization-minimize`，再运行：

```sh
./gradlew --no-daemon --max-workers=2 --no-configuration-cache -PincludeProMain=false \
  :app:webApp:jsBrowserDistribution -x :app:webApp:jsBrowserProductionWebpack
```

外部制品导入与逐文件校验由 `tools/web_artifact.py` 完成，树校验值记录于 `upstream.lock.json`。便携包包含原生程序、匹配 JS、校验清单、许可证与依赖声明，并明确标注 preview。

使用独立 agent-browser 会话实测配套 Web 登录页成功显示；[截图](screenshot-login.png)。未通过浏览器执行登录后的文件/网盘/设备/分享/MCP 业务闭环，不把协议探针等同于完整 UI 验收。

性能原始数据见 [linux-x64-metrics.json](linux-x64-metrics.json)。这是单次 Linux 本机暖缓存 16 MiB HTTP 范围读取，空闲 RSS 在未运行浏览器业务时采样，传输 RSS 为离散观测值。未做 JVM 同条件对照，不据此宣称性能收益。

未验证：其余五个目标、macOS/Windows 行为、Wasm Web、JVM 完整协议对照、跨语言 Zstd/内容加密格式及所有矩阵中待实现的协议。六目标工作流仅已配置，尚未在 CI 执行。后续源码和验证状态仍以任务表为准。
