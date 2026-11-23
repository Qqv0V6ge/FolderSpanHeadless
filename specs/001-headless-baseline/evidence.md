# 实现与验证依据

本基线取自 2026-11-24 本机 Linux x86_64 上的 `FolderSpanHeadless` 工作树，行为基准为
`d44c9971c3944a879530920a6583a457cceee403`。[功能规格](spec.md)

| 规格 | 实现入口 | 测试依据 |
| --- | --- | --- |
| FR-001 至 FR-004 · 启动、配置与诊断 | [进程入口](../../src/main.rs)、[终端管理台](../../src/tui.rs)、[宿主启动](../../src/host.rs)、[部署配置](../../src/runtime/config.rs)、[实例锁](../../src/runtime/instance_lock.rs)、[诊断](../../src/tui/diagnostics.rs) | `saved_settings_and_overrides`、`private_paths_require_ordinary_types_and_owner_permissions`、`drafts_validate_fields_and_preserve_other_writers`。实例冲突与诊断场景依据实现。 |
| FR-005 至 FR-009 · 登录、授权与会话资源 | [HTTP 管理入口](../../src/management/server/http.rs)、[管理连接](../../src/management/server/websocket.rs)、[密钥](../../src/runtime/access.rs)、[会话](../../src/management/session.rs)、[请求来源](../../src/management/security.rs) | [端到端授权测试](../../tests/managed_access.rs)覆盖 HTTP 与 WebSocket；另有 `legacy_migrates_and_keys_rotate_independently`、`lease_idle_expiry_and_callback_identity` 与资源释放测试。 |
| FR-010 · 本机文件 | [本机文件策略与操作](../../src/storage/files.rs) | `unicode_range_conflict_and_session_boundary`、`rejects_symlink_parent_and_never_overwrites`、`ancestor_mutations_cannot_erase_or_relocate_private_state`。 |
| FR-011 至 FR-013 · 远程存储与账号 | [远程存储入口](../../src/storage/remote.rs)、[账号](../../src/storage/accounts.rs)、[官方授权](../../src/storage/accounts/oauth.rs)、[版本与共享](../../src/storage/remote/advanced.rs) | 本地模拟服务覆盖[云存储传输、恢复和共享](../../src/storage/remote/cloud/tests.rs)及显式 FTPS。账号授权使用测试代理。 |
| FR-014、FR-015 · 密码位置与恢复 | [密码位置入口](../../src/storage/remote/content.rs)、[内容操作](../../src/storage/remote/content/operations.rs)、[密钥与解锁状态](../../src/storage/accounts/content.rs)、[上传任务](../../src/storage/accounts/uploads.rs) | `keys_survive_restart_but_unlocks_are_context_and_authorization_owned`、`protected_uploads_bind_tasks_endpoints_versions_and_confirmed_offsets_across_restarts`、`independent_upstream_node_vectors`、`corruption_truncation_reordering_cancel_and_io_failure_preserve_target`。 |
| FR-016 至 FR-018 · 设备、临时监听与官方信令 | [设备](../../src/network/peer/devices.rs)、[传输](../../src/network/peer/transfer.rs)、[归档](../../src/storage/archive.rs)、[监听器](../../src/network/listeners.rs)、[管理权限与 Pro 门控](../../src/management/server.rs) | `discovery_filters_match_the_upstream_local_networks`、`protobuf_prelude_and_paths_match_frozen_fsar_v2`、[官方信令转发与清理测试](../../src/network/peer/official_signaling.rs)。真实客户端互传和 MCP 监听场景依据实现。 |

## 验证记录

| 本机命令 | 结果 |
| --- | --- |
| `cargo test --locked --all-targets` | 94 通过，3 忽略，0 失败 |
| `cargo test --locked --all-targets --features pro` | 93 通过，3 忽略，0 失败 |

三项忽略用例是跨实现比对用的测试桥接入口。普通版比 Pro 多一项针对普通版官方存储授权门控的测试。
上述测试使用临时目录、测试向量或本地模拟端点。配套 Web 制品实测、真实服务商、真实客户端互传和其他设备未纳入本次验证。

[upstream.lock.json](../../upstream.lock.json)记录管理协议 v1 以及普通版和 Pro 的 JS/Wasm 制品来源与摘要。
它提供配对验证所需的版本依据。
