# CatDesk R12 — NET-01～NET-10 专项 Review

基线：f83fe4226cb7d39dca71d22377270475cf700423（#76 成功）；网络收敛初版：3444cffb6a3f6b1a3aa26db7dfe917cf15a73aee（#77）。仅审查本轮网络收敛变更和直接影响的连接、IPC、更新、HTTP、构建及测试路径，不扩大采集范围或改变发布策略。

## 发现与修复

| ID | 优先级 | 问题 | 修复 |
|---|---|---|---|
| NET-R01 | P1 | 修改设备 ID 仍通过旧服务 IPC 获取可能包含其他服务器的列表；固定主机仍可能使用文件名/IPC 提供的非配套公钥 | IPC 列表固定私有 ID 域名；既有私有公钥提取为共享常量，底层 get_key 与配置一致 |
| NET-R02 | P2 | 本地 IPv6 探测失败可能继续返回旧网络地址 | 新探测开始前清除旧地址，仅成功且有效地址才重新记录 |
| NET-R03 | P1 | 跨服务器校验与使用时重复读取可变 other_server；Relay 直到连接前才校验，可能先发送非允许的中继协商请求 | 读取并校验同一快照；中继请求协商前校验，保留最终连接校验；被控端直接使用统一域名校验，避免额外大小写不一致 |
| NET-R04 | P2 | 禁止 WebRTC 后，旧控制端仅发送 WebRTC offer 时可能得到空 ICE answer 且未建立 TCP/Relay | 这种请求尝试私有 Relay；不创建 WebRTC answerer；保留常规 TCP/UDP 路径 |
| NET-R05 | P1 | WebSocket 仍可能依据旧 API 配置降级为 ws；自定义端口归属判定使用旧文件名或配置服务器 | 锁定子模块的映射以私有 ID/Relay 域名为准，域名 WebSocket 固定 WSS；保留已有自定义端口 |
| NET-R06 | P2 | 更新初始请求未完全复用新 URL 校验，manifest 主线路此前仅限制 github.com 前缀 | manifest 初始 URL 限本仓库 release 路径，安装包初始请求及重定向均验证 HTTPS、域名及端口 |
| NET-R07 | P2 | 禁止通用 HTTP 后，既有会话备注的 /api/audit/conn POST 会被误阻断 | 改走已有严格 Token API，保留原可用性判断、字段与本地备注；空 URL 不创建线程，短生命周期 runtime 使用独立非池化 HTTP 客户端 |
| NET-R08 | P1 | build.rs 仅检查个别标记，无法证明所有依赖补丁生效；--skip-cargo 可能打包旧二进制 | Windows 目标构建调用 Python --check 校验全部11处替换；Windows build.py 拒绝 --skip-cargo；增加被控端 Relay 回归测试 |

修复提交：1d28e7e9、c876cd81、80718ad0、46b16fca、17a46669、2399a444、7c227063、9175073f、5d956532、169ed40e、dd2af3f4、10bf892b、f22fecba4。

## 修复后自检

- 从 GitHub 读回修改后的源码；逐一核对锁定 hbb_common fae47e024dd83cef6aaecde0aa7d11731df11649 中 config.rs、webrtc.rs、socket_client.rs、websocket.rs 的11处原文与替换内容；顺序应用后每处新文本唯一、旧文本消失，再应用不会重复修改。
- 固定服务器和公钥、旧 IPC、同一 peer 快照、Relay 前置及最终检查、旧 WebRTC 回退、IPv6 缓存失效、WSS、更新初始/跳转验证、审计备注严格 API 及 runtime 隔离、Windows 完整构建门禁均已读回检查。
- CI 保留原34项专项测试配置，新增执行被控端 Relay 验证，共8组35项（配置数量，非已执行通过数量）。未增加运行时依赖或常驻线程；保持软件24小时、资产24小时/10分钟、基础遥测60秒及原心跳、更新频率。API V1.3 仍八条路径，不增加新接口。
- 已同步 CATDESK_FEATURES.md、CATDESK_API_V1.3.md、managed-1.5.3-R12-network-policy.md。
- #77 为 Review 前源码；检查时 Windows job 正在安装 vcpkg 依赖，不能用它验证本轮修复。此报告触发新测试构建。未在当前环境执行 Windows 编译、真实连接、生产 API 联调或网络抓包。静态读回未发现其他明确阻断项，不判定整体 Review 通过。
- 兼容取舍：Windows 构建需 Python 完整策略检查；不允许 --skip-cargo 复用未经验证的二进制；旧 WebRTC 仅支持尝试私有 Relay 回退；纯 IPv6 到 IPv4 字面地址不再依赖 nip.io；会话备注仍需原账户可用条件，未重新启用账号功能。更新 CDN、私有 WSS/自定义端口、中继、旧客户端兼容、角色切换和备注后端均需实机验证。Stable R10 不变，不发布 R12。
