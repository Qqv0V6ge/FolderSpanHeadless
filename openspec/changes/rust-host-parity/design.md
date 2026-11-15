# 设计

Tokio + Axum + Rustls 提供同端口 HTTP/HTTPS 和 WS/WSS。每个登录令牌拥有独立资源表、缓存、审批回调和取消信号。管理命令使用 4 字节大端头长 + JSON 头 + 二进制正文；大块正文使用现有 HTTP 路由。

文件打开逐级使用目录句柄并禁止跟随符号链接，重命名使用不覆盖目标的系统调用。凭据只保存 SHA-256 哈希；RSA/TLS 身份独立持久化。POSIX record lock 与 JVM FileChannel.tryLock 使用相同锁域。

默认状态位于系统数据目录下 FolderSpanHeadlessRust。即使使用自定义数据目录，也同时获取原 JVM 数据目录的 instance.lock。无旧状态迁移。

网络协议、云盘、设备帧传输、监听回调、续传、历史版本和内容加密必须逐项实现和互通；NFS v4.0 不得用仅支持 v3 的库替代。当前进度以 tasks.md 和 docs/capability-matrix.md 为准。

Web 使用固定上游普通版源码构建外部 JS 制品，生成逐文件 SHA-256 清单；Pro 仅固定基线，不把 Pro 源码或凭据带入发行包。便携打包只消费已校验制品。
