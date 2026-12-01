# Implementation Plan: Rust 开发宿主 URL 下载

**Spec** [spec.md](spec.md)

## Summary

在 Rust 宿主内执行持久 URL 下载。复用出站策略、授权和文件传输，实现可跨 Web 会话恢复的任务。

## Technical Context

由 FolderSpan OpenSpec `add-cross-platform-download-manager` 提供共享契约，执行记录、文件及授权以所选宿主为边界。配套测试共用同一源站与故障场景。

## Constitution Check

遵循仓库的现有授权、文件路径与发行范围。按实际平台和版本保留验证证据。

## Project Structure

### Documentation (this feature)

`spec.md` 记录用户可观察行为，`tasks.md` 跟踪此仓库的实施和验证。

### Source Code (repository root)

`src/runtime/` 管理启动、退出和持久目录。`src/network/` 承接下载范围与出站限制。`src/management/` 提供受保护的命令和状态。`src/storage/` 承接目标提交。

## Complexity Tracking

宿主前台会话资源和持久下载检查点按各自生命周期保存。异常结束后核实原任务与目标。

### 浏览器承载的 WebRTC 续交付

1. 浏览器通过既有认证 WebRTC 设备会话读取原生设备 ID 与 TLS 证书指纹，校验信任记录后开启可靠、有序的专用数据通道。目标设备把通道连接到自身固定的设备 TLS 监听端。
2. Rust 在受保护的管理会话内建立 TLS，按原设备指纹握手。浏览器仅转发有界密文块。在专用通道内再次核对设备 ID，使用原生设备连接审批。宿主继续使用现有目录身份、条件发布和内容核实流程。
3. 管理会话或 WebRTC 通道结束会撤销对应句柄。任务保留已核验源文件；只在重新绑定原目录及原设备时继续。以回环夹具验证管理会话和通道结束、旧句柄失效、同目标重连时无需重新下载、以及未知提交核实。
