# CatDesk R12 网络访问收敛及验收清单

版本：1.5.3-R12 / Build 1027，API V1.3。基线 f83fe4226cb7d39dca71d22377270475cf700423（#76 已成功编译、执行专项测试和打包，发布跳过）。本轮仅 NET-01～NET-10，保留既有软件/硬件采集、上报频率、私有服务和更新架构，不发布 Stable。

## 1. 实施记录

| ID | 实施 | 验收要点 |
|---|---|---|
| NET-01 | 移除 common.rs 公共 IPv6 STUN 请求，启动仅在启用 IPv6 打洞时做本地 UDP 路由判断。双向 WebRTC 禁用；构建时清空默认及已保存 ICE 服务器使用路径，拒绝隐式 WebRTC endpoint。 | 启动和收到旧客户端 WebRTC offer 均无四个外部 STUN 请求；正常 TCP/P2P/relay 回归 |
| NET-02 | Client::_start 在连接前拒绝 @public 和已解析的 other_server。 | 未发起官方 ID DNS/连接 |
| NET-03 | 同样拒绝所有 ID@server，包括私有服务器别名；普通 ID、直接 IP、明确的域名:端口连接保留。控制和被控两端 Relay 最终连接前检查精确域名与 21117 端口；被控端提前拒绝不符的 relay 请求。 | 私有 ID、Relay、LAN、文件、终端、端口转发回归；其他中继域名/IP被拒绝 |
| NET-04 | 固定 common API/custom server 与客户端 rendezvous 返回值（不信任旧 IPC 列表）；Windows 构建时改写 hbb_common Config 的默认列表及两个获取函数，取消官方、持久化、文件名服务器回退。 | 任意旧配置仍固定私有服务器；no-register 语义保留 |
| NET-05 | Managed 更新 HTTPS-only，最多10次重定向且每跳严格验证精确域名、443端口、无用户凭据。manifest 包 URL 继续限制本仓库路径与 MSI；manifest 读取64KiB+1上限。官方旧版元数据/下载入口拒绝。 | GitHub 直连与 gh 备用真实下载、TLS、非法重定向测试，SHA256原验证不变 |
| NET-06 | Windows 通用 post_request/post_request_with_status/http_request_sync 以及 Flutter HTTP 服务禁止访问；保留八条严格 API POST 白名单。角色切换登记原签名继续使用，纳入 Token、严格 TLS、禁止重定向，独立401/403/429冷却，不共享跨runtime连接池。 | 正常心跳/审计/软件上报，旧后台不支持可选角色切换不影响核心遥测 |
| NET-07 | Windows 构建时自动 DNS 别名转换 ipv4_to_ipv6 直接返回原地址；query_nip_io 明确失败，不向 nip.io 解析。 | IPv6-only 网络连接/私有中继回归；不保证纯IPv6访问IPv4字面量 |
| NET-08 | 禁用 Telegram bot 读取/配置/发送、OIDC入口、通用账号/地址簿 HTTP、服务端录像上传；本地 TOTP、本地录像、可信设备保留。 | 旧配置及隐藏入口均无外部请求 |
| NET-09 | 隐藏 Windows 官方帮助更新卡、powered 链接、官网/隐私链接、Telegram UI；移除根模块官方 API 回退与公共 STUN 实现。非Windows兼容、许可证、注释、测试和构建网址保留，不追求二进制字符串清零。 | Windows UI 和官方更新路径回归 |
| NET-10 | 本文固定目的地址与条件清单；构建脚本精确替换锁定依赖11处，--check 幂等校验，Windows build.rs 未应用策略拒绝构建；CI 新增两组网络测试和变更 Flutter 文件 analyze。 | CI 八组共35项专项测试函数，实机抓包验收 |

## 2. 固定网络目的地

| 目的地址 | 协议/端口 | 触发 |
|---|---|---|
| rustdesk-server.catmak.name | TCP 21115 / TCP、UDP 21116 | NAT、在线查询、注册、协调 |
| rustdesk-relay.catmak.name | TCP 21117 | 需要中继时 |
| rustdesk-api.catmak.name | HTTPS 443 | 严格认证 API |
| github.com | HTTPS 443 | CatDesk 自有 Stable manifest及本仓库MSI |
| gh.catmak.name | HTTPS 443 | GitHub 更新失败时备用 |
| release-assets.githubusercontent.com | HTTPS 443 | GitHub Release 重定向 |
| objects.githubusercontent.com | HTTPS 443 | GitHub Release 兼容重定向 |
| github-releases.githubusercontent.com | HTTPS 443 | GitHub Release 兼容重定向 |

自动更新 URL: https://github.com/onecat/rustdesk/releases/download/managed-update/stable.json （附 managed_check 参数）；备用为 https://gh.catmak.name/ 加原始 URL；正常周期6小时、首次120–600秒、失败30分钟不变。合法GitHub CDN实际重定向须实机核验；后续 GitHub 域名变化需维护白名单。更新的系统/环境代理行为保持原设计。

