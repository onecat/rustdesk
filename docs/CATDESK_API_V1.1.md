# CatDesk API 接口规范 V1.1 — 设备信息扩展

日期：2026-12-08  
适用客户端：CatDesk 1.5.3-R10 / Build 1025 及后续兼容版本  
认证基线：CatDesk 1.5.3-R9 / Build 1024；[R9 API Token 实施说明](managed-1.5.3-R9-api-token.md)。  
功能基线：[CATDESK_FEATURES.md](../CATDESK_FEATURES.md)（API-01–11）。

本文是 V1.0 认证契约的增量规范，并提供两个变更接口的完整字段说明；其余四个接口的原有请求、响应及事件语义不变。生产 API 服务端不在本次客户端修改范围内。

## 1. 公共接口与认证

Base URL: `https://rustdesk-api.catmak.name`

所有六个接口均使用 POST、HTTPS 443，且请求携带：

```http
Authorization: Bearer <CATDESK_API_TOKEN>
Content-Type: application/json
```

| 路径 | V1.1 变化 |
|---|---|
| /api/heartbeat | 追加 11 项 CatDesk 遥测字段 |
| /api/sysinfo | 追加同样 11 项 CatDesk 遥测字段 |
| /api/sysinfo_ver | 保持 R9 契约；当前私有域名的正常同步流程不触发 |
| /api/audit/conn | 保持 R9 的连接审计数据结构 |
| /api/audit/file | 保持 R9 的文件传输审计数据结构 |
| /api/audit/alarm | 保持 R9 的告警审计数据结构 |

Token 通过 GitHub Actions repository secret `CATDESK_API_TOKEN` 编译时注入；更换 Secret 须启动新构建并重新部署。允许 64 个十六进制字符或 43 个无填充 Base64URL 字符（服务端应使用随机 32 字节密钥）。严格校验证书、精确目的地址白名单、禁止 HTTP 降级、重定向和匿名回退；这六个路径不使用 rendezvous raw TCP API 代理。客户端内置 Token 可被提取，因此仍需要服务端限流、授权和请求体限制，禁止记录真实 Token。

## 2. 新增公共遥测字段

以下字段由 Windows CatDesk R10 追加到 sysinfo 和 heartbeat 的顶层 JSON 对象。旧客户端可完全不发送这些字段，服务端必须兼容。R10 正常生成全部 11 个键；不可获取的可空字段为 JSON null，而不是空字符串、0 或字符串 "null"。

| 字段 | JSON 类型 | 示例 | 定义 |
|---|---|---|---|
| client_name | string | CatDesk | 产品名称 |
| managed_version | string | 1.5.3-R10 | CatDesk 定制版本；不是原 version |
| managed_build | integer | 1025 | CatDesk 构建号；不要从上游 ver 推断 |
| local_ip | string / null | 192.168.1.42 | 本机选定网卡的 IPv4；无可用地址为 null |
| mac_address | string / null | 02:11:22:33:44:55 | 与 local_ip 同一网卡的 MAC；不存在/全零/广播值为 null |
| arch | string | x86_64 | 当前客户端二进制的编译目标架构，不保证等同于宿主机原生架构 |
| os_build | integer / null | 26100 | Windows CurrentBuildNumber/CurrentBuild，读取或解析失败为 null |
| os_ubr | integer / null | 1234 | Windows UBR 补丁修订号；0 是合法值，读取失败为 null |
| uptime | integer | 86400 | 操作系统运行时长，单位秒，非客户端进程运行时长 |
| service_running | boolean / null | true | Windows SCM 查询到 Running 为 true，查询到其他状态为 false；查询失败（包括服务不存在或权限不足）为 null |
| installed | boolean | true | 沿用客户端现有 Windows 安装检测；找到预期安装 EXE 为 true，否则 false，不是对 MSI 注册状态的完整审计 |

约束：

- IP 优先使用系统默认网卡；不可用时选择可用 IPv4（私有地址优先、其次存在有效 MAC、再按地址排序）。排除环回、未指定、链路本地、组播、广播及 0/8 地址。默认网卡也可能是 VPN/虚拟网卡；local_ip 不等同于公网 IP，不保证是其他网段可达的地址。
- 不将网关或旁路由的 IP 当作本机地址，不将其他网卡的 MAC 与所选 IP 混用。
- 不主动查询公网 IP 服务。服务端若记录公网来源 IP，仅信任直接连接来源及已配置可信代理提供的转发信息。
- 遥测快照由原同步线程按需刷新，60 秒内复用，不新增后台线程、周期 HTTP 请求、CPU/内存/磁盘实时监控或网卡流量采集。变化在后续成功心跳更新；缓存和请求失败会影响时效。
- 示例数据仅用于说明格式，不代表任何实际设备的测量值。

