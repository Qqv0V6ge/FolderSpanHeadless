# 能力与验收矩阵

当前宿主基线为普通上游 `4a65f1e7` 和 Pro `7f43417`。此前的双宿主协议对照、六类浏览器流程和六目标验收采用普通上游 `860e821f` 与 Pro `84aefe76`，Windows arm64 运行按用户确认豁免。交付使用 0.1.0 便携预览包。

逐路由、来源行号及固定源码摘要见 [routes.json](../compatibility/routes.json)，实际命令、设备和阶段证据见 [verification.md](verification.md)。浏览器结果见 [browser-acceptance.json](browser-acceptance.json)。

| 能力 | 验收结果 | 证据与固定行为边界 |
| --- | --- | --- |
| 独立 Cargo/OpenSpec、固定普通/Pro 源码、外部 Web | 通过 | 普通版与 Pro Web 独立校验，两套均绑定 FolderSpan 提交，Pro 制品另绑定 Pro 提交 |
| HTTP/HTTPS、WS/WSS、CLI、管理协议 v1 | 通过 | 同端口、默认 12043、默认字段、错误版本、头/正文容量、管理密钥离线轮换；保留与文档 v4 的差异 |
| Host/Origin/CORS、显式令牌、资源隔离 | 通过 | 来源与重复头拒绝；跨会话句柄和私有路径拒绝 |
| 请求、审批、取消、过期、断连、退出 | 通过 | 共用套件验证并发审批、容量恢复、资源槽位、事件溢出、租约和释放；不自动重放不确定写入 |
| 本机文件、元数据、目录、权限、范围读写 | 通过 | Unicode/尾部空白、5 GiB 范围、冲突、符号链接/重解析点、私有祖先保护；固定扩展名筛选、所有者属性、目录和只读文件时间戳有专项回归；Linux/macOS 逐级句柄，Windows NT 原子不覆盖重命名 |
| NONE/Zstd、有界临时流 | 通过 | JVM/Rust 双向交叉解码，空流/边界/多块；截断和尾随拒绝有回归 |
| RSA/TLS 身份与签名 | 通过 | 持久化、ALPN、指纹、签名正反例及跨平台默认回归 |
| Pro 官方房间信令 | 本机合成对端通过 | Pro 宿主宣告固定官方网关，验证签名请求头，以会话句柄转发 WSS 文本帧。只经 HTTPS 或真实本机回环接收凭据。旧直连邀请能力声明已随 JVM 移除，设备证书及固定指纹拨号接口仍可用。 |
| JVM/Rust 实例互斥 | 通过（含豁免） | Linux x64、macOS arm64/x64、Windows x64 双向系统锁及释放；Windows arm64 未运行 |
| FTP/FTPS | 共用契约通过 | 主动/被动、六种编码、Unix/DOS LIST、分页/流/复制/移动/取消；FTPS 保留 JVM 有效期和主机名策略，不新增 CA 链拒绝 |
| SFTP v3–v6 | 共用及真实协议服务通过 | Apache SSHD 八组、OpenSSH 主机证书十八组；指纹审批、known_hosts、密码/私钥、逐级 lstat、证书用途/主机名/有效期/签名/固定 |
| SMB 2/3 | Samba/JVM 对照通过 | 五种方言、签名、复制/移动/元数据/流与重解析点保护；强制加密共享在固定 JVM/Rust 均拒绝，DFS 不跟随 |
| HTTP 目录 | 共用契约通过 | 同源/根边界、HTML/Unicode、分页、只读、有界下载与重定向凭据保护 |
| WebDAV | 共用契约通过 | Basic/Digest/Token、自定义头、XML、COPY/MOVE、流式上传、取消和不确定结果保护 |
| S3 | 共用契约通过 | SigV4、会话令牌、分页、目录标记、范围/分片流、先复制后删除与取消 |
| NFS v3/v4.0 | Ganesha/JVM 对照通过 | 原生 RPC/XDR、AUTH_SYS、分页、短写/COMMIT/verifier、续租、取消和正常 CLOSE；保留 sync=false，专用复制/空目录操作不支持；不声称 Kerberos 或断电耐久性通过 |
| Nextcloud/Seafile 授权 | 共用契约通过 | 身份、凭据、刷新/撤销、取消/过期/容量；Nextcloud JS/Wasm 实际授权页、连接、根列表、建删目录、撤销通过 |
| Nextcloud 文件及高级操作 | 共用契约通过 | 账号/实例/根/稳定 ID、分页、WebDAV、历史/分享、旧分类清单直接读取守卫；支持加密历史元数据 TAR 批量读取及逐文件回退；保留上游路径裁剪并拒绝裁剪后 ID 不符的读写 |
| Seafile 文件及高级操作 | 共用契约通过 | 账号/资料库令牌、分页、空白名、文件服务凭据隔离、历史/分享；保留不支持复制/专用空目录删除及跨目录移动的源行为 |
| Google Drive/Dropbox、官方 Pro 授权 | 共用合成服务契约通过 | PKCE/权限/身份、刷新撤销、文件/续传/历史/分享；普通版关闭，Pro 仅构建期获准 HTTPS 代理；未使用生产代理或真实账号 |
| 续传、历史版本、原生分享 | 四家云盘共用契约通过 | 任务/身份/连接/源版本绑定、重启恢复、查询不确定提交、校验和保留证据、分享补偿 |
| 内容加密、密码位置、逻辑视图、私有任务 | 共用契约及格式互通通过 | FSPANENC/FSPANKEY/FSPANCAT/FSPANVLT/FSPANCMT 双向、认证历史、旧清单守卫、私有暂存、认证后原子发布和不确定恢复；密码仅 HTTPS 或真实本地 Runtime |
| UDP、设备 TLS、帧、直接传输 | 通过 | 信用/流上限、暂停、心跳、取消、结束和清理；JS/Wasm 与固定 JVM 双向 8 MiB 逐字节校验；快速结束后迟到 start 的回归通过 |
| FSAR v2、NONE/Zstd 归档和中继 | 通过 | 原生 JVM/Rust 四组合双向传输，中文目录/文件和空文件；路径边界、逐项审批、部分提交、后续帧排空、中继有回归 |
| 分享/MCP/设备监听、出站 HTTP | 通过 | 同端口 HTTP/HTTPS、loopback 默认、反向审批、正文/范围限制、端口复用、证书捕获/固定；分享下载、MCP 权限/禁用/停止均有浏览器验证 |
| JS/Wasm 六类浏览器流程 | 通过 | 登录引导、文件操作、Nextcloud、设备、分享、MCP、授权撤销；另在图形 Chrome 中用 Wasm 将固定 JVM 的中文目录保存为 ZIP，内容逐字节核验 |
| 六目标构建、行为、便携包 | 通过（含豁免） | 945e039：Linux x64/arm64-QEMU 各 132 项，macOS arm64/x64-Rosetta 各 131 项，Windows x64 130 项；Windows arm64 仅交叉构建；目标许可与内外摘要逐项核验 |
| 同条件性能比较 | 通过 | 同机 JVM/Rust 各五次交替，固定 JS、默认 JVM 堆、128 MiB 暖缓存范围读和 10 ms RSS 观察；原始样本见比较 JSON，不外推公网和云服务 |

运行边界：Linux arm64 使用 QEMU，macOS x64 使用 Rosetta，Windows arm64 没有运行环境。未验证生产云账号/生产授权代理、所有 NAS/服务器和全部硬件组合。固定 Web 在替换运行中的后端后曾出现一次异常页，已有“重启应用”操作恢复；同机设备需不同共享端口，重启后先重新添加对端再审批。
