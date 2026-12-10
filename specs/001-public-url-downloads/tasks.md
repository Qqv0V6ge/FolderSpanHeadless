# Tasks: Rust 公开宿主 URL 下载

**Spec** [spec.md](spec.md) · **Plan** [plan.md](plan.md)

## Format

任务按依赖顺序执行，核对测试或运行证据后勾选。

## Phase 1 — 公开范围

- [x] T001 比对开发仓库已验收的下载变更及测试，确认同步范围和 Rust 依赖。

从 Linux 主力开发机比对开发仓和公开仓的已修改及新增 `src/`、`tests/` 文件。36 份共享源码和测试逐文件一致，`Cargo.toml` 与 `Cargo.lock` 一致，公开版沿用原 Rust 依赖。

## Phase 2 — 同步普通功能

- [x] T002 同步可开源的下载状态、鉴权、宿主命令及目标提交，并运行公开版 Rust 契约测试。

已同步宿主本机的目录身份绑定、交付与提交核实，并在登录能力声明中列出本机目标。

已同步下载状态、任务所有权、加密凭据、管理命令，以及普通 WebDAV、密码保护 WebDAV 和认证直连设备路径。2026-11-30 在 Linux 主力开发机（基线 `80c0736`）运行 `cargo fmt --all -- --check`、`cargo clippy --locked -j 2 --all-targets -- -D warnings` 和 `cargo test --locked -j 2 --all-targets`。96 项库测试、3 项终端测试、2 项管理集成测试通过，两个仅供外部契约脚本调用的测试桥按既有配置跳过。真实公开宿主另验证 WebDAV 受理、同主体重启恢复和本地生成数据的最终摘要。公开宿主同步专用设备 TLS 中转及写授权候选名称探测契约。普通配套 Web 的设备目标使用宿主管理的认证直连，WebRTC 关页恢复与最终发布由 Pro JS/Wasm 配套包验收。

## Phase 3 — 普通版交付

- [x] T003 验证普通 JS/Wasm 配套和旧宿主能力提示。生成配对锁定信息并检查发布材料范围。

使用普通版 JS/Wasm 的本地验收制品和公开 Rust 宿主通过关页继续下载、同源重连、宿主切换隔离及 Chrome 原生文件另存。用真实旧版公开宿主登录当前普通 Web，验证下载能力缺失时的升级提示。当前宿主的只读密钥在浏览器显示无可写目录。两种目录均以 `tools/web_artifact.py --verify` 核对同一份标准版临时配套锁，记录普通客户端与公开宿主基线提交、管理协议 v1、目录摘要及文件数。正式发布走 Actions 制品流程。

2026-11-30 在 Linux 主力开发机通过新版普通 JS/Wasm 和公开宿主的实际浏览器操作选择 WebDAV 目录，再登录后续交付原任务并核对回环生成载荷的 SHA-256。Wasm 实测同一管理密钥的 Storage 权限撤销与复授，撤销期间目标零写入，复授后恰一次条件提交。公开版以 JDK 17 构建两种 Web Distribution，使用临时 Gradle 脚本关闭 Webpack 压缩。校验锁中的 JS 摘要为 `c1221d8577bdbf86a1dcb06d455ad4fdf9cf286a3f894b7647c7fef035986f08`，Wasm 摘要为 `931f0cd1a61b9719904d21f7e3e20e70aa41a69f351c7d3cd4727747bd0b1e48`。

2026-12-01 在本机以相同源码复跑检查，Rust 格式与 Clippy 通过。普通版 104 项测试通过，Pro 构建 122 项测试通过，按原配置分别跳过 2 项和 3 项测试桥。打包工具的 9 项 Python 测试通过。

## Dependencies & Execution Order

公开宿主页通过协议 v1 的 `downloadManager.cloudDestinations` 能力字段协商 Pro 云盘下载目标，普通构建返回 `false`。`network` 目标可携带 Pro 目录 ID，云盘交付和凭据处理在 Pro 实现中验收。

执行本规格的前置工程及验证后，向 FolderSpan 统筹清单回填结果。公开版及 Pro 使用已确认的开发宿主契约。
