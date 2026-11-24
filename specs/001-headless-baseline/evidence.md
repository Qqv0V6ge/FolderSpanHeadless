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
| FR-019 · 流式压缩 | [压缩入口与测试](../../src/management/compression.rs)、[管理分派](../../src/management/server.rs) | `roundtrip_truncation_and_trailing_frame` 验证 Zstandard 往返、截断和尾随数据。直通与句柄流程依据实现。 |
| FR-020 · 命令、数据与会话限制 | [协议分流](../../src/management/wire.rs)、[HTTP 管理入口](../../src/management/server/http.rs)、[管理连接](../../src/management/server/websocket.rs)、[会话](../../src/management/session.rs) | `kotlin_defaults_and_binary_roundtrip`、`malformed_and_over_limit_are_rejected`、`resource_ownership_capacity_and_release`、`event_overflow_closes_session`。 |
| FR-021 至 FR-022 · 文件查询与变更 | [本机文件与测试](../../src/storage/files.rs)、[授权集成测试](../../tests/managed_access.rs) | `non_utf8_directory_entries_report_an_issue_without_panicking`、`sparse_ranges_above_four_gib_preserve_u64_offsets`。未单独测试的操作以实现为依据。 |
| FR-023 至 FR-025 · 各协议能力、续传与账号 | [远程分派](../../src/storage/remote.rs)、[续传](../../src/storage/remote/resumable.rs)、[账号](../../src/storage/accounts.rs)、[各适配器验收场景](contracts/remote-storage.md) | `pinned_directory_vectors_filter_children_and_encode_paths`、`mount_portmapper_uses_tcp_mount_v3_and_rejects_unavailable_or_invalid_ports`、`explicit_ftps_checks_identity_and_encrypts_both_sockets`、`cloud_resume_tracks_offsets_never_replays_uncertain_commits_and_cancels_locally`、`expiry_permission_rejection_and_session_close_cancel_tickets_and_release_capacity`。 |
| FR-026 · 密码位置生命周期和暂存 | [密码位置入口](../../src/storage/remote/content.rs)、[暂存操作](../../src/storage/remote/content/stages.rs)、[逻辑视图](../../src/storage/remote/content/logical.rs) | `keys_survive_restart_but_unlocks_are_context_and_authorization_owned`、`cancelled_blocking_file_work_finishes_before_context_cleanup`。完整密码位置工作流依据实现。 |
| FR-027 · 监听及出站 HTTP | [监听器](../../src/network/listeners.rs)、[出站 HTTP](../../src/network/outbound_http.rs)、[宿主授权](../../src/management/server.rs) | 请求转发及流长度错误的场景依据实现。 |

## 验证记录

| 本机命令 | 结果 |
| --- | --- |
| `cargo test --locked --all-targets` | 94 通过，3 忽略，0 失败 |
| `cargo test --locked --all-targets --features pro` | 93 通过，3 忽略，0 失败 |

三项忽略用例是跨实现比对用的测试桥接入口。普通版比 Pro 多一项针对普通版官方存储授权门控的测试。
上述测试使用临时目录、测试向量或本地模拟端点。配套 Web 制品实测、真实服务商、真实客户端互传和其他设备未纳入本次验证。

[upstream.lock.json](../../upstream.lock.json)记录管理协议 v1 以及普通版和 Pro 的 JS/Wasm 制品来源与摘要。
它提供配对验证所需的版本依据。
