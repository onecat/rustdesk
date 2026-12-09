# CatDesk API V1.3 — 软件资产及采集时效性（R12 候选）

基线：R11 API V1.2；R12 / Build 1027。Stable 仍为 R10。仅扩展客户端，不包含生产后端实现。

## 1. 软件采集范围与周期
- 首次：同步循环启动约 60 秒后（认证冷却、停用服务等可能延后），后续正常或部分成功采集完成后 24 小时。
- 无可用结果、线程启动失败或异常退出：1 小时后重试；保留旧快照及原采集时间。
- **后台不允许触发提前重新采集**。删除原提议的 10 分钟主动采集间隔。后台只能请求重发缓存，成功重发/上传之间至少 24 小时；未确认或内容/设备身份变化的上报仍按独立规则处理。
- 只读 HKLM 64/32 位 Uninstall 视图及 HKU 已加载普通用户的 Uninstall 共享视图。SYSTEM 不把自身 HKCU 当作登录用户。未加载配置文件、Store/MSIX、便携软件、没有注册表记录的软件不在覆盖范围。用户 SID 不上报；用户安装路径可能含用户名，后台应限制访问和日志。以枚举子键/查询值的最小只读权限打开注册表；已加载用户 hive 消失或不可访问时标记该范围不完整，不把缺失当作空清单。异常或超限值不读取额外内容。
- 不运行 PowerShell/CMD/WMIC、Win32_Product，不加载离线注册表、不模拟用户、不扫描磁盘、不读取许可证/产品密钥、不执行卸载命令。
- 每条记录：name（必有）、version、publisher、install_date（YYYY-MM-DD，登记的安装/维护日期）、install_location（原注册表值，不展开环境变量）、estimated_size_kib（登记值）、registry_view（64-bit/32-bit/shared）、scope（machine/user）、product_code（WindowsInstaller=1 且子键为有效非零 GUID 时；并非许可证密钥）。缺失可选字段 null。完全相同的记录去重，按结构稳定排序；不同视图、范围或版本的记录不盲目合并。
- 最多 2048 条、8192 软件子键、64 个加载用户 hive；单注册表值读取最多 4096 字节，复用固定读取缓冲并直接解码 UTF-16，字符串另有限长；扫描软预算 30 秒（系统调用不能强制取消）；请求 JSON 不超过 1 MiB。超限/部分失败明确标记不完整，不视为卸载。
- 单采集 worker，最多一个在途软件上传；复用现有异步运行时，无新增常驻轮询或数据库。停用服务、API 地址为空或设备身份/目的地址变更时取消不再有效的在途软件请求，保留句柄直至结束并丢弃取消后的旧结果；不能撤回服务端已接受的数据。软件任务在已有 sysinfo/heartbeat 中复用 UUID 观察值，实际上传时重新获取 UUID；ID/地址仍逐轮检查。同步接口独立限流不取消软件任务，认证冷却仍共享。采集快照仅保存在内存，排序后的记录直接序列化为紧凑 JSON 字符串，不保留软件对象树；重启重新采集。

## 2. 独立接口
POST /api/inventory/software
Authorization: Bearer <原有 CATDESK_API_TOKEN>
Content-Type: application/json

严格 HTTPS、固定原域名/443、八条精确路径白名单、证书校验、拒绝重定向和匿名回退。软件 429 使用独立冷却，不暂停心跳；401/403 继续共享认证冷却。

示例（hash 为示意）：
```json
{
  "schema": 1,
  "id": "123456789",
  "uuid": "<原设备 UUID>",
  "managed_version": "1.5.3-R12",
  "managed_build": 1027,
  "collected_at": 1796782860,
  "hash": "<64位SHA-256十六进制>",
  "inventory": {
    "complete": true,
    "coverage": {
      "machine_64": true,
      "machine_32": true,
      "loaded_users_complete": true,
      "loaded_user_hives": 1,
      "all_user_profiles": false,
      "limited": false
    },
    "items": [
      {
        "name": "Example Software",
        "version": "1.2.3",
        "publisher": "Example",
        "install_date": "2026-12-01",
        "install_location": null,
        "estimated_size_kib": 102400,
        "registry_view": "64-bit",
        "scope": "machine",
        "product_code": null
      }
    ]
  }
}
```

hash = 客户端稳定序列化 inventory 对象的 SHA-256；不包含采集时间、设备 ID、版本或上报时间。服务端可按设备与 hash 幂等存储，不依赖跨语言重新序列化的字节一致性。Hash 是客户端本次规范编码的内容标识，未发布的 R12 候选间编码顺序调整可能导致一次性 Hash 变化；字段和语义不变。仅内容/覆盖状态变化、首次采集、设备身份/地址变化、缓存未确认或符合间隔的缓存重发触发完整上传。HTTP 2xx 且正文严格为 SOFTWARE_UPDATED 才确认；软件响应累计读取上限为该确认文本的 16 字节，其他接口原上限不变；其他结果保持待上传，正常失败至少 120 秒重试，400/404/405/413/422 或无效成功确认至少 1 小时重试，尊重 Retry-After。不会因上传失败重新扫描。后台响应 heartbeat 可含 {"software_inventory":true} 请求缓存重发，不绕过 24 小时采集计划。服务器必须先支持此接口，否则客户端退避且软件清单不可用。