## 3. POST /api/sysinfo

### 请求字段

| 字段 | 类型 | 说明 |
|---|---|---|
| id | string | RustDesk 设备 ID |
| uuid | string | 设备 UUID 的 Base64 编码 |
| version | string | 原 RustDesk 上游版本，例如 1.5.3 |
| hostname | string | 计算机名称；可能受合法设备名称配置覆盖 |
| username | string（可缺省） | 当前活动用户名；可能受合法设备用户名配置覆盖；无活动用户名时可能省略 |
| os | string | 原有系统信息描述 |
| cpu | string | 原有 CPU 描述、频率和逻辑/物理核心数 |
| memory | string | 原有内存总量描述，如 31.93GB |
| 第 2 节全部 11 个字段 | 同第 2 节 | R10 新增；旧版本可省略 |

已有可选配置字段（地址簿预置名称、标签、别名、密码、备注，设备分组、策略、用户名及设备名称等）依照原客户端配置行为，不因 V1.1 改名或改变语义；服务端不应把它们视为所有请求必填，也不应记录可能包含敏感信息的原始请求正文。

### 请求示例

```json
{
  "id": "123456789",
  "uuid": "<原有Base64编码UUID>",
  "version": "1.5.3",
  "hostname": "DESKTOP-EXAMPLE",
  "username": "example",
  "os": "windows / Windows 11 IoT Enterprise LTSC 2024 - 11 (26100)",
  "cpu": "Intel(R) Xeon(R) CPU E5-2660 v4 @ 2.00GHz, 2GHz, 32/32 cores",
  "memory": "31.93GB",
  "client_name": "CatDesk",
  "managed_version": "1.5.3-R10",
  "managed_build": 1025,
  "local_ip": "192.168.1.42",
  "mac_address": "02:11:22:33:44:55",
  "arch": "x86_64",
  "os_build": 26100,
  "os_ubr": 1234,
  "uptime": 86400,
  "service_running": true,
  "installed": true
}
```

### 响应

成功响应保持 HTTP 2xx，正文为原来的纯文本：

```text
SYSINFO_UPDATED
```

不得改成 JSON 对象或添加引号，否则原客户端不会将其识别为完成上报。原 `ID_NOT_FOUND` 文本语义不变；其他失败按原逻辑处理。首次成功上传后，通常在用户名、设备 ID、目的地址变化或服务器要求重新上传时再次提交；普通失败重试受原 120 秒上传间隔限制，不是每 60 秒强制重发 sysinfo。

## 4. POST /api/heartbeat

### 请求字段

| 字段 | 类型 | 说明 |
|---|---|---|
| id | string | 设备 ID |
| uuid | string | 原设备 UUID 编码 |
| ver | integer | 原 RustDesk 数字版本编码，继续使用 get_version_number(crate::VERSION) |
| conns | integer array（可缺省） | 当前活动连接 ID；无活动连接时省略 |
| modified_at | integer | 原策略时间戳，默认 0 |
| 第 2 节全部 11 个字段 | 同第 2 节 | 新增；支持每次心跳同步最新缓存 |

### 请求示例

下例的 ver 为数字版本编码示意；服务端应保持原 RustDesk 编码解析规则，不使用示例值进行匹配。

```json
{
  "id": "123456789",
  "uuid": "<原有Base64编码UUID>",
  "ver": 1005003,
  "modified_at": 0,
  "client_name": "CatDesk",
  "managed_version": "1.5.3-R10",
  "managed_build": 1025,
  "local_ip": "192.168.1.42",
  "mac_address": "02:11:22:33:44:55",
  "arch": "x86_64",
  "os_build": 26100,
  "os_ubr": 1234,
  "uptime": 86400,
  "service_running": true,
  "installed": true
}
```

正常无活动连接时 15 秒一次，有活动连接时约 3 秒一次；错误退避及网络耗时可延长间隔。

### 响应

无操作时 HTTP 2xx 正文可为 JSON 对象 `{}`；原有控制字段仍支持：

- sysinfo：存在该键即请求客户端重新上报系统信息。
- disconnect：原活动连接 ID 数组。
- strategy：原策略对象，遵守客户端已锁定配置的过滤规则。
- modified_at：原策略版本时间戳。

