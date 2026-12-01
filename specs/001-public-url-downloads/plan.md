# Implementation Plan: Rust 公开宿主 URL 下载

**Spec** [spec.md](spec.md)

## Summary

同步开发宿主可开源的下载能力。用实际普通版宿主与匹配的 JS/Wasm 验证下载和恢复。

## Technical Context

由 FolderSpan OpenSpec `add-cross-platform-download-manager` 提供共享契约，执行记录、文件及授权以所选宿主为边界。配套测试共用同一源站与故障场景。

## Constitution Check

遵循仓库的现有授权、文件路径与发行范围。按实际平台和版本保留验证证据。

## Project Structure

### Documentation (this feature)

`spec.md` 记录用户可观察行为，`tasks.md` 跟踪此仓库的实施和验证。

### Source Code (repository root)

沿用公开宿主 `src/`、`tests/` 和现有便携包工具。发布时按当前打包流程写配对锁定信息。

## Complexity Tracking

宿主前台会话资源和持久下载检查点按各自生命周期保存。异常结束后核实原任务与目标。