## 2.1 网络收敛：保留角色切换接口

Windows R12 网络收敛候选将原 `POST /api/switch-grant` 纳入同一固定 HTTPS 主机、443 端口及 Bearer CATDESK_API_TOKEN 认证。原设备签名、id、switch_code_verifier、timestamp、signature 字段不变；429、401/403 均独立退避，避免不支持此可选接口的旧后台影响正常遥测；此接口不额外保留常驻 HTTP 连接池。成功响应应为 2xx JSON，含 accepted 布尔值；若需校时重签，返回 accepted=false 和 server_time（Unix 秒），仅重试一次。原通用 HTTP/TCP 代理回退关闭。服务端需确认接口和认证兼容；没有实现该接口时仅该角色切换登记请求失败，不改变普通心跳接口。

原有会话备注如符合原可用性条件，仍使用 POST /api/audit/conn，原 id、session_id、note 字段不变，改用严格 Token 请求及独立短生命周期 HTTP 客户端；无可用 URL 不启动线程。Windows 账号/OIDC、地址簿通用 HTTP、录像上传、Telegram、官方旧版更新入口已禁用；保留本地录像、TOTP、正常远控及资产上报。详见 [R12 网络访问策略](managed-1.5.3-R12-network-policy.md)。

## 3. 硬件与软件时效性
原 heartbeat 频率 15s/3s 不变，增加小型状态对象 asset_inventory_status 和 software_inventory_status，不含完整清单。
asset_inventory_status 包含 hardware 和 dynamic；sysinfo 的 asset_inventory 增加 hardware_status/dynamic_status 对应各自快照。原 schema=1、hardware/dynamic 保留。
各组状态：collected_at（最新快照完成时 Unix 秒/null）、last_attempt_at（最近完成尝试时间/null）、last_success_at（最近完整采集时间/null）、complete（最新快照完整性 bool/null）、status（not_collected/complete/partial/failed）、collecting（bool）。所有分组状态均有 hash（string/null）：硬件、动态组分别为该组内容 JSON 的 SHA-256，软件组为 inventory 对象 SHA-256。Hash 不包含采集时间；仅在内容变化时重新计算硬件/动态 Hash。
采集时间变化不触发全量上报；服务端即使收到相同清单 hash，也可从心跳更新观察时间。采集失败不能改写旧快照的 collected_at。心跳状态仅用于时效性和健康状态，不得视为已收到对应清单。后台仅当持有同设备、同分组且 Hash 匹配的完整上报内容时，才更新对应已存内容的采集时间；不匹配时记录客户端观察到的新 Hash，等待完整上报，不得把旧内容标记为新鲜。后端分开保存实际采集时间、接收时间、完整性和最后已知数据。部分结果及用户 hive 加载变化不构成卸载证据；仅在相同可验证覆盖范围完整时比较机器级记录，用户记录不得仅凭缺失自动标为卸载。客户端时间可能不准确，不能用于认证。

## 4. 首页修复
UI-01：窗口实际 show/focus/restore/resume 后合并刷新，保留上次数据显示；10 秒周期不变，隐藏时跳过；无额外周期采集线程。各组独立防并发、每轮共用一次可见性检查、运行状态未变化时不触发额外重绘，避免慢速运行状态查询阻塞系统/IP 刷新；过期的可见性回调不重复启动定时器。
UI-02：以单调时钟计算 60 秒间隔，Windows 原生接口只查询固定本地系统盘；仅实际成功刷新且 disk_refreshed=true 时更新有效时间，失败保留缓存并限制重试间隔 60 秒。disk_refreshed 为本地 Flutter FFI 字段，不是 HTTP API 字段。普通缓存读取不推迟刷新。
以上不改变后台遥测和资产调度。

## 5. 验收
- Windows 10/11/Server、SYSTEM/便携模式、32/64 位软件、已加载与未加载用户 hive、缺失或异常字段、重复/超限及权限拒绝。
- 首次约 60 秒、24 小时正常与部分采集、失败 1 小时、后台连续请求不提前扫描、重传不扫描、清单相同/变化、设备 ID 变化、严格确认、404/429/401/403。
- 验证时间戳只更新状态而不触发完整上传；失败保留旧时间；后台按相同覆盖范围处理删除。
- Windows CI 执行 R9-R12 五组测试，Flutter analyze，MSI 打包。托盘恢复、连续可见磁盘实际 60 秒、资源占用与 Defender/企业 EDR 仍需实机测试；不关闭防护、不提交带凭证的 MSI 至公开扫描服务。
