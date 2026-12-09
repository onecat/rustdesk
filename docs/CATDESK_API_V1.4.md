# CatDesk API V1.4 — 客户端配置管理（R13 部分实施候选）

基线 R12 ef33b340，R13 / Build 1028。Stable 不变。本分支未验收，不可发布或部署到生产。

## 心跳扩展

保持原 HTTPS443、精确八条路径、Bearer Token 和其他接口不变。R13 Windows 空闲 API 心跳为 300 秒，活动会话为 3 秒；内部同步检查仍为 3 秒。
服务端心跳响应：{"get_config":true} 或 {"set_config":{"request_id":"10001","options":{"view_style":"adaptive","scroll_style":"scrollbar","image_quality":"balanced"}}}。
请求 ID 1–64 ASCII 字母、数字、连字符或下划线；每次最多32项及8KiB（解析后紧凑编码）。只允许已登记的目标值，不支持切换、命令、脚本、任意 key。
客户端下次可用心跳追加 client_config（当前实际可读取的设置）及 config_result（request_id、success、options 或 error/failed_option）。回执未确认则重发；服务端收到并持久化回执后返回 {"config_ack":"10001"}。服务端收到 client_config 后停止发送 get_config:true（有效 JSON 响应中缺省/布尔 false 即确认该读结果；无效类型不确认）；无任务时省略字段。每设备仅允许一个待处理修改，服务端持久化、授权、有效期、审计及幂等存储。重复结果不得重复记账。客户端最多一个按需阻塞 I/O worker（复用已有 Tokio runtime，无新定时器或外部请求），结果仅在内存；同设备上一次确认 ID 有界缓存。重启后按当前值比较，无跨重启 exactly-once 保证。

## 首批字段及实际范围

- view_style: adaptive/original
- scroll_style: scrollauto/scrolledge/scrollbar
- image_quality: balanced/best/low（custom 可读取，不下发）
- display_scope: current_user_defaults / unavailable；默认显示仅影响使用默认值的新会话，不覆盖单独 peer 设置或运行中会话。
- tcp_punch_enabled、udp_punch_enabled、ipv6_punch_enabled：用户配置开关，不等于实际直连结果；用户不可用时 null。
- disable_udp、use_websocket、id_registration_transport (udp/tcp/wss，配置推导，并非连接状态)、webrtc_enabled、id_server、relay_server、api_server（未登记时 null）、managed_auto_update_enabled（安装状态和定制更新开关推导）只读。
- 仅非提升权限、非 SYSTEM 的便携主进程能读写本用户现有 _default.toml；安装版及非主进程显示字段 null、写入 permission_denied。不得使用 SYSTEM 路径或猜测用户目录冒充成功。安装版真实登录用户配置 IPC 适配、其他普通偏好和语言的作用域尚未实现，属于未完成验收项。
- 批次先完整检查白名单和类型，再使用与现有配置存储一致的同目录临时文件及替换方式单次写入并读回核验。保留其他 TOML 字段；损坏/超限文件不覆盖；相同值不写入。保存失败尝试返回实际值。只串行化便携主进程 GUI/远程操作，跨进程并发仍需进一步验证。
- 错误：invalid_request、unsupported_option、invalid_value、locked_option、permission_denied、save_failed、verify_failed。无可关联的合法 request_id 时忽略。
- 旧 strategy 入口额外禁止本接口管理的显示键及网络传输开关，不把原有设备权限策略功能替换成显示配置；其既有广泛策略兼容性与完全统一白名单之间仍有待明确的设计冲突。新接口不使用该入口。
- 共享 Token 不能证明设备身份；管理端需独立管理员权限和设备归属检查，只允许低风险配置。客户端不开放凭证、密码、访问权限、TLS 或任意设置。
- 设备 ID/UUID/URL 变更和停用清理结果、取消尚未写入的 worker；不能撤回已完成的文件写入。未完成 worker 保留句柄防止无限并发。

## 实施与验收状态

本提交是客户端候选的部分实施，不声称方案全部完成。专项测试加入 Windows CI，尚未执行确认。生产 API 后端源码未定位到可访问的仓库（onecat/api 为无关服务），未实施后台任务/权限/审计或联调。没有 Windows 实机、服务器部署权限和性能基线；服务模式、跨进程并发、旧端兼容、CPU/内存/网络及完整回归均未验收。R13 工作流仅触发候选构建，现有发布条件仍不允许 R13 晋升 Stable。全部通过后才可宣布实施完成。

## 首轮静态复核修正

- 在 worker 执行前、配置写入前和返回结果前重新核对 ID/UUID/API/停止状态；每次现有同步 tick 检查 ID/URL，不新增轮询。取消只尽力阻止尚未发生的写入，不能原子撤回已经完成的写入。
- 对预序列化体积再次限制，拒绝非法 TOML 或非字符串配置；补充旧策略禁止直接写语言及自动更新键、重复回执、错误格式和超限测试。
- 继续保留第一批的阻塞项；未通过实机验收或确认 CI 测试执行，Review 不判定通过。

## 第二轮限定范围 Review 修正

- 旧 strategy 失败不推进 modified_at，但不再跳过独立的 V1.4 回执及请求；非法 get_config 类型不清除待上报快照。
- 对同时读写任务丢弃旧快照，防止写入过程中发送旧值。配置文件写入使用已限制大小的同一序列化字节及同目录临时文件，失败时尽力清理，实际替换前再次检查身份与源配置，发现并发变化则拒绝；仍不是跨进程原子 CAS。新增失败清理、取消及非法读取标志测试。
- 此次只修复现有三项配置管理的直接缺陷，不扩展配置白名单、安装版 IPC 或生产后端。编译和实机验证未完成。


