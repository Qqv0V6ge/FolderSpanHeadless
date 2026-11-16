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


## HTTP、监听及设备阶段（2026-11-16）

本阶段仍在上述 Linux 目录执行，格式检查、严格 Clippy 和 locked 全目标测试通过：42 项测试通过，JDK 锁专项默认忽略。新增 4 项出站 HTTP、16 项监听/设备集成测试及帧、FSAR、资源生命周期和进度合并单元测试。全部使用临时状态和本机模拟对端，未使用生产账号。

覆盖有界 2 MiB HTTP 往返、长度/头校验、重定向禁用、显式证书捕获/固定、会话隔离和释放唤醒；监听覆盖 HTTP/HTTPS 同端口、MCP loopback/正文上限、设备 ALPN/审批端口、私有文件/符号链接、40 次审批中断和端口复用。

设备覆盖小端帧、64 KiB 负载、256 流、信用耗尽/恢复、取消返还信用、控制帧、Ping/Pong、重置和关闭。直接传输覆盖自动 OPEN、暂停/继续、等待 TRAILER、新目标失败清理、已有目标保留部分写入证据、NONE/Zstd FSAR v2、目录/空文件/Unicode、逐项审批、路径逃逸拒绝、部分提交、失败归档后续帧排空及中继。校验了固定 FSAR 字节样例；尚未完成 JVM 双向归档互通，不将 Rust 往返当成跨语言验收。不确定写入不自动重放。

新增 prost 处理上游 Protobuf 字段，无 Java/protoc 运行时。独立仓库非浅克隆、无发布 tag 或远端，开发版本保持 0.1.0；管理协议 v1、FSAR v2 和身份持久化版本不变。网络/云盘/内容加密及整体验收仍未完成。


## 共用平台协议套件

tools/platform_conformance.py 已分别在固定 JVM headless 和修复后的 Rust release 上执行通过。覆盖 16 个反向审批的乱序关联、已知长度响应结束确认、32 个阻塞管理请求的取消/429 与容量恢复、64 个会话资源槽位、管理断连后的临时文件与监听器清理、UDP 事件溢出关闭会话、超限二进制包拒绝，以及 65 秒无管理心跳后的租约失效。JVM 使用固定普通版源码构建，JDK 17；两个进程的用户目录/偏好设置/数据目录均隔离。Rust 进程退出码为 0，测试临时状态已删除。

同一 HTTP/WSS 基础套件也在两个宿主执行通过。固定源码再次逐文件验证，3096 个文件未变。新回归修正已知长度响应可能在浏览器 POST 结束命令前释放句柄的时序；完整 Rust 回归现为 43 项通过（JDK 锁另行通过）。

这仍不等于网络盘、云盘、内容加密或全平台业务通过；这些项目保留待实现/验收状态。


## HTTP 目录阶段

HTTP 目录的固定解析向量和 3 项网络集成测试通过；完整 Rust 回归为 47 项通过，严格 Clippy 通过。测试覆盖根 URL 和名称编码、即时安全子项筛选、128 项分页、元数据、只读写操作拒绝、会话隔离、2 MiB 下载、独立传输所有权、同源内重定向、跨源/根外/循环重定向拒绝、长度变化、非 HTML 响应及取消唤醒。

共用平台套件新增 HTTP 目录真实对端测试，已在固定普通版 JVM 和 Rust release 分别通过。监听器对超限请求的 413 状态/正文、禁止的 GET 正文和 chunked 上传也在两个宿主对照通过；请求头阶段就应拒绝时，套件不继续发送大正文。跨来源暴露设备反馈时间头由 HTTP 集成测试验证。

使用 agent-browser 在独立临时状态中验证固定 JS Web 的登录、软件引导、宿主目录列表、中文文件创建和重命名，并核对磁盘结果；[截图](screenshot-files.png)。尚未完成删除、全部分享/MCP/设备/网盘/授权或 Wasm 的浏览器闭环，因此 4.3 保持未完成。浏览器会话、两个验证宿主和私有临时状态均已清理。未修改固定 Web 制品。

网络盘总项仍未完成：当前只接通 HTTP 目录，其余协议不能使用成功占位或只支持 NFS v3 的库代替。
