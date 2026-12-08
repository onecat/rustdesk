# CatDesk API V1.2 — Windows 硬件资产清单

适用：CatDesk 1.5.3-R11 / Build 1026（开发候选）。
基线：[V1.1](CATDESK_API_V1.1.md)、[R9 API Token](managed-1.5.3-R9-api-token.md)。
实现：src/managed_assets.rs、src/hbbs_http/sync.rs。

## 1. 兼容性与范围

- 原六条 POST 接口及 Bearer Token、TLS、错误退避、审计语义不变；不增加接口。
- /api/heartbeat 不新增资产字段；保留 R10 的 11 个遥测字段、15 秒空闲/3 秒有连接心跳和 60 秒缓存。
- /api/sysinfo 保留原有字段以及 R10 遥测，追加可选对象 asset_inventory；当首次资产快照尚未返回时该字段可能省略。服务器继续以纯文本 SYSINFO_UPDATED 确认成功。
- 暂不采集安装软件、产品密钥、文件内容、实时 CPU/内存使用率、磁盘 I/O、网络流量；资产编号、所属部门、负责人、采购/保修等由后台维护。
- Windows 本地只读 WMI 查询、注册表、IP Helper 及固定盘容量 API 采集，不启动 PowerShell、CMD、WMIC，不主动进行新增的网关 UDP/ARP 探测，不调用外部资产查询服务；不更改安全软件设置。

### R9/R10 复审修正（R11 生效）

- 六条认证路径、HTTPS 443、Bearer Token、证书校验、禁止重定向和匿名回退保持不变。
- 同步与审计使用独立 HTTP 连接池；代理切换重建对应池，空闲连接有界。SOCKS5 由配置代理解析目的域名；锁定的 reqwest 0.12.28 继续使用原 basic_auth 支持代理认证。
- 401/403 保留进程级共享认证冷却，不重试审计；429 同步共享一个冷却，三类审计分别按路径冷却，避免单个审计限流影响在线心跳。实际拒绝响应只计算一次抖动，冷却上限 900 秒，并发响应不能缩短冷却；被本地冷却拒绝时只返回剩余等待时间。原审计最多三次尝试、10/30 秒基础退避与 120 秒重试启动期限不变，超过期限的记录仍可能丢弃。
- 成功响应正文限 256 KiB；审计非空成功正文仅记录固定错误描述，不解析/记录服务端内容，不因 JSON 转义而泄露敏感信息。
- 原 11 个遥测字段及 60 秒缓存不变。local_ip/mac_address 从本机 Windows IP Helper 活动网卡中成对选择，优先本地 IPv4 默认路由对应网卡，失败时按原私有地址、有效 MAC、地址顺序回退；不新增探测。uptime 直接读取 Windows GetTickCount64 毫秒值并换算为秒；原字段不被扩展字段覆盖。
- 上述行为仅在 R11 修正版生效；R10 正式 Tag、MSI、历史 V1.1 契约不作追溯修改。

## 2. asset_inventory 结构

| 字段 | 类型 | 定义 |
|---|---|---|
| schema | integer | 当前为 1；未来结构不兼容时升级 |
| hardware | object/null | 低频硬件、设备身份、操作系统和域资产；尚未采集或整段不可用为 null |
| dynamic | object/null | 本地磁盘分区与网络适配器快照；尚未采集或整段不可用为 null |

未知标量使用 JSON null；成功枚举但无结果可以是 []；枚举超限、失败或超时使用 null。旧客户端不包含 asset_inventory。后台必须容忍这些状态，不将 null 或缺省解释成资产被删除。设备标识仅为辅助匹配线索，不能作为可靠唯一身份认证凭据。

### hardware 字段