条件访问：配置的HTTP/SOCKS/系统代理及系统DNS；私有 ID/Relay 可选 WSS /ws/id、/ws/relay（默认443，原自定义端口保留，旧 API 配置不可将其降级为明文 ws）；局域网UDP21119广播及回应、TCP21118直连监听、127.0.0.1诊断；P2P 协商得到的设备 IP/端口；用户明确提供的IP或域名:端口及端口转发/RDP目的地。此为应用网络策略，不是阻断所有任意IP的系统防火墙。可选本地 IPv6 route probe 仍以 2001:4860:4860::8888:53 调用 UDP connect 选路，不发送DNS查询或UDP负载；默认不启用。OS、驱动、DNS、证书验证、用户主动浏览器行为及未审计第三方二进制间接流量需抓包区分。

严格API：heartbeat、sysinfo、sysinfo_ver（保留但普通私有服务器不调用）、audit/conn、audit/file、audit/alarm、inventory/software、switch-grant。全部固定 HTTPS443、Bearer Token、禁止跳转及匿名/明文/通用TCP代理回退。角色切换接口需后端兼容2xx JSON（accepted、可选server_time），缺失时普通心跳和软件/硬件不受该接口独立401/403/429影响。服务端部署、账号CLI、旧录像上传等通用API不再可用。原心跳15s/3s、遥测60s、资产24h/10min、软件24h保持。无新增常驻线程或依赖。

## 3. 不应发生的自动访问

rs-ny.rustdesk.com、admin.rustdesk.com、api.rustdesk.com/version/latest、stun.cloudflare.com:3478、stun.l.google.com:19302、stun.antisip.com:3478、stun.nextcloud.com:443、自动生成的 *.nip.io、api.telegram.org、官方 RustDesk release metadata/download、非允许的更新重定向域名。原上游子模块Git引用和许可证不更改；构建依赖URL仍存在并仅用于开发/构建。非Windows页面、旧功能的不可达源码及测试示例可能含这些字符串，不能仅以字符串是否出现判断是否访问。

## 4. 构建与验证

锁定 hbb_common fae47e024dd83cef6aaecde0aa7d11731df11649，不修改上游仓库或依赖版本。scripts/managed_network_policy.py 在当前工作区精确应用11处替换，重复运行不重复修改，源文本不符则失败。Managed Windows CI checkout 后执行脚本及 --check；build.py Windows 路径自动应用；手动 cargo build/test 前先执行 python scripts/managed_network_policy.py。build.rs 在 Windows 目标构建时调用 Python --check 完整校验所有11处替换，不再仅检查标记；build.py 的 Windows --skip-cargo 被拒绝，以避免打包未应用策略的旧二进制。工作区子模块会显示修改，禁止误提交/更新上游。不要复用未打补丁的 --skip-cargo 制品。

修复后静态读回确认了11处锁定原始文本及替换块的唯一性/幂等性；新增 cross-server/relay、固定 ID 与空 STUN 默认、重定向测试，CI 8组共35个专项测试函数配置，不等于已执行通过。保留原30项测试及发布门禁。此报告触发新的 Windows 测试构建。

必要实机验收：安装/便携、启动空闲及完整软件资产首次上报、正常私有远程直连和强制中继、局域网发现/直连、文件/终端、可选WebSocket、旧客户端WebRTC offer、IPv6-only、升级自旧客户端且携带旧账号/代理/TOTP配置、自动和手动更新及备用下载、非法重定向拒绝、角色切换后端联调。用 DNS 与连接抓包确认上述禁止目标无自动访问；分别记录操作系统与 CatDesk 进程网络活动。当前未完成新 Windows CI、生产服务端联调或实际抓包；不声称所有间接依赖/二进制地址已穷尽，不判定整体验收通过。Stable保持R10。


## 5. 专项 Review 后修订

- 固定 ID 查询列表覆盖旧 IPC 的设备改名路径；固定服务器使用现有同一公钥，不接受文件名或旧 IPC 公钥覆盖。控制端只读取一次 other_server 快照，在提交 Relay 协商请求前就检查目标；被控端直接执行固定 Relay 校验（大小写一致性），拒绝其他地址。
- 无 STUN 时 IPv6 路由刷新前清理旧地址，失败不再发布过时地址。旧客户端仅提供 WebRTC offer 时尝试正常私有 Relay 回退，不创建 ICE 任务；该兼容场景仍需实测。
- 私有域名的 WebSocket 强制 WSS；使用固定 ID/Relay 主机决定自定义端口和路径，不受旧持久化 API 或服务器配置影响。
- Managed manifest 初始请求限制本仓库路径，安装包每次初始请求也验证 HTTPS/域名/端口；逐跳重定向约束不变。
- 既有会话备注使用 /api/audit/conn，原账号可用性判断及本地备注保存不变；改走严格 Token 请求，短生命周期 runtime 不共享连接池，空 URL 不创建线程。
- 构建完整校验11处补丁及禁止 Windows --skip-cargo；复核锁定依赖4个文件的原文匹配与替换幂等性。CI 增加被控端 Relay 验证测试到专项门禁（8组35项）。

详见 [网络收敛专项 Review](managed-1.5.3-R12-network-review.md)。修正版尚未通过 Windows 编译、实机兼容与网络抓包，不判定整体 Review 通过。
