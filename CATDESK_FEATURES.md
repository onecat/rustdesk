# CatDesk 定制功能清单与回归验收基线

> 本文件是 CatDesk 长期维护的功能索引和上游迁移验收基线，不是发行说明或已通过测试的证明。任何删除、弱化或改变现有安全策略的修改，须单独说明并取得批准。

## 1. 基线与状态

- 官方基线：RustDesk 1.5.5，`c8fcee54fa301850cbe22190e0c2dc38ba4f67bf`；前一基线为 1.5.3。
- 正式版基线：CatDesk **1.5.3-R10 / Build 1025**，MSI revision 30001025；发布任务 [#69](https://github.com/onecat/rustdesk/actions/runs/48093142448) 已成功创建 Release、验证资产并回读 Stable manifest（100% rollout，非强制）。正式 Tag `managed-1.5.3-R10` 指向构建源码 `c7486d4c9d0b39b41a8a6384b78b719a92f01032`。
- 开发候选：**1.5.5-R14 / Build 1029**，MSI revision 30001029，API V1.4；由 R13 合并官方 1.5.5，候选分支已推送，尚未编译或发布，未晋升 Stable。
- 初次盘点：2026-12-08。GitHub compare 对官方基线返回 R8 领先 53 个提交、51 个变更文件；R9 在本文档提交前领先 54 个提交。提交数/文件数不等于功能数。
- 下文「基线」表示版本文档或相关源码所支持的保留要求，并非逐项实机测试结论；R8 功能基线保留于 R10，R9/R10 API 功能已随 R10 正式发布。「待核」表示已有历史线索但未获得充分证据，不得当作当前已实现功能。
- 编号长期稳定，禁止复用已退役编号；表内同类行为可作为一个回归项，不按代码文件机械计数。除特别标明外，适用 Windows Managed 客户端。

## 2. 功能矩阵

每行给出编号、应保留的行为、主要实现位置（可能涉及其他调用点）和验收条件。路径是仓库相对路径，具体函数及行号以当前分支为准。

### NET — 私有服务器及策略（R8 基线）

| ID | 功能 / 保留行为 | 主要实现位置 | 回归验收 |
|---|---|---|---|
| NET-01 | 固定 ID 服务器 `rustdesk-server.catmak.name` | `src/managed_config.rs` | 新装及升级均使用私有 ID 服务 |
| NET-02 | 固定 Relay 服务器 `rustdesk-relay.catmak.name` | 同上 | 强制 Relay 时仍使用私有服务 |
| NET-03 | 固定 API 服务 `https://rustdesk-api.catmak.name` | 同上 | 上报目的地址正确 |
| NET-04 | 固定服务器公钥 | 同上 | 与私有服务兼容，错误公钥不能认证 |
| NET-05 | 强制服务器配置，隐藏服务器设置入口 | 同上；`desktop_setting_page.dart` | 普通 UI 不能改写服务器 |
| NET-06 | 禁止 `--config` 覆盖私有配置 | `src/core_main.rs` | 注入尝试不能改变有效配置 |
| NET-07 | 禁止深层链接修改服务器 | `src/managed_config.rs` | URI 不改变有效服务器配置 |
| NET-08 | 禁用账号相关页面和功能 | 同上 | 无登录、账户管理入口 |
| NET-09 | 隐藏帮助卡片和远程打印机设置 | 同上 | 不显示对应入口；不将隐藏误称为协议禁用 |
| NET-10 | 保留远程配置修改能力，但不得绕过服务器及密码锁定 | 同上；`src/common.rs` | 合法远程设置可用，强制策略不可被覆盖 |

### AUTH — 密码与访问控制（R8 基线；监听入口隔离引入 R3）

| ID | 功能 / 保留行为 | 主要实现位置 | 回归验收 |
|---|---|---|---|
| AUTH-01 | 构建注入默认永久密码的派生材料，禁止明文进入源码 | `src/managed_config.rs`；Managed MSI workflow | 无明文泄露；默认认证有效 |
| AUTH-02 | 预置密码生效时禁用用户修改永久密码，移除预置密码警告 | `src/managed_config.rs`；设置与 IPC 调用链 | UI 不可改写；CLI/IPC 覆盖路径须专项核查 |
| AUTH-03 | 预置密码优先于历史本地密码 | `src/managed_config.rs::apply` | 旧配置不能覆盖有效预置材料 |
| AUTH-04 | 管理密码独立于远程访问密码；独立派生材料和稳定 salt | `src/managed_config.rs`；MSI workflow | 两类密码分别验证；升级后兼容 |
| AUTH-05 | 以密码作为 Managed 默认批准模式，启用永久及临时密码 | `src/managed_config.rs` | 正确模式，不破坏上游请求批准机制 |
| AUTH-06 | 临时密码长度 8 字符，显示真实 IPC 同步值 | `src/managed_config.rs`；`flutter/lib/models/server_model.dart` | 显示值实际可用；无 UI 假密码 |
| AUTH-07 | 临时密码原生刷新、复制及登录后轮换 | `managed_dashboard.dart`；原生密码机制 | 刷新后新密码有效，旧密码行为符合原生规则 |
| AUTH-08 | 仅实际本地 TCP 直连监听入口允许永久密码，同时保留临时密码 | `src/server.rs`；`src/server/connection.rs` | IP:21118 的正确永久/临时密码可用，错误密码拒绝 |
| AUTH-09 | ID/P2P/Relay 禁止永久密码（包括锁屏/登录界面回退） | `src/rendezvous_mediator.rs`；`src/server/connection.rs` | 两类连接及锁屏状态均拒绝永久密码，临时密码可用 |
| AUTH-10 | 信任内部 listener-origin 标志，不相信客户端 username 或来源 IP；隔离入口会话缓存 | `src/server/connection.rs` | 伪造字段不能提权；入口间不能复用密码/2FA 缓存 |
| AUTH-11 | 管理模式验证密码；支持手动锁、10 分钟空闲锁、Windows 会话锁 | `managed_dashboard.dart`；`src/flutter_ffi.rs` | 未解锁不能进入管理页面；三类锁定均有效 |
| AUTH-12 | 保留上游密码哈希、重放防护、IPC 同步、2FA 与批准协议 | `src/server/connection.rs`；上游调用链 | 各原生机制无回归；不得以 UI 限制替代后端认证 |

注意：AUTH-08 限制的是认证入口，不是网络可达范围。21118 若暴露或端口转发到外网，也可能被访问；部署时通过防火墙和网络策略限制授权来源。

### MSI — Windows 安装、服务与部署（R8 基线）

| ID | 功能 / 保留行为 | 主要实现位置 | 回归验收 |
|---|---|---|---|
| MSI-01 | Windows x64 MSI 专用构建及版本元数据 | `.github/workflows/managed-windows-msi.yml`；`res/msi/Package/Package.wxs` | MSI 版本、Build、revision 与发布元数据一致 |
| MSI-02 | Windows 后台服务自动启动；隐藏停止服务入口并固定 stop-service 策略 | `src/managed_config.rs`；MSI 组件 | 重启后服务正常；普通 UI 无停止入口 |
| MSI-03 | 安装后不意外打开主界面/向导，不默认创建桌面快捷方式 | `res/msi/Package/`；`src/core_main.rs` | 新装、静默安装及升级测试 |
| MSI-04 | 支持独立的 MSI `REMOTE_PASSWORD`、`ADMIN_PASSWORD` 每机覆盖 | `res/msi/CustomActions/CustomActions.cpp`；`CustomActions.wxs` | 分别设置任一属性或同时设置均有效 |
| MSI-05 | 新装省略覆盖值使用构建默认；升级省略覆盖值保留既有覆盖 | 同上；`src/managed_config.rs` | 覆盖升级后凭证不变 |
| MSI-06 | MSI 属性 hidden/secure；注册表仅持久化派生材料及 salt | 同上 | 检查安装日志和注册表，无明文持久化 |
| MSI-07 | R13：原生 MSI 安装记录保持可见，ARP 不提供卸载/更改按钮；管理员按 Windows 权限通过 MSI 标准命令卸载，显式卸载清理每机覆盖。旧版密码验证为历史行为 | `Package.wxs`、`Components/RustDesk.wxs`；`docs/managed-1.5.3-R13-msi-maintenance.md` | 安装记录可见、普通用户权限、管理员交互/静默卸载、修复及升级 |
| MSI-08 | 保留 RustDesk EXE、服务名、MSI 升级身份、配置路径与发布标签体系 | `res/msi/`；`src/core_main.rs`；R3 文档 | 覆盖升级而非并行安装，服务与配置保留 |

部署提示：即使 MSI 属性隐藏，具有本机高权限的软件仍可能观察安装命令行；不得将真实凭证写入文档、明文脚本或日志。

### LAN — 局域网发现与直连（R8 基线）

| ID | 功能 / 保留行为 | 主要实现位置 | 回归验收 |
|---|---|---|---|
| LAN-01 | 默认启用 LAN discovery、本机响应发现 | `src/managed_config.rs`；`src/lan.rs` | 两台 Managed 双向发现 |
| LAN-02 | 启用 TCP IP 直连，固定默认端口 21118 | `src/managed_config.rs`；`src/server.rs` | IP:21118 直连成功 |
| LAN-03 | 记录发现报文来源及设备地址，选择有效 IPv4；不能将旁路由当作设备真实地址 | `src/lan.rs`；`src/managed_config.rs` | 多网卡、旁路由环境检查地址；无法确定时不声称已找到真实 IP |
| LAN-04 | 管理模式 LAN 搜索/过滤/设备卡片、直接连接及 WOL 操作 | `flutter/lib/desktop/managed/managed_lan_page.dart` | 发现设备以正确 IP 连接，WOL 原有行为保留。并发触发不重复扫描，异常时间戳不影响其他设备 |
| LAN-05 | 首页合并显示 IPv4:21118，可复制；与官方客户端发现互操作作为回归项 | `managed_dashboard.dart`；`src/lan.rs` | 地址显示准确；分别测试官方与 Managed 客户端 |

### UPD — 独立更新系统（R8 基线；R2/R4/R6 改进）

| ID | 功能 / 保留行为 | 主要实现位置 | 回归验收 |
|---|---|---|---|
| UPD-01 | 禁用官方检查与自动更新入口，使用独立 Managed 更新链路 | `src/managed_config.rs`；`src/updater.rs` | 仅受 CatDesk 更新渠道控制。非 MSI 安装不进入旧更新流程 |
| UPD-02 | Stable manifest、channel/schema、版本与 Build 校验 | `src/updater.rs`；`scripts/managed_update_manifest.py` | 错误 manifest/渠道/旧 Build 拒绝 |
| UPD-03 | 支持分批 rollout、设备 cohort 与非强制更新 | 同上 | 0%、部分、100% rollout 行为正确 |
| UPD-04 | 主下载源与 GitHub fallback；严格 HTTPS 与受信更新源 | `src/updater.rs` | 主源异常时正确回退；不接受不可信来源。读取主源响应中断时尝试备用源 |
| UPD-05 | 下载大小与 SHA-256 校验、临时文件和验证后安装 | 同上 | 篡改或截断 MSI 拒绝安装。并发检查不同时写包，续传必须匹配剩余区间 |
| UPD-06 | 有活动远程会话时延迟安装，保留 Windows 提权及安全 MSI handoff | 同上；`src/platform/windows.rs` | 远程会话不被更新中断；空闲时按策略安装。手动更新需服务端确认空闲，无法确认时延后 |
| UPD-07 | 自动检查初始随机延迟 120–600 秒、正常周期 6 小时、最短间隔 10 分钟 | `src/updater.rs` | 自动检查频率符合策略 |
| UPD-08 | 手动检查打断初始延迟、绕过自动检查最短间隔 | 同上；R2 文档 | 启动立即检查；10 分钟内再次检查有效 |
| UPD-09 | 首页与诊断共享 pending 状态、实际结果和毫秒时间戳；只读状态目录使用进程内回退 | `src/updater.rs`；`managed_update_controller.dart` | 慢请求/离线/并发点击/权限不足时不伪造成功。损坏缓存可恢复，安装启动失败保留独立结果 |
| UPD-10 | 普通用户可在版本号旁检查更新，不需解锁；新于 Stable 显示无需更新 | `managed_dashboard.dart`；`managed_update_controller.dart` | 锁定/解锁状态均可检查，无重复入口或请求 |

### UI — 品牌、首页、管理界面（R8 基线；R3–R7 改进）

| ID | 功能 / 保留行为 | 主要实现位置 | 回归验收 |
|---|---|---|---|
| UI-01 | 主窗口及托盘 CatDesk 品牌；保留原有图标、后台身份和安装身份 | `flutter/windows/runner/main.cpp`；`src/core_main.rs`；`src/tray.rs` | 启动、托盘、URI 唤醒正常 |
| UI-02 | 四卡片首页：远程访问、设备信息、系统状态、运行状态 | `flutter/lib/desktop/managed/managed_dashboard.dart` | 四卡片完整，远程访问优先 |
| UI-03 | 显示 ID、真实临时密码、IPv4:端口及复制/刷新操作；永久密码不显示 | 同上 | 复制正确，无假密码及明文永久密码 |
| UI-04 | 底部显示服务器状态、运行版本/Build 与 Stable 更新入口 | 同上；`managed_update_controller.dart` | 不重复显示；正确区分当前与 Stable |
| UI-05 | 固定主窗口，首页 860×550、管理模式 1000×660 逻辑像素 | `flutter/lib/common.dart`；`managed_dashboard.dart`；`flutter/lib/main.dart` | 正确启动/解锁/锁定；禁止手动改变主窗尺寸或最大化 |
| UI-06 | DPI、工作区及显示器适配；保存合法位置、串行窗口切换、最小化恢复 | 同上 | 1024×768/1920×1080，100/125/150% DPI，切屏及快速锁定 |
| UI-07 | 不限制独立远程桌面、文件、终端等会话窗口的缩放/最大化 | `flutter/lib/common.dart`；主窗口逻辑 | 独立会话窗口仍可调整 |
| UI-08 | 移除手动状态刷新；保留定时及恢复刷新；浅/深主题、受限屏幕滚动 | `managed_dashboard.dart`；`managed_ui_style.dart` | 状态自动更新，无裁切 |
| UI-09 | 管理解锁后六项侧边栏导航，窄窗口图标栏及独立内容滚动 | `managed_dashboard.dart` | 各管理页面可访问、选中状态正确，锁定后隐藏 |
| UI-10 | 远程连接、文件、终端表单统一样式，输入框和按钮同行，38 逻辑像素高、8 像素间隔，窄屏降级 | `managed_ui_style.dart`；`flutter/lib/desktop/pages/connection_page.dart`；`managed_dashboard.dart` | 输入、Enter、按钮及窄屏布局均正常 |
| UI-11 | 保留原生 ID 格式化、自动补全、历史/收藏/发现列表、菜单和设备操作 | `flutter/lib/common/widgets/peer_tab_page.dart`；`peers_view.dart`；`connection_page.dart` | 原有连接方式和操作无回归；空列表使用中性提示 |
| UI-12 | 远程显示默认适应窗口、滚动条；用户显式及 per-peer 偏好优先 | `src/managed_config.rs`；1.5.1 迁移文档 | 新配置默认正确，现有偏好不重置 |

### SYS — 系统信息与诊断（R8 基线）

| ID | 功能 / 保留行为 | 主要实现位置 | 回归验收 |
|---|---|---|---|
| SYS-01 | Windows 注册表识别版本、edition、DisplayVersion、Build/UBR | `src/managed_config.rs` | Windows 10/11 正确区分，不误标 Windows Server；读取失败回退 |
| SYS-02 | 首页显示设备、系统及运行资源信息 | `src/managed_config.rs::managed_system_info_json`；`src/flutter_ffi.rs`；Dashboard | 资源值真实，刷新及无数据状态合理 |
| SYS-03 | 查询实际 Windows 服务运行状态与 LAN 配置状态 | Dashboard；`src/flutter_ffi.rs` | 服务停止或状态未知不能显示健康 |
| SYS-04 | 保护诊断页面，展示服务器、运行与更新信息 | `flutter/lib/desktop/managed/managed_diagnostics_page.dart` | 锁定时不可进入；解锁后结果真实。诊断超时或关闭页面时终止网络查询进程 |
| SYS-05 | Managed FFI 桥接、中文/繁中/英文文案与错误回退 | `src/flutter_ffi.rs`；`src/lang/{cn,tw,en}.rs` | 无桥接崩溃、关键文本正常、错误不伪装成功 |

### REL — 构建与发布（R8 基线）

| ID | 功能 / 保留行为 | 主要实现位置 | 回归验收 |
|---|---|---|---|
| REL-01 | 官方版本、Managed 版本、Build、MSI revision 同步 | MSI workflow；`src/managed_config.rs` | 元数据一致；Build 单调递增 |
| REL-02 | 测试构建与正式发布隔离；普通代码推送不晋升 Stable | MSI workflow | 测试构建不改 Stable manifest。构建任务只读，关键命令失败立即中止 |
| REL-03 | 发布使用准确源码 SHA 和 CI 产物，校验大小/SHA-256/安装包元数据 | MSI workflow；`scripts/managed_update_manifest.py` | 任一验证失败阻止晋升 |
| REL-04 | 旧 Release 不覆盖，Stable 晋升需明确批准；保持大小写版本后缀兼容及串行发布 | MSI workflow；主分支发布协调；R8 文档 | 不污染旧版本；并发晋升受控 |

### API — R9/R10 新增（R10 正式基线）

| ID | 功能 / 保留行为 | 主要实现位置 | 回归验收 |
|---|---|---|---|
| API-01 | 六条精确上报/审计路径使用 Authorization: Bearer；限定 HTTPS、指定私有域名和 443 端口 | `src/hbbs_http/managed_api.rs` | heartbeat、sysinfo、sysinfo_ver、audit/conn、audit/file、audit/alarm；其他目的地址不附带 Token |
| API-02 | 严格 TLS、禁止跳过证书校验、HTTP 降级、重定向及匿名回退 | 同上 | 无效证书/30x/错误目的地址均不能泄露 Token |
| API-03 | HTTP/HTTPS/SOCKS 代理保持端到端证书校验；六条路径暂不使用 rendezvous raw TCP API 代理 | 同上；`src/hbbs_http.rs` | 代理连通测试、无不安全 TCP 回退；远程连接不受影响 |
| API-04 | 同步请求仅 2xx 视为成功；401/403 至少 300 秒退避，429 默认 60 秒或按 Retry-After 有界退避（上限 900 秒）及抖动 | `src/hbbs_http/sync.rs` | 正常心跳与 JSON 不变；错误响应不当作成功 |
| API-05 | 审计保留 nonce 去重、最多三次、10/30 秒退避与 120 秒重试期限；401/403 不重试，429/5xx 有界 | `src/server/connection.rs`；`managed_api.rs` | 去重、失败重试、全局认证冷却、空成功响应 |
| API-06 | 成功响应上限 256 KiB，不解析/记录错误正文，不记录 Token | `managed_api.rs` | 超限拒绝、无凭证日志 |
| API-07 | CI 通过 repository secret `CATDESK_API_TOKEN` 注入；32 随机字节，64 字符十六进制或 43 字符无填充 Base64URL；缺失/无效凭证阻断构建或阻止匿名上报 | MSI workflow；`managed_api.rs` | 缺失/错误格式测试；无源码、日志、URL、命令行及含凭证 Rust cache 泄露 |
| API-08 | 原有 JSON 字段、路径、成功语义及普通远程认证保持兼容；服务端先兼容 R9，联调并完成迁移后关闭 R8 匿名兼容 | R9 文档；上述调用链 | 真实服务端六接口联调；当前私有域名不触发 sysinfo_ver，需测试环境单独覆盖 |

| API-09 | R10：sysinfo 与 heartbeat 增加 client_name、managed_version、managed_build，保留 version/ver | `src/hbbs_http/sync.rs`；`src/managed_config.rs` | 后台区分 R8/R9/R10；旧客户端和原字段兼容 |
| API-10 | R10：追加 local_ip、mac_address、arch、os_build、os_ubr、uptime、service_running、installed；IP/MAC 同网卡，未知值 null | `src/managed_config.rs` | 多网卡、无网卡、注册表缺失、服务停止/无权限、安装/便携模式实测 |
| API-11 | R10：同步线程缓存遥测快照 60 秒，原心跳节奏不变，不额外增加 HTTP 请求 | 同上；`src/hbbs_http/sync.rs` | 初次上报、60 秒缓存、变化后的心跳更新、CPU/内存开销与旧版本对比 |

R9/R10 复审修正（R11 候选生效）：API-03～06 增加独立同步/审计连接池、SOCKS 远端 DNS、单次抖动及有界分路径限流冷却、审计正文不记录；API-09～11 保留原字段、使用本地 IP Helper 活动网卡及原生 uptime，维持缓存和原心跳。参见 [R9/R10 复审报告](docs/managed-1.5.3-R9-R10-review.md)；历史正式版不覆盖。

### AST — R11 Windows 资产管理（候选）

| ID | 功能 / 保留行为 | 主要实现位置 | 回归验收 |
|---|---|---|---|
| AST-01 | 设备制造商、型号、序列号、硬件 UUID、类型和机箱资产标签 | `src/managed_assets.rs` | 物理机/VM/组装机、占位值和未知值 |
| AST-02 | 结构化 CPU、内存容量及内存条信息；主板、BIOS 和显卡 | 同上 | 真实硬件配置、数值单位、多设备及缺失值 |
| AST-03 | 物理磁盘、固定本地卷容量及剩余空间；两者分开 | 同上 | 多盘/分区、移动和网络盘排除、容量变化 |
| AST-04 | Windows 产品/版本/安装日期/位数/语言/激活/域及工作组 | 同上 | Windows 10/11/Server、WMI 失败、不同激活状态 |
| AST-05 | 多网卡 IP/MAC、适配器名称、类型和默认网关 | 同上 | 双栈、多网卡、VPN、无网关、字段同网卡 |
| AST-06 | 静态/动态各一个独立低频 worker、静态 24h、动态 10min、主动刷新最短 60s、失败退避 | 同上；`src/hbbs_http/sync.rs` | 心跳及远程连接不阻塞；每组单在途 worker；失败不增长线程 |
| AST-07 | 资产仅追加至 sysinfo，快照变化才主动上报，原确认及退避保持；V1.2 兼容旧客户端 | 同上；`docs/CATDESK_API_V1.2.md` | 首次补发、相同快照、变化、失败重试、主动刷新 |
| AST-08 | 本地只读原生采集，IP Helper 无新增网络探测，限制数组/字符串/JSON 大小；R11 硬件模块不采集软件、密钥或实时性能数据；R12 独立软件模块见 SW | 同上 | 超限/空值、无敏感正文日志及额外命令进程 |

### SW — R12 软件资产与时效性（候选）

| ID | 功能 / 保留行为 | 主要实现位置 | 回归验收 |
|---|---|---|---|
| SW-01 | Windows 已安装软件，系统32/64位及已加载普通用户注册表，只读 | `src/managed_software.rs` | SYSTEM/便携、用户 hive、权限及覆盖 |
| SW-02 | 软件名称、版本、发行商、登记日期/目录/容量及 MSI 产品标识 | 同上 | 缺失、异常及超限字段；无产品密钥 |
| SW-03 | 固定每日采集、启动延迟60秒、无提前扫描，完全失败1小时退避 | 同上 | 连续后台请求不改变采集计划 |
| SW-04 | 稳定排序、去重、清单 hash、内容变化上报、部分结果标记 | 同上 | 无变化不重传；缺失不是卸载 |
| SW-05 | 独立严格 HTTPS 软件接口、独立429、缓存重传、单任务有界 | `src/hbbs_http/managed_api.rs`；`sync.rs`；`docs/CATDESK_API_V1.3.md` | 旧后端404、失败退避、正常心跳 |
| AST-09 | 硬件/动态/软件真实采集时间、完整性及内容 Hash；轻量心跳状态不触发全量 | `src/managed_assets.rs`；`src/managed_software.rs` | 相同内容、部分失败、保留旧快照时间 |
| UI-13 | 托盘/恢复后合并刷新、各组独立防并发、10秒周期和隐藏跳过保持 | `managed_dashboard.dart`；`common.dart` | 恢复、显示、重复事件 |
| UI-14 | 仅固定本地系统盘；单调时钟60秒真实刷新及失败重试；普通缓存读取不重置时间 | `managed_dashboard.dart` | 连续显示和失败保留 |

R9 安全边界：客户端内置 Token 可被逆向提取，不是设备级身份认证的替代品；服务端仍应限流、设备授权及容量限制。服务端改造不属于 R9 客户端提交范围。

## 3. 历史线索及待核事项

- CHECK-01：EXE 文件名注入配置是否在全部入口均被明确阻断；验证强制配置不被覆盖，区别于禁止解析文件名。
- CHECK-02：CLI/IPC/配置导入的永久密码修改与其他管理限制是否在所有分支均阻断。不要仅根据 UI 隐藏判定。
- CHECK-03：连接管理器隐藏的精确启用条件、例外和后台连接提示行为。
- CHECK-04：早期 1.4.9 每个小版本的引入时间、安装细节和历史废弃项尚未逐提交审计。
- CHECK-05：旁路由和多网卡环境真实 IP 选择、官方客户端互操作需要实机验收；不得将目标要求当作已解决所有网络场景。
- CHECK-06：R9 构建、Secret 配置、服务器联调、实际 Windows 验收以及最终 Stable 状态须独立确认。

已废弃或被取代：早期关闭 LAN discovery 的策略不再作为当前目标；R3 更新入口跳转管理诊断已被 R4 普通用户直接检查取代；R5 大蓝色更新按钮已被 R6 底部文字入口取代；R5/R6 单一窗口尺寸已被 R7 双模式尺寸取代。不得在迁移时恢复这些旧行为。

## 4. 版本里程碑

| 版本 | Build | 主要变化 |
|---|---:|---|
| 1.4.9 系列 | 历史待核 | 私有服务、凭证、服务、安装及管理策略逐步形成 |
| 1.5.0-R1 | 1014 | LAN/IP 直连及 Managed 更新基线 |
| 1.5.1-R1 | 1015 | 官方迁移、显示默认值、Windows 版本识别 |
| 1.5.3-R1 | 1016 | 官方 1.5.3 迁移，保留定制链路 |
| 1.5.3-R2 | 1017 | 手动检查更新调度及反馈 |
| 1.5.3-R3 | 1018 | CatDesk 品牌、首页、监听入口密码隔离 |
| 1.5.3-R4 | 1019 | 紧凑首页、真实状态、普通用户更新检查 |
| 1.5.3-R5 | 1020 | 固定窗口、移除刷新按钮 |
| 1.5.3-R6 | 1021 | 侧边栏、更新文字入口及页面样式 |
| 1.5.3-R7 | 1022 | 双模式窗口、同行连接表单 |
| 1.5.3-R8 | 1023 | 用户批准的正式发布，保留 R7 行为 |
| 1.5.3-R9 | 1024 | API Token 认证候选，不自动晋升 Stable |
| 1.5.3-R10 | 1025 | R9 认证及设备版本、网络、系统和服务遥测；已发布 Stable |
| 1.5.3-R11 | 1026 | 低频 Windows 硬件资产快照、API V1.2；#72 测试及构建成功，未发布 |
| 1.5.3-R12 | 1027 | 每日软件清单、资产时效性、首页刷新修复、API V1.3；候选 |
| 1.5.3-R13 | 1028 | API V1.4、低频心跳/资产、管理界面及 MSI 维护调整 |
| 1.5.5-R14 | 1029 | 官方 1.5.5 合并候选，复核更新、同步、界面与构建流程，待编译及回归验收 |

### 构建任务维护策略（R10）

- 仅保留 CatDesk Managed Windows x64 MSI 的目标分支自动测试构建和手动入口；正式发布仍需显式 `publish_release=true` 和用户批准。
- `bridge.yml`、`third-party-RustDeskTempTopMostWindow.yml` 及其他 `workflow_call` 依赖保留。
- `ci.yml`、`flutter-ci.yml`、`fdroid.yml`、`flutter-tag.yml`、`flutter-nightly.yml`、`update-webpki-roots.yml` 在 R10/R11/R12 分支仅保留手动入口；不得因上游版本迁移恢复 push/PR/tag/schedule 等无关自动触发。
- 主分支的 Stable reconcile 保留 release published/manual 触发；旧 release train 不自动触发。历史 workflow 记录和发布资产不删除。
- 每次迁移检查默认分支与开发分支的工作流触发条件；核实 Actions 实际 run，不能用代码提交代替构建成功。

## 5. 每次上游升级与发版必做

- [ ] 确定官方 tag/SHA、前一 CatDesk 基线 SHA 和新分支；从官方源码迁移定制差异，不盲目覆盖旧树。
- [ ] 检查本清单所有编号；对每个项目标记通过、失败、未执行、不适用（须理由）或待核。任何设计变更须明确批准。
- [ ] 核查私有服务器、密码权限、MSI 卸载保护、Token（如适用）及日志/凭证泄露；发现安全回归阻止发版。
- [ ] 执行相关 Rust 单元/回归测试、修改范围 Flutter analyze、Windows x64 MSI CI；核对版本/Build/source SHA/产物哈希及大小。
- [ ] 在 Windows 10/11 上实测干净安装、覆盖升级、重启服务、密码覆盖、授权卸载、用户管理模式和独立会话窗口。
- [ ] 实测 ID/P2P/强制 Relay、IP:21118、LAN 双向发现、多网卡、文件/终端、剪贴板、屏幕捕获、请求批准、IPC、端口转发及官方客户端互操作。
- [ ] 实测更新慢请求、错误证书/哈希、fallback、rollout、活动会话延迟安装、真实结果时间及新旧版本兼容。
- [ ] R9 及后续版本执行 API-01–08，R10 及后续版本执行 API-09–11；服务端兼容、Token 错误、401/403/429、nonce、证书、重定向、无匿名回退均需验证。
- [ ] 实测首页与管理模式布局、DPI、显示器切换、会话锁及恢复、浅深主题；检查简中/繁中/英文。
- [ ] 完整 Review 实际 diff、测试日志和 MSI；未执行的测试如实记录，不能标记通过。
- [ ] 用户验收通过并明确批准后才发布不可变 Release 并晋升 Stable；之前版本和 manifest 保持不变。
- [ ] 更新本文件与版本专用说明，保存证据及未解决风险。

### 验收记录模板

每次版本单独在版本说明记录：版本 / Build / 上游 SHA / CatDesk SHA / 功能编号 / 结果（PASS、FAIL、NOT RUN、N/A）/ 测试环境 / 日志或 Actions 链接 / 测试者与日期 / 风险及用户批准。CI 编译成功不等于 Windows 实机验收通过。

- [ ] R11 及后续版本执行 AST-01–08；Windows MSI 编译、资产字段真实性、资源开销及生产 API V1.2 兼容性验收。

## 6. 维护规则与资料

1. 每次新增、修复、删除或改变功能，同步更新矩阵对应编号、实现位置、验收条件和里程碑；编号不随排序变化。
2. 正式版与候选版分开记录；仅在明确批准且正式发布经核实后调整正式基线。
3. 代码、版本说明与清单不一致时先记录差异，定位实际行为，不擅自宣称已修复；旧策略迁移须显式记录。
4. 不记录任何真实永久密码、管理密码、API Token 或私密部署参数。源码位置为导航，不是逐行安全审计。
5. 本次初始盘点依据官方 SHA 对比、R8/R9 相关源码片段及以下仓库文档；尚未执行完整逐行审计或新一轮实机回归。

- [1.5.1 migration](docs/managed-1.5.1-migration.md)
- [1.5.3 migration](docs/managed-1.5.3-migration.md)
- [MSI command-line install](docs/managed-r10-install.md)
- [R2 update check](docs/managed-1.5.3-r2-update-check.md)
- [R3 CatDesk](docs/managed-1.5.3-r3-catdesk.md)
- [R4 UI/update](docs/managed-1.5.3-r4-ui-update.md)
- [R5 UI polish](docs/managed-1.5.3-r5-ui-polish.md)
- [R6 layout](docs/managed-1.5.3-r6-layout.md)
- [R7 compact window](docs/managed-1.5.3-r7-compact-window.md)
- [R8 release](docs/managed-1.5.3-R8-release.md)
- [R9 API token](docs/managed-1.5.3-R9-api-token.md)
- [R10 API V1.1 telemetry extension](docs/CATDESK_API_V1.1.md)
- [R10 正式发布记录](docs/managed-1.5.3-R10-release.md)
- [R11 API V1.2 资产清单接口](docs/CATDESK_API_V1.2.md)

- [R12 API V1.3 软件资产与时效性](docs/CATDESK_API_V1.3.md)


### NET — R12 网络收敛（候选）

| ID | 策略 | 验收 |
|---|---|---|
| NET-01 | 无外部 STUN/TURN，关闭双向 WebRTC，默认启动不检测 IPv6；失败清理旧IPv6地址 | 无默认 STUN DNS/UDP；保留可选本地 IPv6 路由判断 |
| NET-02 | 禁止 @public | 连接前拒绝 |
| NET-03 | 禁止所有 ID@server；协商前校验，仅私有 Relay 域名 21117；旧 WebRTC 尝试 Relay 回退 | ID/局域网/IP 直连及中继回归 |
| NET-04 | 固定 ID/API/现有服务器公钥，无官方或旧 IPC/文件名覆盖回退；私有 WSS 不降级 | 配置覆盖测试 |
| NET-05 | 更新全链路 HTTPS、指定域名、初始URL与逐跳检查，限制 manifest 读取 | GitHub 与备用线路实际下载验证 |
| NET-06 | 八条严格 API 路径；角色切换带 Token 及原签名，独立冷却；既有备注严格审计接口；通用 HTTP 关闭 | 后端联调 |
| NET-07 | 构建时移除自动 nip.io DNS 转换 | IPv6-only 网络与中继回归 |
| NET-08 | 禁用 Telegram/OIDC、地址簿网络及录像上传；保留本地 TOTP/录像 | 旧配置不发起网络请求 |
| NET-09 | 隐藏 Windows 不再使用的上游网站/隐私/帮助更新入口，关闭旧更新下载 | 原非 Windows 源码/许可证/注释保留 |
| NET-10 | 固定域名清单、11处锁定子模块完整补丁检查、8组35项专项 Rust 测试及 Flutter analyze | CI 与 Windows 实际抓包 |

详见 [R12 网络访问策略](docs/managed-1.5.3-R12-network-policy.md)。


### R14 静态复查补充（待实机验证）

- UPD-05、UPD-06、UPD-09 涉及 `src/updater.rs`、`src/ipc.rs` 和首页、诊断页共用的更新控制器。需验证普通用户与服务并发、会话占用、服务不可达、缓存损坏及失败重试。
- SYS-02、SYS-05 涉及首页静态信息读取异常及移动端桥接。需验证主机名不可用时的展示和非桌面端兼容性。
- API-08、CFG 涉及 `src/hbbs_http/sync.rs` 和 `src/managed_client_config.rs`。旧策略解析失败时不能推进时间戳，独立回执仍需处理。自动更新状态应同时反映安装状态及 MSI 类型。

### CFG — R13 客户端配置管理（部分实施候选，未验收）

- V1.4：复用心跳的 get_config、client_config、set_config、config_result、config_ack；固定低风险显示字段与有界内存回执，不增加 API 路径或轮询。
- 非提升权限的便携主进程配置读写候选；安装版用户作用域适配及后台实现尚缺，禁止宣称完整支持。详见 [V1.4 候选契约](docs/CATDESK_API_V1.4.md)。R12/R10 基线和发布状态不变。

- R13 资产补充：`asset_inventory.dynamic.network_adapters[]` 新增 `model`、`manufacturer`（可为 null），复用原动态资产采集 worker；基础遥测字段不变。见 [API V1.4](docs/CATDESK_API_V1.4.md#r13-硬件资产补充网卡型号及制造商)。待 Windows 实测。

- R13 低频策略（Windows）：覆盖 API-11/AST-06 的历史周期，空闲 API 心跳 300s、活动会话及内部同步 tick 3s、基础遥测缓存 300s、静态/动态/软件正常采集 24h；原主动刷新及失败退避不变。后台建议在线超时 900s、配置任务有效期 1800s，尚需部署验证。详见 [API V1.4](docs/CATDESK_API_V1.4.md)。

### R13 普通模式 UI 精简及 Windows 托盘提示

- 普通模式默认隐藏设置和管理模式入口；连续点击底部版本号 5 次（相邻不超过 800ms、总计 4s）显示，再点击 5 次隐藏。不使用快捷键、系统钩子、持久化开关或新增定时器。设置仍受原禁用策略和设置密码验证限制；管理模式仍需原管理密码，解锁期间保留入口及锁定按钮。手动/空闲/Windows 会话锁定后恢复隐藏；普通模式关闭到托盘时清空点击与显示状态，已打开设置页随隐藏关闭。主窗口品牌区域及检查更新、底部连接状态不变。
- 随机密码字段、刷新提示及失败文案统一为随机密码；内部密码实现不变。
- Windows 托盘 tooltip 仅 CatDesk 与 IP（未知 --），移除专用于 tooltip 的 1s 会话计数 IPC 查询线程、通道和缓存；保留原 10s IP 检查，只在提示变化时更新，不修改 IPC 协议、会话跟踪、远控安全提示、非 Windows 托盘和原菜单/点击行为。
- 专项 Flutter 点击序列、锁定、窗口隐藏及 Rust tooltip 测试加入既有 CI；待实际 Windows UI、密码验证、托盘恢复、主题/DPI 与构建确认，不宣称验收通过。

- R13 最终 UI/文案修订（覆盖上述品牌布局及托盘名称）：移除整条首页品牌栏；五连点后在原生标题栏显示纯锁/开锁图标和原设置图标，沿用密码与锁定流程。界面名称及托盘提示改为 RustDesk，字段本机 ID、随机密码、后台服务；底部仍显示 v版本 / Build 构建号。API client_name=CatDesk、managed_version、managed_build 和更新/安装/内部标识不变。九处错误提示、十三处运行日志去除冗余品牌；原窗口查找同步调整并兼容旧标题。见 [实施记录](docs/managed-1.5.3-R13-ui-tray.md)。待 Windows 实机及 CI 验证。

- R13 Review 后续修正：最后会话退出、ID/API URL 变化及停止恢复同步时额外尝试一次心跳，正常空闲 300s/活动 3s 不变；锁屏撤销已显露入口并拒绝迟到管理验证。原定时器、权限及 API 结构不变，待 CI/实机验证。

- R13 MSI 维护调整：保留原生 MSI ARP 注册及产品识别，采用 ARPNOREMOVE、既有 ARPNOMODIFY/ARPNOREPAIR 控制维护按钮，移除 MSI 显式卸载的应用密码 CustomAction 调度及引用；使用 Windows Installer perMachine 授权，保留管理员标准卸载/修复和既有开始菜单卸载快捷方式。远控密码、管理密码、更新、服务和安装路径不变。待 MSI CI/实机验证。