| 字段 | JSON 类型 | 来源和语义 |
|---|---|---|
| manufacturer | string/null | Win32_ComputerSystem.Manufacturer；BIOS 注册表后备 |
| model | string/null | Win32_ComputerSystem.Model；BIOS 注册表后备 |
| serial_number | string/null | ComputerSystemProduct IdentifyingNumber，后备 BIOS/机箱序列号 |
| hardware_uuid | string/null | Win32_ComputerSystemProduct.UUID；排除无效、全零及全 F UUID |
| device_type | string/null | PCSystemType 分类；常见 VM 型号作辅助判断，不保证虚拟化识别完整 |
| chassis_asset_tag | string/null | Win32_SystemEnclosure.SMBIOSAssetTag |
| cpu_model | string/null | CPU 品牌字符串 |
| cpu_physical_cores | integer/null | 物理核心数（num_cpus 库观测值） |
| cpu_logical_cores | integer/null | 逻辑核心数（num_cpus 库观测值） |
| memory_total_bytes | integer/null | 系统可见总内存，字节 |
| memory_modules | array/null | Win32_PhysicalMemory：每条内存信息 |
| physical_disks | array/null | Win32_DiskDrive：系统枚举的物理磁盘 |
| gpus | array/null | Win32_VideoController：显卡与驱动 |
| motherboard | object | 主板制造商、型号、序列号；未知子字段为 null |
| bios_version | string/null | Win32_BIOS.SMBIOSBIOSVersion；注册表后备 |
| os_name | string/null | Win32_OperatingSystem.Caption；ProductName 后备且按 Build 纠正 Win11 |
| os_edition | string/null | EditionID 注册表值 |
| os_display_version | string/null | DisplayVersion / ReleaseId |
| os_install_date | integer/null | Windows InstallDate，UTC Unix 秒；系统升级可能改变此值 |
| os_arch | string/null | Win32_OperatingSystem.OSArchitecture（系统提供的位数描述，不等同于 CPU 指令集） |
| os_language | integer/null | Windows OSLanguage LCID（语言数字代码） |
| os_activated | boolean/null | 限定 Windows 基础许可证（排除附加许可证）；存在 LicenseStatus=1 为 true；所有返回状态明确未激活为 false；无有效结果或存在未知状态且无已激活记录为 null；只读取许可状态，不读取产品密钥 |
| domain | string/null | Windows 域或工作组名称 |
| domain_joined | boolean/null | 是否加入域 |

数组元素字段：

| 数组 | 元素字段及类型 |
|---|---|
| memory_modules | capacity_bytes（integer/null）；speed、configured_speed（integer/null，WMI 原始速度值）；manufacturer、model、slot（string/null） |
| physical_disks | index、capacity_bytes（integer/null）；model、serial_number、interface_type、media_type（string/null）。MediaType 为 WMI 原始描述，不保证能够准确区分 SSD/HDD；不推断盘种、SMART 或健康状况。 |
| gpus | model、driver_version（string/null）；包括系统可见的虚拟显示适配器，不使用可能溢出的 AdapterRAM |
| motherboard | manufacturer、model、serial_number（string/null） |

### dynamic 字段

| 字段 | JSON 类型 | 定义 |
|---|---|---|
| volumes | array/null | 仅有盘符的固定本地卷，每项 mount（string）、total_bytes、free_bytes（integer/null）；先过滤非固定盘再查询容量；权限/锁定/读取失败时容量为 null；容量为系统 API 返回的当前调用者可见值，受配额影响。不枚举未分配盘符的隐藏卷 |
| network_adapters | array/null | Windows IP Helper 本地适配器表；每项 index（integer）、name（string/null）、type（string）、mac_address（string/null）、ipv4、ipv6（string[]）；排除回环及无有效地址且无有效 MAC 的接口，可能包含虚拟网卡/VPN；未知网卡类型为 Other(数字) |
| default_gateway | string/null | Windows IPv4 本地路由表的默认路由下一跳；不执行网络探测，不代表本机 IP；无 IPv4 默认路由或仅 IPv6 默认路由时为 null |

物理磁盘与逻辑卷容量不能相加。网络适配器名称、序列号、硬件 UUID 可为空或重复；克隆虚拟机、组装机、换主板等场景需人工或多字段关联。

## 3. 请求示例（节选）

以下仅展示资产新增字段和必要的关联字段；完整请求仍保留 V1.1 原字段。

~~~json
{
  "id": "123456789",
  "uuid": "<existing base64 device UUID>",
  "version": "1.5.3",
  "managed_version": "1.5.3-R11",
  "managed_build": 1026,
  "asset_inventory": {
    "schema": 1,
    "hardware": {
      "manufacturer": "Dell Inc.",
      "model": "OptiPlex 7090",
      "serial_number": "EXAMPLE-123",
      "hardware_uuid": "12345678-1234-1234-1234-123456789abc",
      "device_type": "Desktop",
      "chassis_asset_tag": null,
      "cpu_model": "Intel Core i5-11500",
      "cpu_physical_cores": 6,
      "cpu_logical_cores": 12,
      "memory_total_bytes": 17179869184,
      "memory_modules": [
        {"capacity_bytes": 8589934592, "speed": 3200, "configured_speed": 3200,
         "manufacturer": "Example", "model": "DIMM-8GB", "slot": "DIMM1"}
      ],
      "physical_disks": [
        {"index": 0, "model": "Example SSD", "serial_number": null,
         "capacity_bytes": 512110190592, "interface_type": "SCSI", "media_type": "Fixed hard disk media"}
      ],
      "gpus": [{"model": "Intel UHD Graphics 750", "driver_version": "30.0.101.1000"}],
      "motherboard": {"manufacturer": "Dell Inc.", "model": "EXAMPLE", "serial_number": null},
      "bios_version": "1.20.0",
      "os_name": "Microsoft Windows 11 Pro",
      "os_edition": "Professional",
      "os_display_version": "24H2",
      "os_install_date": 1794700800,
      "os_arch": "64-bit",
      "os_language": 2052,
      "os_activated": true,
      "domain": "WORKGROUP",
      "domain_joined": false
    },
    "dynamic": {
      "volumes": [
        {"mount": "C:\\", "total_bytes": 214748364800, "free_bytes": 107374182400}
      ],
      "network_adapters": [
        {"index": 7, "name": "Ethernet", "type": "Ethernet",
         "mac_address": "02:11:22:33:44:55", "ipv4": ["10.70.27.101"], "ipv6": []}
      ],
      "default_gateway": "10.70.27.1"
    }
  }
}
~~~

