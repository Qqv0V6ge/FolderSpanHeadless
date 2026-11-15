# Rust 无头宿主完整对齐

## Why

JVM 无头宿主依赖 Java。建立独立 Rust 应用，继续复用固定版本 Compose Web 与共享业务。

## What Changes

- 固定上游、Pro、Web 制品和实际 v1 协议。
- 原生 HTTP/HTTPS、WS/WSS、会话、鉴权、平台资源生命周期。
- 完整覆盖文件、压缩、网络协议、云盘、设备、分享、MCP、授权及内容加密。
- 独立状态、跨语言实例锁、六目标便携发行和实测性能。

## Capabilities

### New Capabilities

- `native-headless-host`：独立 Rust 宿主及完整兼容验收。

### Modified Capabilities

无；独立仓库不修改上游行为。

## Impact

新建 Cargo 应用和发行配置；保留上游仓库及已有未提交改动。
Pro 官方授权继续遵循独立分发边界。远程仓库创建与公开发布另行安排。
