# 兼容基线

上游 `ab581881cdea14404482a63c8bb06cb84bf54da8`，对应 Pro `7f434177b3c816bd602e65bcabb47a7d56f2e164`。

源码 `WebUiConstants.kt` 的协议版本为 **1**；上游 `openspec/specs/headless-management-api/spec.md` 写作 v4。Rust 跟随源码，不把规范文字当成实现版本。

管理消息：4 字节大端无符号 JSON 头长，后接 UTF-8 JSON 头与原始正文。头最多 32 KiB，正文最多 1 MiB。默认字段来自 `WebUiWireHeader`，未知字段忽略。WebSocket 首条二进制消息为 auth；后续支持 request、cancel、heartbeat、reply、reply-failed。

命令路径在 `/api/web-ui/platform/` 下；文件等正文经 HTTP，并要求 `X-FolderSpan-WebUi-Session` 和 `X-FolderSpan-WebUi-Version: 1`。Cookie 不可代替显式令牌。旧 session/files/events 入口返回 426。

会话上限 16、并发请求 32、每会话资源 64、事件/回调 32；租约 60 秒，空闲超时 12 小时，心跳间隔 20 秒。WebSocket 断开释放整个会话。写入取消后不得自动重放。

Pro 登录响应公布 `officialSignalingGateway`。Web 经 `/devices/official-signaling/open`、`read`、`write` 管理官方房间信令，复用通用资源释放接口。只接受固定 WSS 网关和 JVM 约定的请求头，文本帧上限 64 KiB。

来源配置保留 `FOLDERSPAN_WEB_UI_ALLOWED_ORIGINS`：未设置为 `*`，空值只允许同源，非空逗号分隔为白名单。始终检查 Host 属于回环或本机广告地址，仅回显通过检查的 Origin。
