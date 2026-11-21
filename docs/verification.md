# 阶段验证记录

本文按阶段保留历史记录。当前基线与复验范围见文末“已登录时切换宿主”及能力矩阵。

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

网络盘总项仍未完成：本阶段接通 HTTP 目录，其余协议不能使用成功占位或只支持 NFS v3 的库代替。

## WebDAV 与许可打包阶段

仍在 Linux 主开发机同一目录执行。新增 WebDAV 模块、网络上传通道、5 项 WebDAV 集成及路径/头/XML 单元回归；完整 Rust 测试 53 项通过，格式和严格 Clippy 通过。覆盖 Basic/Digest/Token、自定义认证覆盖、XML 目录与日期默认值、中文及非标准分隔符、COPY/rename 的 Overwrite:T 与 move 的 Overwrite:F、2 MiB 有界上传下载、传输独立所有权、长度错误、重定向拒绝、下载释放及上传背压取消。

tools/webdav_conformance.py 由共用平台套件调用，已在固定普通版 JVM 和 Rust release 分别通过三种认证、中文元数据/路径编码、目录与文件操作、COPY/MOVE、下载以及 Basic/Token 上传。实际观察两个宿主均将路径中的 & 保留，回归按此固定行为断言。Digest 上传另有 Rust 集成验证：先用只读 PROPFIND 获取挑战，写请求及服务器已接收后返回错误的请求均不自动重放。未将这一安全策略声称为 JVM 流式写重放的验收。

XML 响应上限 8 MiB、节点上限 200000，拒绝外部实体；Digest 流式认证协商 auth，不接受只有 auth-int 的挑战，非 ASCII 挑战安全失败。真实服务差异仍需后续覆盖，不据这些本机对端检查宣称网络盘总项完成。

修复许可打包缓存未校验当前依赖的问题：许可清单固定目标、Cargo.lock SHA-256 和每个许可文件的哈希；陈旧、篡改或额外文件均拒绝。selectors 0.41.0 上游包缺少独立许可文件，补入 Mozilla 原始 MPL 2.0 文本、原始源码声明及下载/版本链接。4 项 Python 制品工具回归通过。所有网络协议的许可包须随依赖变化重新收集，不能复用旧缓存。

## FTP/FTPS 阶段

仍在 Linux 主开发机 /home/webb/FolderSpanProjects/FolderSpanHeadlessRust 实施。新增 FTP/显式 FTPS、主动/被动模式、Auto/Utf8/Gb18030/ShiftJis/Cp949/Windows1251 六种路径编码，以及有界目录与传输。隐藏文件、符号链接标记、Unicode/尾部空白名称、128 项分页、创建/删除/仅删除空目录、SITE CPFR/CPTO、重命名、移动目标存在拒绝、2 MiB 读写、未知长度上传、取消、长度错误和不确定写入不重放均有回归。FTP 每个操作/传输持有独立连接，不复用失败连接。

完整 Rust 回归现为 60 项通过，严格 Clippy 和格式检查通过；5 项 Python 制品工具测试通过。FTP 对端使用独立 Python 标准库服务，FTPS 单元对端临时生成证书，整个测试无需生产账号。真实 FTP 服务和非 Unix/DOS LIST 方言仍待覆盖，不能据此勾选整个 3.4。

tools/ftp_conformance.py 的 ftp / ftps 已在固定普通版 JVM 和 Rust release 分别通过：两种连接模式、全部六种编码、目录元数据日期、符号链接、复制/移动/冲突、分页、2 MiB 往返、未知长度、409/500 错误分类、已接收后失败不重试及证书策略。共享 FTP/FTPS 探针已接入 tools/platform_conformance.py。FTPS 探针需要 Python SSL 和支持 x509 -not_before/-not_after 的 OpenSSL；本机实测为 OpenSSL 4.0.3。运行时不需要 Python/OpenSSL 命令。

固定 JVM 的 Commons Net 默认信任策略只检查所提供证书的有效期，客户端另外启用主机名检查，未执行 CA 路径校验。Rust 据此接受有效且匹配主机名的自签名证书；这个兼容策略仅用于 FTP/FTPS，没有放宽 WebDAV、HTTP 目录、普通出站 HTTP 或设备指纹检查。过期、尚未生效、错误 SAN/CN、无效 DER、中间证书过期及 TLS 1.2/1.3 错误握手签名有拒绝回归。CN 回退和通配符按固定行为保留。此处不应被描述为默认 PKI 认证。

共用对端调试时，直接使用 JDK 17 Commons Net 的最小复现与 Python FTP_TLS 对照确认了 Java 数据通道 TLS 结束方式的差异。对端在接收结束后容许该 EOF，并按已收到数据的长度/SHA-256 验证内容，然后返回 FTP 最终状态；不会因测试对端提前关闭控制连接而把传输误判为实现差异。临时 JVM/Rust 进程、证书、私钥和信任库均已清理。

异步上传现在保留最终响应的状态/错误类型，不再将所有失败压成通用 500；长度错误保留 409，服务器错误按原协议映射。StorageProvider.stat 按固定源码先拆分原始显示路径，避免提前裁剪尾部空白或分隔符造成别名。

新增依赖中三个发布包未携带工作区许可文本：suppaftp 12.2.1、asn1-rs-impl 0.2.0、lazy-regex-proc_macros 3.6.2。仓库保留对应 Cargo VCS 精确提交的原始 MIT 文本、来源声明和哈希；收集时核对版本目录、许可标识、提交与文件哈希，变更后拒绝复用覆盖。总体计划仍未完成。

## SFTP v3 阶段

仍在 Linux 主开发机相同目录实施。SFTP 使用 Russh 承担 SSH 密钥交换、握手签名和认证；通过浏览器 sftp-host-key 回调确认 SHA256 指纹，或按显式 known_hosts 的密钥、主机/端口、通配/否定模式和哈希校验。只使用表单提供的密码/私钥。每个操作/传输持有独立 TCP 所有权，关闭会中断套接字和审批回调；网络打开请求中的凭据正文与私钥临时值清零。

新增有界 SFTP v3 编解码：最大包 256 KiB，响应 ID/类型、属性掩码、字符串长度与包尾校验，读取 64 KiB、写入 32 KiB，目录总名称字节 8 MiB/条目 100000 上限。句柄和扩展值保持原始二进制；supported/supported2 按固定 Apache SSHD 的格式读取 copy-file 能力。没有将二进制值当 UTF-8 文本往返。russh-sftp 仅用于开发测试对端，运行时使用本仓库的编解码。固定字节向量包含 0xff/0x80、二进制属性/扩展、请求 ID、截断和超限包拒绝。

4 项 SFTP 集成和 4 项编解码/主机模式单元检查通过；完整 Rust 回归现为 68 项通过，严格 Clippy 通过。覆盖审批前不发送认证、允许/拒绝、40 次审批中断回收、密码/私钥、哈希 known_hosts、密钥变化拒绝、Unicode/尾部空白、目录分页、copy-file、移动冲突、逐级符号链接/特殊路径拒绝、2 MiB 往返、未知长度、父连接释放后的传输、下载取消及失败写入证据保留。

tools/sftp_conformance.py 使用独立的 examples/sftp_peer.rs 对端，已在固定普通版 JVM 与 Rust release 分别通过私钥/密码、审批、目录元数据/分页、复制/移动、路径保护、2 MiB 流式读写、传输所有权与不确定写入错误检查。运行前先 cargo build --example sftp_peer --locked；对端仅监听 loopback，密钥临时生成，授权测试文件写入私有临时目录，结束后清理。共用平台套件已接入该探针。

尚未声明完整 SFTP/全部网络盘兼容：当前为 v3；更高版本、SSH 证书 known_hosts 条目和真实服务器组合仍待覆盖。撤销或不支持的信任条目保持拒绝，不自动转为浏览器审批。SMB、S3、NFS v3/v4 及其余整体计划仍待完成。

新增依赖的缺失许可文本按固定版本补齐；覆盖资产还绑定 Cargo.lock 的发布归档 SHA-256、VCS 提示和 dirty 标记。russh-util 0.52.0 的 VCS 提示标为 dirty，归档校验值标识实际发布源码，不宣称其与该 Git 提示逐字相同；Apache-2.0 文本按包声明保留。5 项制品工具回归同时覆盖 dirty、归档与许可文本变化拒绝。

## S3 阶段

仍在 Linux 主开发机 fedora、/home/webb/FolderSpanProjects/FolderSpanHeadlessRust 实施。新增 S3 原生模块，复用已锁定的 reqwest、HMAC/SHA-256、chrono 和 XML 解析依赖，没有新增运行时库。实现 SigV4、显式 sessionToken、路径/虚拟主机桶寻址及端点基路径；路径按固定实现裁剪首尾空白，不声称支持保留 S3 对象名尾部空白。虚拟主机寻址目前有 URL/签名头单元检查，联网共用对端使用路径寻址。

实现目录标记层级、ListObjectsV2/continuation-token、128 项平台分页、元数据、创建/删除/仅空目录删除、CopyObject、rename/move。目录重命名先完成全部复制再删除源对象；复制中途失败保留源和已复制结果。移动拒绝重名及子孙路径。对象键由分段编码保留中文、空格、百分号、加号、&、#；错误游标映射 409，不完整列表/无效长度映射 400，服务拒绝映射 500。

单次 XML 最大 8 MiB/200000 节点，目录总名称 64 MiB、条目 500000、游标 64 KiB 且不可重复。递归写操作额外验证服务器返回的每个对象键仍在请求前缀内；越界或不安全键失败，不据不可信列表删除其他对象。没有自动重定向、代理或重试。