## R13 硬件资产补充：网卡型号及制造商

在 V1.2/V1.3 已有 POST /api/sysinfo 的 asset_inventory.dynamic.network_adapters[] 中追加两个可选字段。schema 仍为 1，原 index/name/type/mac_address/ipv4/ipv6 字段及默认网关保持不变。

| 字段 | JSON 类型 | 来源及语义 |
|---|---|---|
| model | string/null | Windows IP Helper 的 IP_ADAPTER_ADDRESSES_LH.Description，系统登记的适配器描述/型号，与 name（FriendlyName，接口别名）不同；虚拟接口可能返回虚拟设备描述 |
| manufacturer | string/null | 以当前适配器 AdapterName GUID 匹配连接注册表 PnpInstanceID，读取 PnP CM_DRP_MFG 制造商属性；不是 MAC OUI、驱动提供商或名称推断 |

示例（仅展示 network_adapters 中的一项）：

```json
{
  "index": 12,
  "name": "以太网",
  "model": "Intel(R) Ethernet Connection I219-LM",
  "manufacturer": "Intel",
  "type": "Ethernet",
  "mac_address": "02:11:22:33:44:55",
  "ipv4": ["192.168.1.100"],
  "ipv6": []
}
```

- 两字段均允许 null；GUID/设备映射不存在、访问失败、未知占位值、超长或未解析资源字符串时不猜测。缺失不代表网卡不存在。旧客户端可不含字段；后台保留最后已知值并区分未知。
- 仅原动态资产 worker 每 24 小时及既有主动刷新时读取；不增加 WMI 查询、依赖、线程、轮询、HTTP 请求机制或外部访问。基础 IP/MAC 遥测仍使用原字段及路径，缓存改为 300 秒。
- 每次最多原 64 个适配器，额外字符串及本地读取有界，继续遵循原动态组 64 KiB 上限及变化上报/退避规则。设备实例 ID 只用于本机匹配，不上报。
- Windows 10/11/Server、物理/虚拟/VPN 多网卡、缺失制造商及服务/便携模式需专项测试；代码及文档已更新，Windows 构建和实机联调尚未确认通过。

## R13 低频采集与空闲心跳策略（Windows）

以下参数覆盖 V1.1–V1.3 对应的 Windows 周期约定；旧版本历史文档不追溯修改。

| 项目 | R12 | R13 |
|---|---:|---:|
| 静态硬件资产正常刷新 | 24 小时 | 24 小时 |
| 动态资产正常刷新 | 10 分钟 | 24 小时 |
| 软件清单正常刷新 | 24 小时 | 24 小时 |
| 基础遥测共享缓存 | 60 秒 | 300 秒 |
| 空闲 API heartbeat | 15 秒 | 300 秒 |
| 活动会话 API heartbeat | 3 秒 | 3 秒 |
| 内部同步任务检查 | 3 秒 | 3 秒 |
| 硬件主动刷新最短启动间隔 | 60 秒 | 60 秒 |
| 静态/动态失败重试 | 1 小时 / 10 分钟 | 1 小时 / 10 分钟 |
| sysinfo 失败重试限制 | 120 秒 | 120 秒 |

- 首次同步仍由原 3 秒内部 tick 启动，首次资产采集不等待 24 小时；采集成功后按原单调时钟计划刷新，失败保留原退避。软件初始 60 秒延迟、24 小时计划与缓存重发规则不变。sysinfo 与软件上传仍独立于空闲 heartbeat 门控。
- 遥测仅在 sysinfo/heartbeat 使用时检查共享缓存，IP/MAC、uptime、service_running 等值可能滞后约 5 分钟；动态资产中的卷空间、完整网卡列表及默认网关正常周期为一天，可由原 sysinfo 响应请求刷新。没有新增轮询、线程、接口、网络探测或持久化文件。ID 服务器注册/保活、P2P、Relay、自动更新及审计机制不变。其他平台维持原心跳参数。
- 活动会话在下一次内部 tick 绕过空闲门控；实际发送还受同步 HTTP 耗时、认证及限流冷却影响。首次启动、停止后恢复同步、ID/API URL 变化及最后一个会话退出时，在下一次可用内部 tick 额外尝试一次心跳，不等待 300 秒；其失败仍遵循现有发送节奏及冷却，不增加重试循环。后续空闲仍为 300 秒，非实时在线证明。
- 后台上线前应按客户端版本区分心跳阈值：R13 建议 last_seen 离线超时 900 秒、配置任务有效期 1800 秒；这些是后端建议参数，尚未部署。空闲下发最长常规约 300 秒（另有调度及网络延迟），回执再等待一轮，通常不超过约 600 秒；失败重试、离线或冷却可能更久。软件清单仍不能绕过原 24 小时上传/扫描限制。原 disconnect 在活动会话保持 3 秒节奏。
- 理论全天在线且空闲时 heartbeat 从 5760 次/日降至 288 次/日（95%），动态正常周期刷新从 144 次/日降至 1 次/日（99.3%）；内部唤醒频率不变，实际 CPU、内存及网络流量收益需实测。
- 新增周期边界、主动刷新、失败退避、活动会话及缓存专项回归测试，复用现有 Windows CI 套件；尚未确认编译、实机或后端联调通过。不得据此宣布 R13 整体验收通过。