不得把定制遥测字段混入原控制策略语义。客户端只解析 2xx 正文作为成功响应。

## 5. 其余接口（保持原契约）

- /api/sysinfo_ver：原空请求体及服务端版本文本语义；当前私有域名正常流程不调用，需独立测试认证白名单和服务端接口。
- /api/audit/conn：连接审计原 JSON，包括 id、uuid、conn_id、session_id、nonce 及事件字段（例如 action、ip、conn_audit_ref）。不新增遥测字段。
- /api/audit/file：原 JSON 包括 id、uuid、peer_id、conn_id、type、path、is_file、info（JSON 字符串）、nonce。文件信息仍沿用原有截断和序列化语义。
- /api/audit/alarm：原 JSON 包括 id、uuid、typ、info（JSON 字符串）、conn_id 及既有事件关联/去重字段。事件类型及枚举不改变。

三类审计写入成功仍返回 HTTP 2xx 空正文；原 2xx 非空错误正文不会被当作成功，依照原机制重试。保留 nonce 及原有去重、最多三次尝试、10/30 秒退避、120 秒重试启动限制。401/403 不重试，429/5xx Retry-After 有界且不超出重试窗口。

## 6. 错误与限流

| 状态 | 客户端行为 |
|---|---|
| 2xx | 按各接口原响应协议解析 |
| 401 / 403 | 拒绝请求；进程级认证冷却至少 300 秒并带抖动；同步循环退避，审计不重试 |
| 429 | 同步默认等待 60 秒，或按 Retry-After 有界等待；审计按原重试约束 |
| 408 / 5xx | 审计有限重试；同步按原调度处理 |
| 3xx | 不跟随重定向；不能视为成功 |

Retry-After 支持秒数或 HTTP 日期，解析上限 900 秒，另有少量随机抖动；成功响应正文上限 256 KiB。非 2xx 错误正文不作为控制消息解析，不记录 Token 或包含明文 Token 的成功正文。

## 7. 服务端适配与持久化建议（待服务端实现）

1. 在 heartbeat 和 sysinfo DTO/JSON 解码器中接收新增字段，允许旧客户端省略；不能因扩展字段返回 400。
2. 保留原 version/ver；增加 nullable 的 managed_version、managed_build 等字段或等效 JSON 存储。字段类型与第 2 节保持一致。不要把 null、false、0 混为一谈。
3. 按原设备 ID + UUID 授权/绑定规则更新记录。两个接口均可更新新增字段；建议以最新成功接收的遥测记录为准，旧客户端未携带某字段时不要无条件覆盖新值。显式 null 表示本次无法获取，应单独显示未知。
4. 后台版本优先展示 managed_version（Build managed_build）；无定制字段则回退原 version，明确区分旧客户端或未知定制版本。local_ip 与公网来源地址分列。运行时长按秒格式化；service_running 的 null 显示未知，false 显示未运行。
5. 在线状态仍由服务端最后有效心跳决定，不能用 service_running 或 uptime 替代。不要把每次心跳当作需要永久保存的历史采样；只更新设备快照即可。
6. 先部署兼容服务端，再测试 R10；保留 R8/R9 兼容及 Token 轮换策略，完成迁移后再关闭旧版匿名兼容。

## 8. 验收清单

- [ ] R10/1025 Windows x64 MSI 构建成功；使用最新 Secret，Stable 不变。
- [ ] 两接口原字段和 11 个新增字段均正确；验证缺省、null、false、0 的兼容处理。
- [ ] 版本号与 Build 与客户端一致；旧版设备仍可正常解析。
- [ ] 网卡切换、DHCP、多网卡、VPN、无可用 IPv4 及 MAC 缺失场景；IP/MAC 来自同一网卡。
- [ ] Windows 10/11 Build、UBR、uptime、服务运行/停止/查询失败、安装及便携模式。
- [ ] 60 秒缓存、原 15/3 秒心跳节奏、无新增请求；检查 CPU/内存实际开销。
- [ ] R9 Token、TLS、重定向、错误退避、审计和原远程控制功能回归；sysinfo_ver 独立验证。
- [ ] 服务端数据库与后台展示验收；实际 Windows 客户端联调后方可正式发布。

实现位置：`src/managed_config.rs`、`src/hbbs_http/sync.rs`。认证封装和审计请求实现沿用 R9。单元测试已写入源码，但编译、CI、Windows 实机以及服务端验收结果必须单独核实。
