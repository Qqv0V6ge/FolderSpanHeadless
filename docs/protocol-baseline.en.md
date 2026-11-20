# Protocol baseline

Upstream `ab581881cdea14404482a63c8bb06cb84bf54da8` with Pro `7f434177b3c816bd602e65bcabb47a7d56f2e164`.

The pinned `WebUiConstants.kt` implements **v1**; its OpenSpec management specification says v4. Rust follows the source version.

Messages contain a four-byte big-endian JSON-header length, a UTF-8 JSON header, then binary body bytes. Limits: 32 KiB header and 1 MiB body. Header defaults match `WebUiWireHeader`; unknown fields are ignored. The first WebSocket message authenticates the token. Subsequent messages support requests, cancellation, heartbeats, and correlated successful/failed replies.

Commands use `/api/web-ui/platform/` over WebSocket. HTTP body routes require `X-FolderSpan-WebUi-Session` and `X-FolderSpan-WebUi-Version: 1`. Cookies alone cannot authorize access. Obsolete session/files/events entry points return 426.

Limits: 16 sessions, 32 requests, 64 resources and 32 events/callbacks per session, a 60-second resource lease, 12-hour idle expiry, and 20-second heartbeat interval. Disconnect releases the session. Cancelled writes must not be automatically replayed.

Pro login responses advertise `officialSignalingGateway`. Web manages official-room signaling through `/devices/official-signaling/open`, `read`, and `write`, and uses the shared resource release endpoint. The bridge accepts the fixed WSS gateway and the JVM's signed request headers. Text frames are limited to 64 KiB.

`FOLDERSPAN_WEB_UI_ALLOWED_ORIGINS` retains the upstream semantics: unset means `*`; empty means same-origin only; otherwise use a comma-separated allowlist. Host validation remains mandatory, and CORS echoes only an allowed Origin.
