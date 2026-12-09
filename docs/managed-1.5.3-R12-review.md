# CatDesk R12 专项 Review（Build 1027）

## 范围与基线

- R11 基线：3ae354fbf6f7a3b7ad122de76e0d708418b9cc0e；R11 #72 Windows 测试和 MSI 构建成功，未晋升 Stable。
- R12 初始实现：e6d033e80a967ea886270903c538b48d70ea0995（#73）。
- 仅审查 R12 的软件采集、异步上报、资产时效性、首页刷新及直接依赖。保留 R11 硬件采集频率、原心跳、API Token、远程控制协议及 Stable R10；无新增依赖或功能扩展。

## 问题及修复

| ID | 优先级 | 问题与修复 |
|---|---|---|
| R12-R01 | P2 | 用户 hive 消失/无权限可能被误认为缺失 Uninstall 项；先确认 hive 可打开，失败标记覆盖不完整。 |
| R12-R02 | P2 | 注册表读权限可以缩小；根仅枚举子键，软件项仅查询值。异常长度、奇数 UTF-16 字节、内嵌 NUL 后残留内容不能被误认成正常身份。保留 4096 字节上限，不追加读取。 |
| R12-R03 | P2 | 上传前在同步线程重新解析整份 JSON；直接复用采集 worker 已生成的规范 JSON 内容，保持 Hash 和上报内容一致，避免第二份 Value 树。 |
| R12-R04 | P2 | 软件请求可能在停用服务、API 地址为空、ID/UUID/地址变化后继续执行；取消不再有效的任务，等待原句柄结束，不叠加新上传。已被服务器接受的数据无法撤回。 |
| R12-R05 | P2 | 同步接口限流不应阻断独立的软件调度；软件先于同步冷却判断运行，软件路径仍有独立 429 冷却，401/403 继续共享认证冷却。 |
| R12-R06 | P1 | 硬件/动态元数据只有时间和状态，无法证明后台收到的是同一内容；为每组新增内容 Hash，仅在内容变化时计算，失败保留原快照的时间与 Hash。后台仅对匹配 Hash 的已存内容更新时效。 |
| R12-R07 | P2 | 首页全局刷新 busy 可让慢速运行状态查询拖住系统/IP；各组独立防并发，旧可见性回调通过 generation 作废。原 10 秒定时保持不变。 |
| R12-R08 | P2 | 磁盘刷新依赖墙钟和缓存有效值，失败可能误记成功；使用 Stopwatch、区分尝试/成功、失败至少 60 秒退避；缺失容量保留有效显示。 |
| R12-R09 | P2 | 首页每次磁盘真实刷新不必枚举其他卷；Windows 仅查询固定本地系统盘，成功返回 disk_refreshed，失败保留缓存。释放 CPU/内存锁后再查询磁盘。非 Windows 原行为保留。 |

提交：a6e31bf1、08ee233f、dc11b8a5、761d868d、7f72dcdc、38c98b91、5778ddb1、c29469c7、bab24d3d、22a020fe。

## 频率与资源约束复核

软件首次采集延迟 60 秒，正常或部分成功 24 小时，完全失败 1 小时；后台主动请求只能重发缓存且不改变采集时间表。完整软件 JSON 不随心跳发送；仅首次、变化、未确认或允许的缓存重发上传。最大 2048 项、1 MiB 请求、每值 4096 字节；每个采集/上报任务最多一个在途。不增加常驻轮询线程或数据库。R11 静态 24h/动态 10min、R10 遥测 60s、15s/3s 心跳、首页 10s 与系统盘 60s 保持。

## 杀毒软件兼容审计

软件采集只读本地 HKLM 和已加载普通 HKU 用户的 Uninstall 注册表，使用有限读取缓冲、最小访问权限。不调用 Win32_Product、PowerShell、CMD、WMIC，不加载离线 hive，不模拟用户，不扫描文件，不读取许可证密钥，不修改安全配置。新增首页磁盘查询使用本地固定系统盘官方 API，不访问文件内容。微软文档说明 Win32_Product 查询可能触发 MSI 一致性检查，因此当前实现避免该副作用。注册表信息仍可能不完整、含用户安装路径等敏感数据，服务端应限制访问与日志。此结论仅针对 R12 新增/修改行为；远程支持软件仍可能被企业 AV/EDR 根据类别、签名、信誉和行为检测。不可保证零误报。需在启用防护的代表性 Windows 环境检测最终 MSI 和安装后的程序，不上传含内置 Token 的制品至公开扫描服务，不关闭防护。

参考：
- https://learn.microsoft.com/en-us/windows/win32/api/winreg/nf-winreg-regqueryvalueexw
- https://learn.microsoft.com/en-us/windows/win32/winprog64/shared-registry-keys
- https://learn.microsoft.com/en-us/troubleshoot/windows-server/admin-development/windows-installer-reconfigured-all-applications

## 修复后自检与待验收

已重新读取远程源码及差异，确认本轮仅修改七个直接相关文件（加本报告）；未修改 Cargo.toml/Cargo.lock、现有连接协议、更新架构或发布门禁。确认软件周期、主动请求不触发采集、限量与权限、请求取消、Hash 对应、独立刷新组、单调时钟、版本 Build 1027、TLS 及测试门禁。新增四项测试（软件三项、系统盘一项），五组共 26 个测试函数（API 3、Windows 版本 2、遥测 4、硬件资产 10、软件资产 7），不是已执行通过数量。winreg 0.11.0 的权限常量及 raw_handle 已核对；Windows 原生 API 行为已核对官方文档，锁定 windows 0.61.1 的完整编译仍由 CI 验证。

#73 属于 Review 前源码。本报告提交触发新的测试构建。静态检查未发现其他明确阻断问题，但修正版 Windows 编译/测试/MSI、托盘实机回归、生产 API V1.3 联调、性能和 AV/EDR 实测尚未完成，不判定整体 Review 通过。Stable 仍为 R10 / Build 1025，不发布正式版。

## CI follow-up — 2026-12-09

Initial R12 #73: all focused tests, Rust/Flutter build and MSI upload succeeded. Review candidate #74: Flutter analysis and dependencies succeeded, Rust lib-test compilation failed before tests ran (E0573/E0574/E0412/E0433; six diagnostics from one platform-specific lazy_static macro declaration issue). Corrected in b11780880826c8916a8d42a56ff04d670f7fb6b3: put non-Windows Disks in a separately cfg-gated macro invocation; Windows cache uses a const-initialized static Mutex. No change to data acquisition, refresh cadence, API, dependencies, or release gate. Readback and minimal diff verified. This follow-up triggers a fresh test-only build. R12 final acceptance remains pending successful compilation, tests, MSI, real device/AV/EDR checks and backend interoperability. Stable unchanged. CI additionally warns RUSTDESK_ADMIN_PASSWORD is unset and uses the existing remote-access-password fallback; existing configuration behavior, not changed in this correction.