## 4. 采集、缓存及失败行为

- 启动后第一次采集；静态资产每 24 小时尝试刷新，动态资产每 10 分钟尝试刷新。普通心跳不触发 WMI。
- 原 heartbeat 响应包含 sysinfo 键时继续要求上报，并请求刷新资产；每组成功后主动刷新最短启动间隔 60 秒，间隔内或已有任务进行中时可复用缓存/在途结果。采集启动失败、线程无结果或部分查询失败时，静态组退避 1 小时、动态组退避 10 分钟，主动刷新不绕过失败退避。
- 每个同步线程的静态与动态资产组各最多一个在途 worker（合计最多两个），仅轮询已完成线程；WMI 与磁盘/网卡采集互不阻塞。WMI 使用本地 COM、最大等待连接标志、半同步枚举及有限 Next 等待（单类查询预算 8 秒、共享 60 秒）。驱动/COM 调用本身并非硬实时可取消，若某组 provider 卡住，不为该组启动更多 worker。
- 单列表最多 64 项；网卡每个 IP 列表最多 64 项；IP Helper 缓冲上限 1 MiB，最多尝试三次，检查指针范围、对齐和记录数量；固定盘最多 26 个盘符。WMI 字符串最多 256 字符并过滤常见厂商占位值；两段资产各限制 64 KiB JSON 序列化大小，超限段为 null。失败不是删除：无结果保留上一快照，实际查询返回 null 表示未知，服务器保留最后已知值并标记过期。
- 快照结构化比较，相同数据不主动重发；实际变化置 pending，等待 SYSINFO_UPDATED 才清除，保留旧同步线程的 120 秒失败重试限制及认证/限流退避。服务器主动刷新、设备 ID、URL、登录用户变化仍遵循原上报行为。
- 已有基础 sysinfo 不等待首次资产采集完成，可能先上报基础信息、随后补发完整资产。
- 客户端不新增任何资产采集日志正文、凭证日志、软件列表或资产数据库。后端应对资产序列号、MAC、UUID、域名等敏感企业设备数据实行访问控制、脱敏日志及最小保留策略。

## 5. 服务端适配

1. /api/sysinfo 允许上述可选对象与 null；保持 SYSINFO_UPDATED 原纯文本响应。
2. 对请求总大小设置合理上限（新增资产部分最多约 128 KiB，另需保留 V1.1 原字段空间）；限制数组和字符串大小；校验数字非负，不能直接信任客户端字段。
3. 使用独立资产 ID，按设备 ID/UUID、序列号、硬件 UUID、MAC 等辅助关联，不自动把冲突记录合并。分开保存资产归属、静态/动态快照、服务器观察时间及变更历史。
4. 不把缺省或 null 当作删除硬件；保留最后已知值并标记未知/过期；[] 表示已成功枚举但无记录。原 heartbeat 只维护在线状态和原轻量字段。
5. 支持旧 R8/R9/R10 设备，无资产对象时正常接收；认证仍使用 R9/R10 契约，不把共享 API Token 当设备身份。

## 6. 验收（候选，尚未完成实机验证）

- Windows MSI 流程执行 managed_api::tests、managed_telemetry_tests、managed_windows_version_tests、managed_assets::tests 及本地 Windows API/WMI smoke test；不输出实际机器资产数据。静态审查不能代替 Windows 编译、实机和安全软件检测。

- Windows 10/11、Windows Server、物理机/组装机/VM、SYSTEM 服务和便携模式。
- WMI 禁用/访问拒绝、SMBIOS 占位值、坏 provider、超长文本、超多设备、空数组与 null。
- 多网卡/VPN、双栈、无默认网关、多个固定盘/移动盘、磁盘空间变化。
- 首次基础上报、首次资产补发、相同快照不重发、变化上报、失败重试、主动刷新、ID/用户名变化、401/403/429 退避。
- 15 秒/3 秒原心跳与远程连接不受影响；对比 R10/R11 常驻内存、采集期间 CPU、磁盘访问和远程控制延迟。
- 单元测试、Windows x64 MSI 编译及后端 V1.2 联调通过后再批准 Stable 晋升。未修改生产 API 后端。