已知长度上传在 16 MiB 起使用 multipart，普通分片为 8 MiB，最多 10000 片。生产上传按最多 64 KiB 消费单槽通道，不分配整片缓存；只有浏览器发送结束并核对完整长度后才提交。复制检查 HTTP 200 中的 Error；分片完成还检查非空 ETag 和成功 XML，避免把 [S3 允许的 HTTP 200 内嵌错误](https://docs.aws.amazon.com/AmazonS3/latest/API/API_CompleteMultipartUpload.html) 误报为成功。后一个检查比固定 JVM 只判断完成状态码更严格，是明确保留的安全差异。

上传资源释放现在先触发取消，等待上传任务的有界清理；其他既有资源继续采用原中止策略。S3 取消/分片失败后最多等待 10 秒尝试 AbortMultipartUpload，只清理上传 ID，不删除或重放结果不确定的对象写入。若初始化响应丢失而拿不到上传 ID，无法主动取消该服务器端上传；真实部署的孤立分片回收仍需服务端规则。

1 项路径/XML/游标/寻址单元测试及 3 组集成测试通过；完整 Rust 回归为 72 项通过，JDK 专项默认忽略。集成包括 2 MiB 单次往返、16 MiB + 17 字节三片上传、父连接释放、分片失败、200 内嵌错误、提交已发生后失败、收到声明长度但未结束时取消、越界列表拒绝以及写入不重放。严格 Clippy、格式、5 项 Python 制品工具测试和 OpenSpec 严格验证通过。

tools/s3_conformance.py 接入共用平台套件，并分别在固定普通版 JVM 和 Rust release 通过。独立 Python 标准库对端验证实际请求的 SigV4/HMAC、令牌、Host/路径/查询规范化、300 项分页、目录标记、中文/特殊字符、复制/移动/冲突、复制完成后删除、2 MiB 下载与上传、三片 multipart 的字节/ETag/哈希及不确定写错误不重试。临时宿主和对端均已清理，没有使用生产账号，也未改动固定 Web。

S3 真实服务、范围/持久续传与高级存储功能尚未验收；SMB、NFS v3/v4.0 及其余计划继续待办，3.4 不勾选。Linux 包仍为 preview，不宣称可完整替代 JVM。

## SMB 阶段

仍在 Linux 主开发机 fedora、/home/webb/FolderSpanProjects/FolderSpanHeadlessRust 实施。采用精确锁定的 smb2 0.26.0，继续使用 Rust 1.88.0，没有修改系统默认工具链。通过 Connection/Session/Tree 和底层消息复用 NTLM、签名、请求关联、服务器复制与 TCP 生命周期；不使用高层的自动名称映射、DFS 转向或重连。用户名、密码、域和共享名均来自显式配置；网络打开正文及宿主持有的密码值会清零，运行时无需 Java、Samba、Podman 或系统挂载。

实现 SMB 2.0.2/2.1/3.0/3.0.2/3.1.1 签名认证、元数据/隐藏与重解析标记、128 项平台分页、创建/删除/仅删除空目录、重命名/移动、递归删除及 FSCTL 服务器端复制。每个操作/传输独立持有连接；父句柄释放不关闭已创建的传输。每级路径包括共享根都用 FILE_OPEN_REPARSE_POINT 查询属性，重解析点或非目录父节点返回 403；最终打开仍带该选项。源路径和目标路径都检查。移动预先检查目标冲突，不跟随 DFS。

读写最多 64 KiB，目录响应最多 64 KiB/轮、总量 8 MiB/100000 项，路径最多 256 级。验证目录记录偏移、UTF-16 长度/名称、大小、请求/响应命令、状态、结构和读写长度。创建/关闭/flush/set-info 采用实际响应确认；截断、无效偏移或异常长度失败。成功写入后关闭前 flush；取消会标记连接死亡并唤醒等待者。缺省配置仍可创建句柄，缺少共享名的实际操作按固定 JVM 返回 409。

真实对端为私有 rootless Podman Samba 4.22.11-Debian-4.22.11+dfsg-0+deb13u1，镜像由本仓库 tools/smb-test.Dockerfile 构建。只把 tools 作为构建上下文，未带入固定上游、Pro、凭据或 Web 制品。测试共享和账号临时创建，只向主机 loopback 发布端口；服务与临时目录均清理。实际就绪检查执行 SMB 协商，不能把端口代理接受 TCP 当成 Samba 已启动。服务需要的 /run/samba/ncalrpc 在容器内准备。

2 项原始名称/目录编解码及模拟连接测试通过，完整 Rust 回归 74 项通过，JDK 与 Samba 专项默认忽略。Samba 专项显式运行通过：五种签名方言分别覆盖 300 项目录、中文路径/日期、服务器复制及内容比对、文件/目录移动、递归删除、2 MiB 读写、未知长度上传、父连接释放、错误密码和实际符号链接拒绝。模拟对端额外证明重解析父目录触发 403 时不再打开叶子，以及连接关闭会唤醒未返回的请求；全部 CREATE 带 FILE_OPEN_REPARSE_POINT。

tools/smb_conformance.py 已接入平台共用套件，固定普通版 JVM 和 Rust release 分别完成同一 Samba 矩阵。SMB3.0、SMB3.1.1 的强制加密共享在两个宿主均返回 500，作为明确的拒绝用例记录，不能声称已实现此类共享的读写。五种签名模式则通过完整操作检查。未知/特殊 NAS、Windows 服务、IPv6、跨平台行为及高级存储仍待覆盖。

共用故障代理在服务端成功确认第一次 WRITE 后丢弃响应并断开 TCP；两端均返回失败，实际文件保留 abc，计数为 1 次 WRITE/1 次服务端成功确认，没有重放。固定 JVM 在该故障下实测约等待 60 秒，套件只对这条等待使用 75 秒读取窗口，并继续处理管理心跳；普通检查仍使用原窗口。不把超时前尚未结束误判为成功。

严格 Clippy、格式、5 项 Python 制品工具回归、OpenSpec 严格验证和 release 构建通过。生产许可清单重新收集为 369 个依赖包，保持 Cargo.lock/逐文件哈希核验。新依赖未要求新增许可覆盖。便携包仍为 Linux x64 preview，SMB 阶段不勾选总项 3.4；NFS v3/v4.0、云盘、存储高级功能、内容加密和整体发行验收继续待办。

复现 Linux Samba 专项：

```sh
podman build -t localhost/folderspan-headless-rust-smb-test:debian13 -f tools/smb-test.Dockerfile tools
cargo test --test networks_smb --locked -- --ignored --nocapture
# FOLDERSPAN_SMB_TEST_PROTOCOL 可选 SMB2_02/SMB2_10/SMB3_00/SMB3_02/SMB3_11；
# FOLDERSPAN_SMB_TEST_ENCRYPT=1 验证强制加密共享的失败行为。
```


## NFS v3/v4.0 阶段

仍在 Linux 主开发机 fedora、/home/webb/FolderSpanProjects/FolderSpanHeadlessRust 实施。按固定源码移植 TCP ONC RPC、严格 XDR、AUTH_SYS、NFSv3 MOUNT/GETPORT 及 NFSv4.0 COMPOUND/客户端身份/OPEN/确认/委派归还/续租/CLOSE；没有新增 Cargo 依赖，也不依赖系统挂载或外部 NFS 程序。每个操作/传输独立连接。RPC 校验事务 ID、认证/接受状态，最多 128 个片段/8 MiB；取消或不完整响应直接关闭连接，禁止自动重连或重放。端口映射的真实 TCP 单元对端核验 100005/v3/TCP 查询，以及零/越界端口拒绝；真实 Ganesha 对照显式指定 mountPort，未占用主机 111 端口。

保留版本默认 4、exportPath=/、uid/gid=0、最多 16 组的配置与原路径语义。名称不裁剪合法尾部空白，逐级拒绝符号链接和非目录父节点；NFS 状态错误按固定 JVM 返回 500，路径/类型/冲突返回 409。目录返回创建日期 0、真实修改日期、大小与符号链接标记，并按 128 项分批。保留 sync=false；源未实现的 copy 和 delete-empty-directory 返回 500，目录 delete 仅执行 RMDIR，不冒充递归删除。

传输以 64 KiB 为限，上传要求已知长度，短写只继续未确认的后缀，浏览器结束时才检查总量。请求 FILE_SYNC；若服务端报告不稳定写入，记录 verifier，结束时 COMMIT 并核对，变化时返回失败而不重新上传。NFSv4 每 15 秒续租，结束或取消后给 CLOSE 最多 5 秒清理机会；OPEN 确认丢失时无法获得状态句柄，不伪称完成远端清理。

真实对端是 rootless Podman 中的 Ganesha 6.5-5 / FSAL_MEM，镜像 cbf3e9222276d08c40179fd795c3e0e836fdd38462f4b8552613240aac9209ac。私有临时导出、loopback 随机端口、AUTH_SYS 测试身份，结束清理容器和状态。服务端测试数据由独立 Python RPC 客户端写入并读回；本次单文件实测为 1 MiB + 4/17 字节，受测试 MEM Inode_Size=1114112 约束，不将它描述为宿主文件大小上限。此内存服务不代表断电耐久性验收。

tests/networks_nfs.rs 显式专项已通过 v3 与 v4.0，覆盖 300 项分页、中文/尾部空白、日期、链接拒绝、创建/重命名/移动/冲突、非空目录失败、读写、父句柄释放、取消、未知长度拒绝与下载长度变化。tools/nfs_conformance.py 已接入共用平台套件，固定普通版 JVM 和 Rust release 均通过相同业务、稳定写降级、COMMIT verifier 错误、两次 WRITE verifier 变化、首次成功写确认丢失等检查。代理确认实际字节留存且 WRITE 没有重放；两端均观察到续租与正常 CLOSE。取消后，固定 JVM 在该测试中未观察到成功 CLOSE，Rust 额外严格检查已完成 CLOSE；部分写入内容均保留。该观察不等价于断言 JVM 源码没有 finally 清理。

严格 Clippy、格式和完整 Rust 回归通过，JDK/Samba/Ganesha 专项默认忽略；默认端口发现另有 TCP 模拟测试。Python 制品回归、OpenSpec 严格验证与 release 构建结果见阶段日志。源固定 Web/Pro 未改动。NFS 不据此勾选聚合项 3.4；SFTP 版本/证书条目、云盘、高级存储、内容加密与整体跨平台验收继续待办。

复现 Ganesha 专项：

```sh
podman build -t localhost/folderspan-headless-rust-nfs-test:debian13 -f tools/nfs-test.Dockerfile tools
cargo test --test networks_nfs --locked -- --ignored --nocapture
```


## 云盘账号授权阶段

仍在 Linux 主开发机相同目录实施。新增 storage/accounts、start/poll/cancel、seafile、libraries、remove 平台接口与进程级账号库；Nextcloud Login Flow v2 与 Seafile 账号/资料库令牌使用已有 HTTP 客户端，不新增 Cargo 依赖。普通版 Google Drive/Dropbox 官方授权在发送请求前返回 409，保留 Pro 安装 broker 的边界，没有把 Pro 源码、生产端点或凭据带入分发。云盘文件操作和 Pro 完整授权仍待完成，不勾选 3.5。

账号库位于独立 data-dir/storage-accounts.json，格式版本 1，原子替换；Unix 目录 0700/文件 0600。读取拒绝符号链接、超限、损坏或不支持的格式，不默默清空旧账号。库上限 32 MiB；网络授权 JSON 上限 1 MiB，资料库列表 8 MiB/500000 项。接口仅返回账号元数据；访问令牌、应用密码、轮询令牌均不返回浏览器。密码/令牌所持有的值与序列化缓存清零，不声明底层 HTTP 库和操作系统中的所有副本均可清零。跨平台权限另行验收。

Nextcloud 配置规范化，登录/轮询 URL 限同源且位于配置实例路径下，不自动跟随重定向或重试写入。授权最多 32 个，20 分钟过期，句柄绑定管理会话；取消、过期、成功或资源拒收释放槽位。取得应用密码后先请求 OCS 用户身份，再安装账号；失败或请求中断限时 3 秒尝试撤销，取消不会安装账号。清理任务被跟踪，正常退出先等待管理操作停止，再等待已启动的有界撤销。远端不可用或进程被强制结束时不能保证撤销成功。

重新授权必须保持 provider、providerAccountId 和规范化 server；Seafile 资料库令牌还绑定实际 repo_id，只读权限来自服务端。安装/重授权和移除更新授权代次，给后续内容解锁失效提供依据；存储失败不改内存快照。移除 Nextcloud 账号先持久删除本地凭据再撤销；远端拒绝时保留本地删除结果并按固定 JVM 返回 409，不把失败当成凭据仍有效。

4 项 Rust 授权/私有存储回归通过，覆盖持久化恢复、权限、身份/资料库隔离、写入失败原子性、过期、管理请求取消与应用密码回收。完整 Rust 默认回归为 84 项通过，严格 Clippy 与格式检查通过。tools/storage_conformance.py 使用仅 loopback 的独立标准库对端，两端共用套件在固定普通版 JVM 和 Rust release 通过：元数据无秘密、跨会话/失效句柄、身份变化拒绝、重新授权 ID 保留、错误实例 URL/重定向/超限/无效 JSON、撤销失败、资料库/只读状态及 32 授权容量和回收。未知句柄按固定源为 400，已知但类型错误为 409。对端账号全部是合成测试值，不访问真实账号；临时进程与状态均清理。

共用探针已接入 tools/platform_conformance.py；固定 Web 与 Pro 未改动。总体仍为开发预览，内容加密、高级存储、云盘文件操作、跨平台与整体浏览器验收继续执行。


## Nextcloud 基础文件阶段

Linux 主开发机相同目录，复用已有 WebDAV 读写/复制/移动实现，没有新增依赖。网盘句柄引用进程账号库，每次操作读取当前账号，校验 provider、实例、只读状态和配置根；父句柄释放不关闭已创建的传输，移除账号后旧句柄的能力立即失效，新操作不能继续使用旧凭据。普通版 Google Drive/Dropbox 现按固定源允许创建句柄，能力为 read/write/delete/rename=false、sync=true，实际访问和上传返回 409，没有伪造可用功能。

Nextcloud 列表请求 fileid/permissions 和实际 HTTP 修改日期；只从 200 propstat 中选择稳定十进制文件 ID。stat、目录、读写与变更校验指定 ID，父目录/祖先引用也验证其路径范围及身份。XML 上限沿用 8 MiB/200000 节点、目录 100000 项，拒绝 DTD/实体和缺失/无效 ID。一般 WebDAV 与 Nextcloud 的 isSymbolicLinkKnown 现均保持固定源码的 false，避免将没有返回的链接信息标为已确认。

固定 WebDAV 会裁剪路径与显示名称首尾空白，Nextcloud 的列表解析和基础传输保留这个行为，不宣称其尾部空白名称完整可往返。Rust 在携带稳定 ID 的基础读写/复制/移动实际采用裁剪路径时，再验证裁剪路径的 ID；不符返回 400，不能操作另一个同名文件。这项检查比固定源码更严格；专用 Rust 探针用两个 ID 不同的 space/space空白 文件确认错误不会读出数据或写入。stat 使用原始 Nextcloud 路径，不依赖被裁剪的显示名称。

tools/nextcloud_conformance.py 在固定普通版 JVM 与 Rust release 均通过：账号/实例/根、正常能力、300 项分页、中文/特殊字符、创建/重命名/复制/移动/删除及冲突、不支持的空目录专用删除、HTTP 日期/稳定 ID、父/祖先错误拒绝、2 MiB + 4 字节往返、传输所有权、取消、只读、账号移除、无效 ID/DTD，以及服务器接收后返回 500 时保留内容且只写一次。路径分隔符配置也作相同检查。独立标准库对端只监听 loopback，实际检查 Basic 凭据、DAV 请求、字节和变更计数，账号均为合成数据；未据此声称真实 Nextcloud 服务器已验收。

完整 Rust 默认回归仍为 84 项通过；严格 Clippy、格式、release 构建通过。通用 WebDAV 的 Basic/Digest/Token 与账号授权共用回归也在固定 JVM/Rust 通过。探针接入平台套件。Nextcloud 历史版本、原生分享、加密元数据批量读取、Seafile 文件操作及整体 3.5/3.6/3.7 继续待办，仍不宣称完整 JVM 替代能力。


## Seafile 基础文件与凭据加密阶段

同一 Linux 主开发机和目录。Seafile 账号/资料库令牌接入元数据、分页、根 stat、创建、同目录重命名/移动、删除和流式传输，验证 UUID/账号/服务器/资料库及只读状态。目录 JSON 上限 8 MiB/500000 项；复制、专用空目录删除为 500，跨目录移动为 400，均沿用固定源。普通云盘的高级功能未据此宣称完成。

API 使用 Bearer，文件服务不带账号 Authorization。首次传输链接限同主机、无 userinfo/fragment、无 HTTPS 降级，允许独立文件服务端口；下载最多六次请求，只在初始传输源内重定向并验证循环/长度，以 64 KiB 回传。上传已知长度，multipart 后缀等浏览器 EOF 后才发送，再检查唯一文件的名称/大小。Rust 额外观察实际 EOF，拒绝服务端提前成功，不重放或删除不确定结果。

独立 API/文件服务对端在固定普通版 JVM/Rust release 均通过：两种令牌、只读、300 项、中文/引号/尾部空白、CRUD/冲突、重定向/循环/越界、2 MiB + 4 字节、父句柄释放、取消、未知长度、非法/重复名，以及已接收后 500/错误元数据时一次写入和内容保留。Rust 提前成功拒绝也通过。callbackId 按 UTF-16 计数，64/65 emoji 边界两端验证；引用字段类型错误在删除前拒绝。对端是合成模型，非真实 Seafile 验收。

隐私核对发现早期 Rust 预览只有文件权限保护，而固定桌面使用 FileAesGcmSecretVault，现已补齐账号库认证加密。复用已锁定 aes-gcm 0.11.1 并启用 zeroize；storage-accounts.json 路径保留，内容为 FSAC v1 信封（5 字节魔数/版本、12 字节 OS 随机 nonce、AES-256-GCM 密文及 16 字节标签，魔数为 AAD）。独立 32 字节 OS 随机主密钥保存在 storage-account-key.bin，Unix 目录 0700/文件 0600，先持久化主密钥再改写账号库。主密钥与密文同处私有目录，备份须一起保管，不提供硬件保护。

仅原地原子升级本项目有效的明文预览格式，schema 仍为 1，不读 JVM 状态。缺钥、损坏、截断或认证失败保留原文件并停止，不重置或另造密钥。新增回归验证随机 nonce、磁盘无令牌明文、正常恢复、篡改/截断/错钥/缺钥与无损升级；明文缓存、主密钥和应用持有的凭据值清零，不保证全部系统/HTTP 库副本均清零。其他平台 ACL 仍待实机验收。

默认 Rust 87 项通过，严格 Clippy、格式、release 构建通过；两端 Nextcloud/授权/WebDAV 回归通过；许可证按新 Cargo.lock 重新收集为 369 包。Seafile 探针已接入平台套件。固定协议已有第三方网盘、所选 Runtime 处理操作/凭据及本机凭据加密说明，本轮不新增接收方或生产留存承诺，不修改固定 Web 法律资源。Pro、存储高级功能、文件内容加密及六平台/浏览器验收继续待办，3.5/3.6/3.7 不勾选。


## Nextcloud 历史版本与原生分享阶段

Linux 主开发机 fedora，同一工作目录，固定上游/Pro/Web 未改动。高级存储路由复用现有会话资源、下载通道、账号服务与 HTTP 客户端。普通不支持高级功能的提供者保持空能力及固定错误语义，版本下载仍惰性创建传输后报告错误；未伪造续传。上传所有者 UUID 原子保存在加密账号库，跨连接和重启稳定，空记录查询/删除验证 Runtime、连接和端点格式；高级上传会话保存、查询和恢复仍待对应续传后端实现。

Nextcloud 能力探测区分 401/403/404/405/501；版本以稳定文件 ID、配置连接/账号/根绑定。读取逐块限 64 KiB，同源重定向/长度校验由 Seafile 已用的共享读取函数负责。恢复要求显式确认，先证明所选修订存在，再 MOVE 并检查结果；服务端写后失败不重放。分享检查文件、角色、收件人及撤销所有者；创建和恢复不能跨连接使用旧对象。结果不一致按固定 JVM 返回 409，不把状态冲突误作 500；不支持的功能仍返回 500。

过期时间从 OCS 获取服务器 IANA 时区，使用锁定 chrono-tz 0.10.4；现有依赖只处理固定偏移，新增时区数据用于跨平台一致的 DST/日期运算。整日截止不晚于请求时间；本地时间的重叠取较早瞬间，缺口沿用转换前偏移，与 Kotlin 解析一致。已知新分享 ID 后的校验失败或请求取消触发最多 5 秒撤销，并纳入正常退出等待。未知创建 ID 不盲撤销其他分享；远端拒绝或进程被强制结束仍不能保证回收。

tools/advanced_conformance.py 在固定普通版 JVM 与 Rust release 均通过：能力探测、只读/目录、不支持的续传、修订列表/读取/恢复、重复历史、跨连接/错误文件身份拒绝、恢复确认丢失时仅写一次、角色与邀请、时区/截止、无确认拒绝、补偿撤销和未知 ID 不误撤销、默认提供者与上传所有者隔离。对端为独立 Python 标准库合成模型，不代表真实 Nextcloud 服务或浏览器闭环验收。Rust 另有取消请求后的已知分享回收、私有上传所有者原子恢复，以及 DST 缺口/重叠回归。

91 项 Rust 默认测试、格式、严格 Clippy 和 release 构建通过；Nextcloud 基础文件、账号授权、Seafile 基础文件和 WebDAV 三认证的两端共用回归通过。许可证按 Cargo.lock 更新为 372 包。聚合任务 3.6 保持未完成，Seafile 高级功能、Pro 续传及文件内容加密继续推进。

跨平台基线 e4c6a8b 已通过 macOS arm64（Mac.lan，/Users/webb/IdeaProjects/FolderSpanHeadlessRust）与 Windows x64（DESKTOP-2VFG8ON，C:\\Users\\Win10\\IdeaProjects\\FolderSpanProjects\\FolderSpanHeadlessRust）全部测试目标编译，实际命令 cargo test --locked --offline --all-targets --no-run，Rust 1.88.0。依赖来自 Cargo 校验的独立 vendor 输入；没有同步 Pro/凭据/原工作区缓存。Mac 行为初测发现 APFS 拒绝非法 UTF-8 夹具；Windows 初测发现取消连接触发 ConnectionAbortedError 被夹具误记断言。相应夹具已修正，复验仍待完成；不宣称跨平台行为已通过。Windows 句柄重命名适配仍待实现，另外三个架构目标、完整 JS/Wasm 与性能未验收。


## Seafile 历史版本、原生分享及跨平台阶段

Linux 主开发机同一目录；固定上游/Pro/Web 未改动，没有新增依赖。账号令牌的高级能力按实际资料库权限和端点探测返回；资料库令牌保留空高级能力。历史游标限 32 Ki UTF-16 单元，绑定逻辑文件和历史根，提交与历史文件 ID 均须为 40 位十六进制。每页最多 50 项；读取/恢复遍历选中文件历史核对修订、文件 ID、路径和可用大小，不接受伪造的历史引用。重命名前修订可读取，原生恢复按固定源拒绝；恢复须明确确认、确认提交仍在，再执行一次 revert 并核对结果。

链接限只读下载；邀请只用于目录，并拒绝重复收件人及邀请到期时间。回传权限、文件/资料库、收件人和截止均校验。只在确认新链接令牌或指定新邀请后启动补偿，不对未知身份盲删。Nextcloud/Seafile 共用有界补偿守卫及能力探测映射；请求取消/校验失败的已知授予回收被跟踪，正常退出等待。回收失败保留不确定结果并返回 409，不能保证服务端不可用或进程被强制结束时撤销成功。

tools/seafile_advanced_conformance.py 已在固定 JVM 和 Rust release 两端通过：权限/401/403/404/405/501、资料库令牌边界、两页跨重命名历史、无效/伪造/越根引用、重复/超限、无确认/只读/跨连接恢复拒绝、不确定恢复仅写一次、链接角色/截止/分页、邀请/重复收件人、补偿及回收失败、未知新身份不误删。对端为独立 Python 标准库模型及单独无凭据文件服务；不代表真实 Seafile 服务验收。93 项默认 Rust 测试、严格 Clippy、格式和 release 构建通过；两端 Nextcloud 高级、Seafile 基础及 Nextcloud/授权/WebDAV 回归通过。探针已接入平台套件。聚合 3.6 仍等待 Pro 续传等剩余契约，不勾选。

跨平台执行记录：9d38108 在 Mac.lan 的 /Users/webb/IdeaProjects/FolderSpanHeadlessRust 上，Rust 1.88.0，cargo test --offline --locked --all-targets -- --test-threads=1 为 arm64 91 项；增加 --target x86_64-apple-darwin 通过 Rosetta 也为 91 项。两架构 cargo build --release --offline --locked --target 对应目标均通过。共享临时夹具现在先规范化 /var 的系统别名，不放宽生产 nofollow 边界；APFS 拒绝非法 UTF-8 夹具时验证未产生条目。

Windows efd6bae 在 DESKTOP-2VFG8ON 原 Rust 目录，Rust 1.88/MSVC，cargo test --offline --locked --all-targets -- --test-threads=1 共 90 项，严格 Clippy 通过；x64 release 使用 -C target-feature=+crt-static 已通过。普通 Win32 重命名入口在 Windows 10 对目标目录句柄返回 87，现使用 NtSetInformationFile/FileRenameInformation，保持原子不覆盖及相对目录句柄；有文件/目录/跨目录/冲突、私有祖先、junction 回归。待完成的内核 I/O 保留缓冲区并等待确认，不重放未知结果。Windows arm64 已装标准库和 MSVC ARM64，ring 构建还需 Clang，正在补装；用户于 2026-11-17 明确跳过该目标实机行为验收，交叉编译和包仍继续。

Linux arm64 9d38108 在主开发机 rootless Podman 中用 Rust 1.88/GCC 交叉编译、QEMU 11.1.3 用户态运行，默认 92 项及 release 通过。工具镜像 05c51c0b125691ef1f734b3bcaf7166c7df0dcd446b2fdda5f72c1f53641e419，CPU 4/内存 8 GiB 上限，仅回环网络及任务快照/vendor/产物挂载。QEMU 的 -L sysroot 会把打开的 / 指向工具 sysroot，破坏目录句柄相对路径；改用容器内 ARM64 loader 链接与 guest LD_LIBRARY_PATH 后完整通过，没有跳过失败的文件测试。这是仿真行为证据，不宣称 ARM64 真机实测。上述跨平台快照早于本阶段 Seafile 高级变更，最终矩阵还需按最终源码复验。


## 官方 OAuth 代理契约及六目标构建进展（2026-11-17）

Linux 主开发机在上述 Rust 仓库完成 Google Drive/Dropbox 的授权代理契约。普通构建不读取运行时 broker 配置；Pro 构建从 FOLDERSPAN_STORAGE_BROKER_URL 安装经过 HTTPS/精确 loopback 校验的代理。该构建输入对应固定源的公开 installBroker 钩子；没有复制 Pro 原源码、真实凭据或生产代理配置。

PKCE 使用 32 字节安全随机 verifier 和 SHA-256 challenge。start/poll/cancel 校验代理同源授权地址、有效期、补授确认及实际 scope；授权仅返回元数据。重新授权保持 provider/account/server 身份，失败后限时撤销已取得的 grant，Google 回滚使用 forgetOnly。会话关闭、取消、过期和容量拒绝回收 ticket/槽位。刷新按账号串行，在 60 秒阈值前更新 token；401 将账号持久标记为需重新授权并轮换解锁代次。正常刷新保留代次，使用代次比较防止与删除/重新授权竞争后覆盖新状态。移除先持久删除本地凭据，远程撤销失败仍保持删除。

实际命令：
- python3 tools/oauth_parity.py --java-home /home/webb/.jdks/corretto-17.0.20.1
- cargo test --locked --all-targets：98 项通过；新增 OAuth 5 项又单独复验通过。
- cargo clippy --locked --all-targets -- -D warnings
- FOLDERSPAN_STORAGE_BROKER_URL=https://broker.example.test cargo clippy --locked --all-targets --features pro -- -D warnings
- cargo fmt --check、Python 制品测试 5 项、openspec validate --all --strict、git diff --check 均通过。

同一 oauth_conformance.py 在固定 JVM 与 Rust Pro 测试构建通过 PKCE/权限补授/元数据隔离、重新授权身份、已知 grant 补偿、跨会话句柄隔离、取消/拒绝/32 槽容量和撤销失败的本地删除。JVM 使用公开钩子的独立 Java 启动器；没有改固定源码。测试工具最终重新构建默认普通版，避免本机模拟代理进入默认分发。日志为 .cache/shared-oauth-final.log。全量/专项/Clippy 日志分别为 .cache/test-oauth-all.log、test-oauth-final.log、clippy-oauth-final.log、clippy-oauth-pro.log。所有服务/账号均为本机合成模型，没有验证生产授权代理、真实云盘账号或浏览器官方授权。任务 3.5 完成；Google Drive/Dropbox 文件、续传、内容加密和完整 Web 验收继续在 3.6/3.7/4.3 跟踪。

跨平台快照另行复核：9adf8b7 在 Mac.lan、/Users/webb/IdeaProjects/FolderSpanHeadlessRust 的 arm64 与 x86_64/Rosetta 默认套件各 92 项通过；DESKTOP-2VFG8ON、C:\Users\Win10\IdeaProjects\FolderSpanProjects\FolderSpanHeadlessRust 的 x64 默认套件 91 项通过。Windows 同一提交在 MSVC x64_arm64 环境、LLVM Clang 19.1.5、静态 CRT 下的 aarch64-pc-windows-msvc release 成功（8 分 13 秒），产物 18,235,904 字节；用户已跳过该目标实机行为验收。加上此前 Linux 两架构、macOS 两架构及 Windows x64 release，六目标均有成功构建记录，但各快照不同，不能替代最终统一源码验收。OAuth 阶段新增源码还需跨平台复验。

Nextcloud/账号/WebDAV 三认证共用回归也在固定 JVM 与默认 Rust release 通过（.cache/shared-cloud-regression-oauth.log）；3096 个固定上游文件逐项 SHA-256 校验未变。


## Google Drive/Dropbox 文件与受保护续传（2026-11-17）

在同一 Linux 主开发机和 Rust 工作副本接通两家官方云盘的基础文件和续传层；普通版仍在网络请求前拒绝官方授权。复用既有无代理、无自动重试的 HTTP 客户端、文件流长度检查和账号存储，不新增 Cargo 依赖。Google API 的稳定 ID/父链、Dropbox 的 ID/大小写无关命名空间、所选祖先、重复名称、根目录不可变规则及非普通文件检查按固定源实现。目录/文件操作保留 Unicode 和尾部空白，不以展示路径覆盖用户选定的文件 ID。

Google 使用 256 KiB 对齐的 resumable PUT 与 Range 确认；Dropbox 使用 upload_session/start、append_v2 的确认偏移和独立 finish。最终写已执行但响应失败时保留 UNCERTAIN，后续仅查询、不自动重放；Dropbox 的 closed 状态仍保持不确定。取消按固定源仅在本地封禁会话秘密。读重试保留两家差异：Dropbox 只在尚未交付数据时按 250/500 ms 回退重试，Google 元数据不添加此重试。Google CDN 跳转移除原始域凭据；任意其他域拒绝。所有数据流按 64 KiB 向管理通道交付。

上传秘密保存在既有 AES-256-GCM 受保护状态中，不进入管理响应/任务引用。记录绑定任务、Runtime 所有者、连接、源/目标、源版本、后端账号/根、总长度和后端确认偏移；载入后先查询后端再恢复句柄。保存/删除失败保持旧内存状态，从磁盘重新加载状态的测试通过。上传资源关闭等待当前写者，跨会话句柄拒绝，错误句柄类型在偏移校验之前拒绝。共享 StorageReference 序列化补齐固定源的默认字段，严格拒绝未声明引用字段。

共用契约：python3 tools/cloud_parity.py --java-home /home/webb/.jdks/corretto-17.0.20.1。四个组合（固定 JVM/Rust × GoogleDrive/Dropbox）均通过基础 I/O、所选 ID/根/祖先边界、重复名称、字面 Unicode/尾空白、重命名/移动、续传偏移、加密记录绑定/重连恢复、已知不确定提交后查询、取消和有界读重试。JVM 使用固定公共 provider 和公开模型，外部 Kotlin 测试桥只注入 HTTP 传输；不更改固定源码或端点校验、不安装 Pro 原源码。Rust 桥只编入测试且默认忽略，需明确测试环境标志才读取命令。证据为 .cache/shared-cloud-provider-final.log。

另有实际 Socket 在最终写落地后直接断连的 Rust 回归，两家后端均只写一次并保留可查询状态（.cache/test-cloud-fixed.log）。全量回归、普通/Pro 严格 Clippy、格式检查和 release 构建通过；Nextcloud/Seafile 高级共用回归，以及 Nextcloud/账号/WebDAV 回归分别见 .cache/shared-nextcloud-advanced-cloud-regression.log、shared-seafile-advanced-cloud-regression.log、shared-storage-cloud-final.log。普通版缺省账号的 Pro 门禁错误优先级回归已修正并覆盖。

这些是合成服务契约证据，不代表真实云服务、浏览器、全部权限组合或最终跨平台验收。两家官方云盘历史版本和原生分享尚未接通；3.6 总项保持未完成。文件内容加密仍未实现；账号/上传记录加密不等同于内容加密。Linux 阶段之外的源码复验继续排在最终六目标验收。

进一步使用隔离的 JVM Preferences 和 Rust 受限目录执行进程退出/重新启动，四组合均重新查询并恢复已保存上传，见 .cache/shared-cloud-provider-restart.log。Rust 默认全量为 109 项通过；测试桥单独运行，默认忽略，不计入该数。


## 官方云盘历史版本及原生分享（2026-11-17）

继续在同一 Linux 目录完成 Google Drive/Dropbox 的历史版本和原生分享；复用现有 provider、受保护上传、流式长度检查和分享补偿机制，没有新增 Cargo 依赖。版本页绑定账号/连接/根与稳定文件 ID；Google 读取要求 keepForever，恢复需明确确认并保留版本，完成后校验 MD5；Dropbox 用选定文件 ID 和当前 rev 的条件上传恢复，并校验身份、长度和可用的 content_hash。版本复制用两个 64 KiB 通道槽与既有有界上传流，没有整文件暂存。版本读取保留固定源的重定向策略。

原生分享保留 Google reader/commenter/writer、继承/owner 不可撤销、邀请过期/文件夹角色约束及公开链接 URL；Dropbox 保留 viewer/editor、链接/成员分页、权限探测、邮件/账号/群组选择器和精确撤销。创建需确认收件人/角色，重复邀请先拒绝。仅当服务明确标识新 permission/link/成功单一邀请时进行有界补偿；无法识别或返回既有 ID 时不盲撤销。撤销后重新查询，无法确认消失时返回冲突。收件人按固定源的简单 Unicode 忽略大小写匹配，不把多字符名称折叠为同一人。

tools/cloud_parity.py 在固定 JVM/Rust × 两家云盘四组合均通过：分页/修订绑定、保留/确认/目录差异、根外拒绝、恢复后内容与校验、分享/邀请/重复、owner/连接/角色撤销保护、错误新权限回滚、既有/未知 ID 不撤销、回滚失败及删除仍可见冲突；并继续覆盖基础 I/O、续传和进程重启恢复。日志为 .cache/shared-cloud-sharing-initial.log。新增默认历史/分享/Unicode 收件人回归通过；全部默认回归、普通/Pro 严格 Clippy 和 release 构建通过（.cache/test-cloud-advanced-all.log、clippy-cloud-advanced.log、clippy-cloud-advanced-pro.log、build-cloud-advanced.log）。

任务 3.6 完成实现及受控契约验证。真实服务和所有浏览器/平台闭环仍在总验收中跟踪。文件内容加密尚未完成，3.7 保持未完成。

## 2026-11-17 内容加密格式层

设备仍为 fedora Linux x64，目录 /home/webb/FolderSpanProjects/FolderSpanHeadlessRust。本阶段只实现格式层，没有勾选 3.7。FSPANENC v1 按 1 MiB 分块，验证作用域、文件密钥、帧序号/长度、终止帧和 EOF；解密只写 0600 临时文件，全部认证并检查取消后才同目录原子替换目标。错误、截断、篡改、乱序、尾随数据、读失败和取消均保留旧目标并回收临时文件。

同时实现 FSPANKEY v1、FSPANCAT v2 分类锚点和 FSPANVLT v1 密码位置封装，精确保留 PBKDF2-SHA256 600000 次、AES-256-GCM、HMAC 域、大小及密码 UTF-16 长度规则。直接使用锁文件已有的 ring/tempfile；没有升级包版本。生产许可证清单刷新为 373 包。临时/状态文件复用统一私有权限入口；Windows 入口以当前用户 SID 建立受保护 DACL，后续在 Windows 实机复验。

python3 tools/content_crypto_parity.py --java-home /home/webb/.jdks/corretto-17.0.20.1 通过固定 JVM 与 Rust 两个方向的四种格式检查，以及上游独立 Node v1/v2 向量。JVM 外部测试桥调用未修改的固定 core-jvm.jar；Rust 桥只编入测试，默认忽略且需明确环境开关。包含空文件、整块、多块、Unicode/emoji/NUL 密码及失败时不发布。日志 .cache/shared-content-crypto-initial.log。

全量 cargo test --locked 为 117 项通过；另新增私有路径类型/权限回归通过。cargo fmt、严格 Clippy、Python 编译和 git diff --check 通过。证据 .cache/test-content-crypto-all.log、test-private-permissions.log、clippy-content-crypto-final.log。密码位置发现/初始化、认证历史、逻辑视图、Web 路由、暂存身份与不确定写恢复尚未接通，不能据此宣布内容加密可用。当前 Web 契约使用位置密码，旧恢复文件 Web 接口保持不可用；旧格式只用于互通原语。

## 2026-11-17 Windows 私有 ACL 与认证发布

Windows DESKTOP-2VFG8ON，目录 C:\Users\Win10\IdeaProjects\FolderSpanProjects\FolderSpanHeadlessRust，源码 4c7fd14 加本次 src/private_windows.rs 修复。原生独立探针对十组访问权/保护标志组合验证：仅 WRITE_DAC（含 FILE_READ_ATTRIBUTES）句柄的 SetSecurityInfo 返回错误 5，增加 READ_CONTROL 后成功；实现据此请求 WRITE_DAC | READ_CONTROL | FILE_READ_ATTRIBUTES，保留 no-follow/reparse 检查，并给失败阶段添加上下文。

cargo test --offline --locked --lib config::tests 为 2 项通过；cargo test --offline --locked --lib content_crypto:: 为 5 项通过、1 个测试桥默认忽略。cargo clippy --offline --locked --all-targets -- -D warnings 通过。tools/check_windows_content_acl.ps1 在同一测试可执行文件上验证真实加密/解密替换：明文正确，输出 DACL 受保护、不继承、恰好一条当前用户 FullControl Allow 规则。合成测试目录已清理。日志 .cache/windows-private-permissions-final.log、windows-content-crypto-final.log、windows-crypto-clippy.log。这只确认本次 Windows x64 格式/权限行为，不替代其余平台与完整 Web 验收。

## 2026-11-17 密码位置认证提交与历史

新增 FSPANCMT v1 编解码：最长 64 KiB JSON、固定域派生认证密钥、HMAC-SHA256、版本/总长/UTF-8/字段/位置 UUID 校验；未知格式保留 UnsupportedFormat，其余损坏归类 DamagedLocation。目录绑定复用网络引用校验与默认字段，拒绝嵌套内容引用或带本地祖先路径的绑定。对象密文作用域绑定 vaultId/objectId。

历史回放限 100000 条记录，按父版本构建有向无环图。后端返回顺序、时间戳都不选赢家；同条目的并发头保留并报 Conflict，删除只消费观察到的父版本，合并须明确引用各分支。重复操作、跨条目/缺失父版本、循环、重名、被删除父目录下仍存活的子项全部拒绝。目录重命名保留子项身份与层次；认证历史通过只读访问器暴露，不能绕过回放后直接改表。

同一 tools/content_crypto_parity.py 除前述四格式双向互通外，新增提交互解、有效 HMAC 下的非法字段、顺序互换/并发/合并/删除/目录重命名/层次损坏和边界用例，固定 JVM/Rust 均通过。日志 .cache/shared-content-history-initial.log；独立 5 项历史回归通过，全量默认回归 123 项通过，严格 Clippy 通过。仍未接密码位置网络发现/初始化、逻辑视图、Web、私有暂存身份与恢复流程；3.7 保持未完成。

## 2026-11-17 内容密钥的独立受保护状态

内容设置复用原有 storage-accounts.json 认证加密与失败时不更新内存的原子提交，没有创建明文密钥库。开启已锁定 zeroize 的 serde 功能，使内容设置及密钥记录的字符串在替换/移除/释放时擦除；依赖版本均未变化，许可证仍为 373 包。

PasswordKeys 的持久密钥身份与内存解锁分离：相同位置拒绝换入另一密钥；解锁按内容上下文、作用域与授权所有者/代次隔离；重新解锁会退休同一所有者旧代次，锁定和关闭擦除内存授权。重启后 hasKey 仍成立，但不会恢复 unlocked。账号数据的增删仍保留独立内容设置；账号代次到密码位置的实际调用绑定随下一步 Web/宿主上下文接入。

两个专项回归覆盖重启、跨上下文/授权隔离、拒绝换钥、内存锁定以及持久化失败时的状态原子性。全部默认 cargo test --locked 为 125 项通过；默认和 pro 的严格 Clippy 均通过（Pro 检查使用合成 broker.example.test 编译配置）。日志 .cache/test-content-keys-all.log、clippy-content-keys.log、clippy-content-keys-pro.log。密码位置 Web 流程与整体验收继续进行，不能将本阶段等同于 3.7 完成。


## 2026-11-17 密码位置与私有内容任务

Linux 主开发机 fedora，同一目录，基础提交 4098214 后的本阶段源码。固定上游、Pro 和普通 Web 制品未改动。内容命令接入既有 WebSocket 分派；密码仅在真实 TLS 连接，或明确的 loopback Host 与实际 loopback 对端下接受，不采信转发头。旧恢复文件 Web 接口继续返回 Unavailable。

已接通发现、初始化、解锁/锁定、授权代次、只读检查、逻辑列表/元数据、目录创建、稳定引用重命名、普通文件分类和逻辑删除。初始化先在独立 AES 账号库保存材料；写入失败后核对原 descriptor/root。认证历史保留并发头，拒绝重名、篡改与历史回退；逻辑删除保留不可变对象与提交。认证元数据不隐藏文件名。固定通用 WebDAV 将目录时间返回 -1，拒绝绑定这类既有普通目录；保留该行为，没有钳制时间。

暂存绑定持久 taskReference/UI taskKey 映射、上下文、文件身份及所属目录；范围上限 1 MiB，密文来源只读。替换须显式 stage-complete；消费后拒绝读取，删除可重复。通过 no-follow 父目录句柄在私有文件完成全部认证后原子替换；损坏不会覆盖旧目标。取消后阻塞文件工作仍持有租约，关闭和下一项操作会等待文件句柄结束。

上传保存密文 spool；begin 持久保存目标/提交意图；record 在远端写入前保存 publicationStarted。重启解锁后核对原对象摘要与 operationId；已完成则返回 uploaded/committed，不重放写入。来源变化、已发表对象丢失及提交不确定均保留恢复证据；cleanup 拒绝未确认记录和已知不确定任务。

验证：
- tools/content_location_parity.py 调用固定 JVM 的真实 handler/session 与 Rust 生产 handler，使用合成 DAV 数据。初始化/只读/隔离/范围/身份替换/符号链接，以及四组 JVM/Rust 加密上传、提交、列表、解密发布全部通过；另通过稳定引用迁移、普通 FSPANENC 前缀分类、目录承载绑定、删除后并发数据保护、篡改保留原目标、重启解锁、不确定提交核对与历史回退。日志 .cache/shared-content-routes-final.log。
- cargo test --locked --all-targets：127 项通过、6 项专项默认忽略，忽略项不计入通过数；日志 .cache/test-content-routes-final.log。取消与清理顺序专项 .cache/test-content-cancellation.log。
- tests/runtime.rs 经真实同端口 HTTP/HTTPS 与 WebSocket 验证暂存读写、元数据、消费状态、重复删除、直接 HTTP 拒绝、未知命令和缺少上传结果；日志 .cache/test-content-websocket-runtime-final.log。
- 普通版/合成 broker.example.test 配置的 Pro 严格 Clippy、格式、git diff --check 通过；Python 工具 5 项回归和新增脚本编译通过；日志 .cache/clippy-content-routes-final.log、clippy-content-routes-pro.log。

3.7 仍保留待办：旧分类清单的云盘守卫需进一步按真实 provider 直接读取核对，当前拒绝发现到的既有清单。SFTP/SMB 聚合余项、最终跨平台、JS/Wasm 浏览器闭环与公平性能验收继续执行；真实账号、生产代理和默认忽略专项不能据本节推定通过。


## 2026-11-17 旧分类清单守卫与平台复验

Dropbox/Nextcloud 的旧清单守卫改为 provider 直接读取所选根下的 .folderspan-content.json，不依赖目录列表权限或隐藏项。Dropbox 校验原生根、路径缺失错误、修订标识和有界读重试；Nextcloud 校验配置根、Basic 凭据和强 ETag。复用存储 HTTP 层的有界响应读取，保留既有 JSON 读取行为。存在清单则仍要求原恢复材料，不会初始化空分类或按密文前缀猜测普通文件。

两个专项通过缺失、存在、空清单、非法修订/弱 ETag、权限错误、已知长度超限及 chunked 超限；Dropbox 还覆盖有界只读重试。tools/cloud_parity.py 的四组 JVM/Rust × GoogleDrive/Dropbox 契约均通过，Dropbox 增加同一直接读取矩阵。日志 .cache/shared-cloud-manifest.log。完整默认回归 129 项通过、6 项默认忽略；普通版/Pro 严格 Clippy 通过；日志 .cache/test-legacy-manifest-all.log、clippy-legacy-manifest.log、clippy-legacy-manifest-pro.log。真实 WebSocket 用例额外验证私有暂存原子发布到已有目标及 Unix 0600，日志 .cache/test-content-atomic-runtime.log。3.7 完成实现和本阶段受控契约，全部平台与完整浏览器验收继续在 4.2/4.3 跟踪。

平台证据分别记录源码：Windows DESKTOP-2VFG8ON 的 470dcbc 默认测试 125 项通过、5 项忽略；9f39fda 的取消夹具专项和严格 Clippy 通过。macOS Mac.lan/M4 的 9f39fda 在 arm64 和 x64/Rosetta 各 126 项通过、5 项忽略。470dcbc 的 Mac 夹具曾因 /var 路径别名被 no-follow 拒绝；9f39fda 仅将夹具临时目录真实化，保留生产防护。目录分别为 C:\Users\Win10\IdeaProjects\FolderSpanProjects\FolderSpanHeadlessRust 和 /Users/webb/IdeaProjects/FolderSpanHeadlessRust；命令为 cargo test --offline --locked --all-targets（Mac 分别指定目标，单任务、关闭增量和调试信息）。这些结果不等于此后新守卫或最终统一提交已跨平台验收。


## 2026-11-17 SFTP v3–v6 协商与报文

固定 JVM 的 Apache SSHD 2.19.0 通过 CURRENT selector 从 v6 发起协商；已将 Rust 原有 v3 编解码扩展为协商并解析 v3/v4/v5/v6。改动在既有有界 codec：版本化 ATTRS、独立文件类型、64 位秒和亚秒时间、ACL/扩展边界、v4 属性请求与默认类型、v5/v6 OPEN 权限/创建方式和 RENAME 标志、v6 NAME/DATA 结束标志。版本不在 3–6、保留标志、截断/超限包、响应 ID 不匹配和未知文件类型继续失败，不降低目录逐级 no-follow。

tools/sftp_version_parity.py 使用同一真实 Apache 服务端分别强制四个版本，对固定生产 JVM provider 和 Rust provider 执行相同测试。八组全部通过中文/隐藏项、时间、空目录、符号链接拒绝、尾空白名称、复制/重命名/删除及 2 MiB 上传下载；日志 .cache/shared-sftp-versions-final.log。复用既有内容测试桥的 provider IO 与编译入口，不添加生产测试开关。Kotlin 夹具的 AuthorityException 映射按真实 WebUiRequestHandler 的 403 补齐。

原有四项 SFTP v3 集成仍通过，五项 codec 向量覆盖富属性、64 位时间、亚秒、ACL、扩展、逐字节截断、类型不可猜测、版本范围及结束标志；完整默认回归 131 项通过、6 项默认忽略。默认/Pro 严格 Clippy 通过。证据 .cache/test-sftp-v3-after-version-negotiation.log、test-sftp-version-vectors.log、test-sftp-versions-all.log、clippy-sftp-versions.log、clippy-sftp-versions-pro.log。主机证书的协商/验证/固定仍在继续，3.4 不提前勾选。


## 2026-11-17 SFTP 主机证书与网络宿主实现收尾

SFTP 显式协商固定 JVM 首选的 ECDSA/Ed25519/RSA SHA-2 主机证书算法，复用已锁定 russh/ssh-key。证书必须为主机用途，处于有效期，签名有效，存在与连接主机匹配的 principal，且无未知 critical option。证书匹配区分大小写，普通 known_hosts 保留忽略 ASCII 大小写、哈希/端口和否定规则。显式固定比较完整证书，原始公钥或 CA 公钥不替代证书；无固定条目时仍需既有浏览器指纹审批。撤销公钥继续拒绝，不放宽已有保护。

tools/sftp_certificate_parity.py 使用临时合成密钥、loopback 高端口的真实 OpenSSH，并强制只提供证书算法。固定 JVM/Rust 的九场景共 18 组通过：正确固定、更换证书、原始公钥误配、CA 公钥误配、错误主机名、过期、空 principal、未知 critical option、签名篡改。拒绝场景的服务端日志均无 Accepted publickey。每组先关闭两个宿主桥再终止自己的 SSH 对端；不修改系统 SSH 配置。证据 .cache/shared-sftp-certificates-final.log。复用桥抽取后，真实 Apache v3–v6 八组再次通过，见 .cache/shared-sftp-versions-after-certificates.log。

默认 cargo test --locked --all-targets 为 131 项通过、8 项专项默认忽略；普通版和 FOLDERSPAN_STORAGE_BROKER_URL=https://broker.example.test 的 Pro 严格 Clippy 通过。日志 .cache/test-sftp-certificates-all.log、clippy-sftp-certificates.log、clippy-sftp-certificates-pro.log。新增 tests/jvm_lock_portable.rs 通过子进程调用生产 InstanceLock 与真实 Java FileChannel，在 Unicode/空格路径验证两个方向互斥及释放。Linux 专项通过；同一夹具同步到 macOS 9f39fda，在 arm64 与 x64/Rosetta 均通过，日志分别为 .cache/test-jvm-lock-portable.log、macos-9f39fda-arm64-jvm-lock.log、macos-9f39fda-x64-jvm-lock.log。Mac 结果只覆盖该快照未变化的锁模块，不视为本次全部源码已复验。

3.4 完成网络宿主实现及已记录的受控对照。SMB 强制加密共享仍保留固定 JVM/Rust 均返回 500 的已实测行为，不能宣称支持其读写；DFS 不自动跟随。完整计划进度为 19/23；最终统一源码的六目标制品、JS/Wasm 浏览器闭环、公平性能与总矩阵继续在 4.2–4.5 验收，发布仍为开发预览。


## 2026-11-17 六目标便携包、Wasm 与性能对照

运行时源码统一为 968245de21a694baf4b65ab0edd87ec8531d6616，未修改固定普通/Pro 源码。Linux fedora x64 默认测试 131 项通过、8 项专项默认忽略；同机 rootless Podman 的 bookworm/ARM64 工具链配合 QEMU 11.1.3，arm64 默认测试同为 131/8，通过后 release 构建成功。源码快照为 .cache/arm64-968245d/source，复用的 target 目录名仍含旧快照编号；结果以 .cache/linux-arm64-968245d-job.log 与退出码 0 为准，不把 QEMU 当成实机。

macOS Mac.lan/M4、/Users/webb/IdeaProjects/FolderSpanHeadlessRust：arm64 和 x64/Rosetta 的同提交默认回归各 130 项通过、7 项专项默认忽略，两个 JVM/Rust 双向锁专项通过，两个 release 构建和实际 --help 启动均通过。Windows DESKTOP-2VFG8ON、C:\Users\Win10\IdeaProjects\FolderSpanProjects\FolderSpanHeadlessRust：同提交默认回归 129 项通过、7 项默认忽略，双向锁专项和 x64 release 启动通过；两架构 release 均成功，dumpbin 确认均无动态 C 运行库依赖。Windows arm64 运行验收按用户确认豁免。日志为各设备 .cache 下含 968245d 的 tests、jvm-lock、release、release-smoke 文件。

六个便携包保存在主开发机 dist/968245d/，Linux/macOS 为 tar.gz、Windows 为 zip，均带固定 JS（73 文件）、许可证、独立状态说明及内外 SHA-256。逐包读取并验证了全部文件、Web 清单、Cargo.lock 与许可清单、外部校验值，报告为同目录 archive-verification.json。生产许可包数量按 Linux x64/arm64、macOS arm64/x64、Windows x64/arm64 分别为 373/371、370/372、384/383。pageant 0.2.2 的发布包漏带 workspace 许可证，沿用既有 override 机制补入固定 a3766cca2223f851df786e88f823ea08dabfbdea 的 Apache-2.0 原文和出处；仍校验 crate/VCS/文本哈希。ZIP 对 1980 年以前的许可文件采用标准时间戳截断，内容与 SHA 不变；完整打包回归验证该边界，Python 工具回归共 7 项通过。

固定普通 Wasm 已由 --no-daemon、includeProMain=false 构建成功（7m48s）；仅通过仓库外 init 脚本关闭 webpack 最小化，固定源码未改。外部制品 .cache/web-ui-wasm-860e821f 逐文件校验通过，Wasm 树 SHA-256 为 11b31c1b53aa69703122957b665b2d2a5bd5cece4c73410113ab4edccef8fd1a，已记录于 upstream.lock.json；默认包仍携带 JS。浏览器闭环继续在 4.3 验收。

同机性能原始数据见 linux-x64-comparison.json，工具为 tools/benchmark_hosts.py。在本任务编译完成后交替执行 JVM/Rust 各 5 次，使用相同 JS、私有新/既有状态、loopback HTTP、1 MiB 范围和 128 MiB 暖缓存源；空闲 RSS 在已鉴权 WSS 后采样，传输 RSS 每 10 ms 观察。JVM 使用固定生产 AppImage（含 JDK17 裁剪运行时）及默认堆参数，未以完整 JDK 体积代替实际分发体积。中位数：新状态启动 JVM 1.910s / Rust 0.118s，既有状态 1.742s / 0.0067s，空闲 RSS 220.0 / 16.3 MiB，观察传输 RSS 358.8 / 18.4 MiB，读取 201.1 / 810.0 MiB/s。相同 JS 下所测归档约 179.2 / 24.3 MiB。启动轮询为 5 ms，吞吐存在样本波动；这是本机暖缓存范围读取，不外推到公网、全部协议或真实云服务。

4.2、4.4 完成本阶段验收，进度 21/23。JS/Wasm 完整浏览器流程和总矩阵 4.3/4.5 仍未完成，产品继续标记开发预览。

## 2026-11-18 最终受控验收

运行时源码统一为 `945e039e44703fa38afc956e9408c1c29a0c12e5`。后续提交只包含验收工具、文档和记录；固定普通/Pro 源码未修改，原始清单 3096 个文件再次逐项 SHA-256 相符。各目标结果详见 [platform-acceptance.json](platform-acceptance.json)。

- Linux fedora，`/home/webb/FolderSpanProjects/FolderSpanHeadlessRust`：Rust 1.88，`cargo test --locked --all-targets` 为 132 通过/8 默认忽略；普通版和配置 `FOLDERSPAN_STORAGE_BROKER_URL=https://broker.example.test` 的 Pro 严格 Clippy 通过，格式与 release 通过。
- 同机 rootless Podman bookworm/ARM64 + QEMU 11.1.3：同一提交离线 locked 全目标测试为 132/8，release 通过；镜像和 runner 配置沿用上一节，源码为 `.cache/arm64-945e039/source`，缓存 target 路径仍含 9d38108。退出码 0，容器已退出。两个 Linux 二进制最高 GLIBC 符号为 2.34。
- Mac.lan，`/Users/webb/IdeaProjects/FolderSpanHeadlessRust`：arm64 与 x64/Rosetta 的 `cargo test --offline --locked --all-targets --target <target>` 各 131/7；使用原有离线 vendor、单编译作业，两目标 release 和实际 `--help` 均通过，JVM 双向锁专项各 1 通过。作业结果 `.cache/macos-945e039-result.txt` 为 0。
- DESKTOP-2VFG8ON，`C:\Users\Win10\IdeaProjects\FolderSpanProjects\FolderSpanHeadlessRust`：`cargo test --offline --locked --all-targets` 为 130/7，JVM 双向锁专项 1 通过；x64/arm64 locked release 使用 `-C target-feature=+crt-static`。两目标 dumpbin 依赖均无动态 CRT，x64 实际 `--help` 通过；结果 `.cache/windows-945e039-result.txt` 为 0。arm64 未运行，沿用用户豁免。

浏览器使用 Linux 主开发机的 Chrome for Testing 157.0.8103.38 和独立 agent-browser 会话；未使用用户真实设备或生产账号。固定 JS 73 文件、Wasm 69 文件，均按 upstream.lock.json 再校验。实际步骤记录为 [browser-acceptance.json](browser-acceptance.json)，[Wasm 设备截图](screenshot-wasm-device.png)来自真实界面：

- JS/Wasm 均完成登录、协议引导、本机列表、中文目录创建/重命名/删除；JS 另验证空文件创建。实际文件系统逐项核对。
- 两种 Web 均由真实浏览器点击合成 Nextcloud 授权页，再连接受限根目录、读列表、建删目录并移除授权；对端确认共两次撤销且无失败。
- JS 分享验证自动下载、手工批准和拒绝；Wasm 验证下载。8 MiB 内容逐字节匹配。MCP 验证匿名 401、只读工具及读取、令牌禁用后 401、服务停止；JS 还验证 8 MiB 分段读和写入权限拒绝。
- JS/Wasm 与固定 JVM 对端均完成双向 8 MiB 文件复制，SHA-256 为 `7d212b9c884f5c77896de960ae17cc341cda43b14d6a971f34ca29ebd4badf7f`。同机对端使用独立 12040/16040/16060 共享端口和 127.0.0.2；对端重启后需先重新添加到设备列表，通知页才能解析待批准设备。

Wasm 实测发现快速原生接收已经完成后，显式 start 才到达，而 Rust 已清除 pending OPEN，导致正确数据被误报失败。新增回归在修复前稳定返回 unknown pending stream、修复后通过。修复仅调整传输终态的启动确认生命周期，保留一次显式确认，重复确认和重置后确认仍拒绝，pending 数量同样有界；18 项设备/监听测试全部通过。修复后 Wasm 两个方向再次实际复制，界面正常完成且内容一致。

另用 `tools/compression_parity.py` 在两个真实宿主间交叉解码 NONE/Zstd，覆盖空、65537 字节和多块。用 `tools/archive_parity.py` 直接调用生产设备监听、TLS/帧和原生 SendArchive/ReceiveArchive，四组 JVM/Rust × NONE/Zstd 均验证中文目录/文件、空文件和已提交字节。证据为 `.cache/shared-compression-final.log` 与 `.cache/shared-archive-final.log`；没有以 Rust 自回环代替 JVM 互通。

固定 Web 的目录下载路径会调用浏览器 showSaveFilePicker，本次无界面 Chrome 取消了该选择器，未完成这条 UI 下载变体；原生归档结果单独验证如上。替换运行中的后端后 Wasm 曾出现一次异常页，使用既有“重启应用”恢复；没有修改固定 Web 来绕过。生产云账号、授权代理、所有服务器/NAS/硬件组合和 GUI 选择器仍未验证。

最终比较重新使用 945e039 二进制，在本任务编译、浏览器和测试宿主均停止后，JVM/Rust 交替各 5 次。完整样本与方法见 [linux-x64-comparison.json](linux-x64-comparison.json)。JVM 为含裁剪 JDK17 的固定生产 AppImage，堆为默认值；相同 JS、128 MiB 暖缓存源、1 MiB loopback 范围读、5 ms 启动轮询、10 ms RSS 观察。中位数如下，RSS 是观测值而非精确内核峰值：

| 指标 | JVM | Rust |
| --- | --- | --- |
| 新状态启动 | 1.963 s | 0.200 s |
| 已有状态启动 | 1.762 s | 0.00645 s |
| 空闲 RSS | 236.9 MiB | 16.4 MiB |
| 传输观察 RSS | 369.8 MiB | 18.3 MiB |
| 暖缓存读取 | 190.1 MiB/s | 1061.2 MiB/s |
| 含相同 JS 的阶段归档 | 179.2 MiB | 24.3 MiB |

Rust 吞吐样本约 696–1514 MiB/s，不能外推公网或全部协议。体积比较使用当时的阶段文档包；最终交付包大小以其独立清单为准。所有比较宿主正常退出；浏览器会话、临时账号、临时文件、私有密钥和本次监听均已清理。没有创建公开远端、推送或发布 tag。

六个最终便携包已逐个展开核验：内部所有 SHA256SUMS、外部摘要、原生二进制来源摘要、固定 JS 清单、Cargo.lock 与目标许可清单全部相符。目标许可数量为 Linux x64/arm64 373/371、macOS arm64/x64 370/372、Windows x64/arm64 384/383；无运行时 Java、Pro 源码、凭据、依赖缓存或旧状态。交付目录另附配套 Wasm 外部制品、build-manifest.json、archive-verification.json 和 SHA256SUMS。任务表 23/23 完成（含已确认豁免），未执行公开发布。

## Nextcloud 加密历史批量读取（2026-11-18）

在 Linux 主开发机上用固定 Kotlin Runtime（`860e821f`）和 Rust 对接同一个合成 Nextcloud DAV 服务。加密历史每次请求最多 32 个描述符、根记录或提交记录。服务端明确不支持批量读取或返回非 TAR 类型时逐文件读取，权限拒绝及无效 TAR 会终止操作。批量响应按请求名称、大小、USTAR 校验和与文件类型校验，随后仍逐条认证加密记录。

`tools/nextcloud_metadata_conformance.py` 验证 33 份元数据只发出两次批量请求，正常批量读取没有单文件 GET。两端都通过逐文件回退、权限拒绝、缺项、重复、越界路径、链接、截断、头校验失败、超长响应及密文篡改用例。错误处理后正常读取结果和对端数据一致。现有 `tools/content_location_parity.py` 的 JVM 与 Rust 四组加密互通、重启解锁及回滚检测也通过。

另在隔离的 Nextcloud 34.0.5（SQLite、仅 loopback）上用 Rust release 完成浏览器授权、加密目录写入、Runtime 重启后解锁和授权撤销。由 Nextcloud HTTP 访问日志确认，最终列表读取 33 份元数据只用两次成功的 DAV TAR 请求，且没有逐文件 GET。

同一主机的隔离 X11 会话使用图形 Chrome 与 GTK 保存选择器，将固定 JVM 对端上的中文目录从 Wasm 页面保存为 ZIP。核对了两个成员的名称、空文件及逐字节内容。固定 Web 资源保持原版本。

本次更新的便携包在 Linux x64 验证。此前六目标的验收仍基于 `945e039`，生产云账号及生产授权代理未实测。

## 本机文件兼容修补（2026-11-18）

在 Linux 主开发机（x86_64）用固定 Kotlin `860e821f` 和 Rust `71b50a1` 的 release 二进制执行 `tools/local_file_conformance.py`。对照通过扩展名及无扩展名、所有者与组名、目录大小未知标记、普通/只读文件及目录的时间戳、缺失父目录、目录可写性、目录计数参数和范围读取参数。时间戳操作拒绝符号链接。Windows 通过文件属性权限设置时间，并从 SID 查询所有者。对已有普通文件调用递归建目录会返回成功并保留文件权限。

固定 JS Web 的隔离测试目录包含一张扩展名为 `.JPG` 的样例和一个文本样例。“图片”显示 1 项，点选后列表只显示图片样例。验证后关闭测试浏览器及 Runtime。

Linux x64 执行 `cargo test --offline --locked --all-targets`，133 通过、8 默认忽略。普通和 Pro 严格 Clippy、release 构建及 Nextcloud 双宿主批量回归通过。macOS M4 在原生 arm64 和 Rosetta x64 分别执行 `cargo test --offline --locked --target <target> --test files_mutations`，各 2 项通过。Windows 10 x64 使用 MSVC、关闭测试调试信息，执行同一专项，3 项通过。此次更新提供 Linux x64 便携包，其 GLIBC 符号要求最高为 2.34。六目标验收表记录此前 `945e039` 的结果。

## 同步 JVM Headless

在本机 Fedora x86_64，从 FolderSpan `ab581881` 和 Pro `7f43417` 的 Git 归档构建普通及 Pro 的 JS、Wasm 制品。Gradle 使用 JDK 17、`--no-daemon`、`--no-configuration-cache`，通过外部初始化脚本关闭 webpack 最小化。构建后逐文件复核了 3129 个上游文件和 257 个 Pro 文件，四个 Web 制品均通过锁定摘要校验。JVM `:app:headlessRuntime:test` 通过 1 项。

Rust 跟随 JVM 移除了旧直连邀请版本声明，增加 Pro 官方网关声明、带签名头的 WSS 转发和资源释放。本机合成对端覆盖双向文本、帧长度限制、跨会话句柄拒绝和关闭后唤醒挂起读取。普通版和 Pro 的管理测试也验证了各自的能力声明及非官方网关拒绝。

普通 Rust `cargo test --offline --locked --all-targets` 通过 135 项，8 项默认忽略。Pro `cargo test --offline --locked --features pro --test runtime` 通过 1 项。Python 测试通过 8 项，OpenSpec 严格验证通过。Clippy 在 Rust 1.94 下跳过已有的 `collapsible_if` 和 `manual_is_multiple_of` 两类告警后通过。普通及 Pro 的 JS、Wasm 均在 Chromium 完成登录、建立管理 WebSocket 并发起文件根目录请求，四套制品搭配对应 Linux x64 release 二进制通过 HTTP/WSS v1 探针。

本轮未使用生产账号验证官方入房及跨网传输，六目标验收仍以此前记录为准。


## 已登录时切换宿主

本机 Fedora Linux x86_64 从 FolderSpan `4a65f1e7` 和 Pro `7f43417` 的 Git 归档构建普通版及 Pro 的 JS/Wasm。四套 Web 制品通过锁定摘要校验，148 条宿主路由和选择器的源文件摘要与上一版一致。构建使用 JDK 17、单 Gradle worker、进程内 Kotlin 编译和关闭 webpack 最小化的本地预览配置。

用原生 FolderSpanHeadless 启动两个隔离宿主，分别对普通版 JS 和 Wasm 执行 `scripts/verify_webui_browser.cjs`。两次均从已登录的 A 重载一次进入 B。登录 B 前，用 A 之前的令牌请求 A 的受保护接口，两次均返回 HTTP 401。登录 B 后，文件操作、按宿主隔离的浏览器状态、离线恢复与会话资源清理通过。旧 JS 制品在同一断言下复现回到 A 的问题。
