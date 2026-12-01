# Tasks: Rust 开发宿主 URL 下载

**Spec** [spec.md](spec.md) · **Plan** [plan.md](plan.md)

## Format

任务按依赖顺序执行，核对测试或运行证据后勾选。

## Phase 1 — 基础设施

- [x] T001 实现任务记录、已落盘范围、受理标识、原目标和任务所有者。用服务重启测试验证记录可恢复。

## Phase 2 — 源下载

- [x] T002 复用出站限制和 HTTP 客户端，加入有界并发、动态区间、表示校验及暂停。用可控源站验证请求偏移和最终哈希。

Linux 主力开发机已验证宿主启动调度、断点恢复、最终哈希、失败清理、退出及任务隔离。统筹清单 4.1 已通过，JS/Wasm 配对验证见 T005。

## Phase 3 — 命令

- [x] T003 登记下载能力和授权控制，测试不同密钥、受理重复请求、TLS 边界以及浏览器重连。

受理存储已完成，先写入加密凭据再持久受理。同一所有者的相同请求在重启后返回原任务，改动链接或启动方式会冲突。失败与中断后可重试并清理未提交凭据。已验证暂停、继续、更新链接、确认重下和取消的状态变化及暂存清理。本机目标已接入管理协议 v1。真实 WebSocket 测试通过不同密钥和目录权限、重连重试、分页及敏感字段隔离测试；凭据提交另有受保护传输测试。登录能力现声明支持本机目标，旧宿主仍使用原管理协议。真实独立宿主另通过断开连接后的持续下载、同密钥重连，以及授权文件读取和保存数据的摘要比对。远端目标授权跟踪在 T004，实际浏览器与配套制品跟踪在 T005。

## Phase 4 — 目标提交

- [x] T004 接通宿主、设备和网络目标及未知提交核实。故障用例覆盖会话断开后重新获得原授权。

宿主本机测试验证无会话重启后交付、同名保留与改名、目录身份变化和写授权撤销。普通 WebDAV、密码保护 WebDAV 和由宿主管理的认证直连设备已接入。Rust 回环测试验证连接关闭后保留已校验的源文件、同一主体和原目录重新授权、目录被替换时拒绝写入、已提交但响应丢失时按身份与摘要核实，以及拒绝认领同内容的替换文件。密码保护测试另验证手动锁定取消原授权和独立密文暂存。

浏览器承载的 WebRTC 路径已接入。浏览器转发原生设备 TLS 的有界密文，Rust 校验目标证书指纹，目标设备对交付会话单独走标准连接审批。设备角色需要原目录的写入和重命名权限以发布文件，并用读取权限核实提交结果。

真实 Pro JS/Wasm 关页、重启宿主后使用同一受限密钥找回同一任务。JS 撤销原目录写权限时返回 403 并保留已核验的源文件，同路径换目录时返回 409。复授写权限并恢复原目录后，从 JS 原任务选择「保留两份」，保留原来 42 字节的 `browser-relay.bin`。Wasm 从原任务继续。两份原任务均完成，原生设备上的 `browser-relay (2).bin` 与 `wasm-relay.bin` 各为 2,097,385 字节，每个任务各有一个已提交回执。两份文件的 SHA-256 均为 `ec321bfa595ad7b7de50dc96ff4d0d1d8e965653510ac692469bcc91d353910f`，与回环夹具一致。

在 Linux 主力开发机的 `FolderSpanHeadless/` 使用 `cargo build --locked -j 2 --features pro` 构建配套宿主。在 `FolderSpan/` 使用 `./gradlew --no-daemon --offline --no-configuration-cache --max-workers=1 -PincludeProMain=true -I <验收夹具>/inject.gradle :core:jvmTest --tests '*BrowserDownloadRelayNativeFixture'` 启动回环信令与原生设备。使用 Chrome 156 连接带 `--web-root` 的 Rust 宿主，在下载管理选择已认证原生设备、稍后受理并关闭页面。受控脚本 `seed-verified-payload.py` 注入本地生成的已核验源阶段，再用实际管理界面恢复。验收记录包含任务状态、命令应答和界面截图。

## Phase 5 — 配对检查

- [x] T005 与 FolderSpan 的 JS/Wasm 契约配对运行测试并记录复现命令，完成统筹任务 4.1–4.3 的验证。

普通版 JS/Wasm 已在真实 Rust 宿主与浏览器上验证本机目标关页继续、同宿主重连、切换后任务隔离及手动导出。各端导出结果与原目标文件逐字节一致。2026-11-30 在 Linux 主力开发机（开发宿主基线 `80c0736`）运行 `cargo test --locked -j 2 --features pro --lib download`，21 项通过。真实普通版和 Pro 宿主通过 WebSocket 在同一密钥下受理 WebDAV 任务，重启后以注入已核验阶段的回环生成文件验证交付，目标摘要与暂存摘要一致。

本轮普通 JS/Wasm 还分别在隔离 Chrome 与公开 Rust 宿主验证 WebDAV。浏览器选择回环端点的 `/fixture`，稍后受理。离开页面、停止宿主并注入 2,097,381 字节的已核验暂存。重新登录后看到原任务等待保存位置，继续后回环 WebDAV 仅提交一次，SHA-256 为 `a6488e5f2b39f599330512358b9247378dc152d476186625bbef412c73e9c478`。Wasm 使用同一受限密钥撤销 Storage 权限时保留任务且写入零次，重新授予并登录后恢复。构建在公开客户端基线 `ebd98b1` 使用 JDK 17 运行 `./gradlew --no-daemon --no-configuration-cache --max-workers=2 -PincludeProMain=false :app:webApp:jsBrowserDistribution :app:webApp:wasmJsBrowserDistribution`，验收临时初始化脚本关闭 Webpack 压缩。两种制品由 `tools/web_artifact.py --verify` 核对同一标准版锁。设备直连及密码保护目录在本轮使用契约夹具。

含 WebRTC 专用交付会话的 Pro JS/Wasm 已在 Linux 主力开发机构建。使用离线 Gradle 缓存执行 `./gradlew --no-daemon --offline --no-configuration-cache --max-workers=1 -PincludeProMain=true :app:webApp:jsBrowserDistribution :app:webApp:wasmJsBrowserDistribution`，验收临时脚本关闭 Webpack 压缩，Wasm 通过 Binaryen 优化。两种制品的目录摘要由 `tools/web_artifact.py --verify` 核对同一个临时 Pro 锁。真实 Rust Pro 宿主与 Chrome 156 分别加载定版 JS 及优化后的 Wasm，两份配套包均通过 T004 的实际 WebRTC 关页恢复与原生设备发布。

## Dependencies & Execution Order

执行本规格的前置工程及验证后，向 FolderSpan 统筹清单回填结果。公开版及 Pro 使用已确认的开发宿主契约。
