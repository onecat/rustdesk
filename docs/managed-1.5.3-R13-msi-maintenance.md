# R13 MSI 维护与卸载入口

## 范围

保留 Windows 已安装程序中的 RustDesk 原生 MSI 条目，供用户及 IT 管理员识别和审计。禁止使用 ARPSYSTEMCOMPONENT 隐藏条目；保留 preprocess.py 的既有校验。使用标准 ARPNOREMOVE=1、既有 ARPNOMODIFY=1 和 ARPNOREPAIR=1，控制传统 ARP 维护按钮。这些属性不是权限控制，现代设置界面效果待实机验证。

显式卸载不再调度/引用旧 VerifyUninstallPassword 自定义操作。Windows Installer 的 perMachine 安装授权和 UAC/组织管理策略负责权限，已提升权限的管理员可正常维护及紧急移除，无需客户端密码。保留既有开始菜单卸载快捷方式、凭证覆盖清理、卸载服务/文件及安装身份，旧 DLL 的未调度导出不再进入 MSI 执行路径。远程访问密码、管理模式密码及其验证不变。

## 管理员维护

使用提升权限的终端和当前实际安装的 MSI 产品代码（由软件资产记录或 HKLM\\Software\\RustDesk\\InstallState\\RustDesk 的 MsiProductCode 获取），执行：

    msiexec /x {ProductCode} /norestart

企业软件管理工具可使用标准 MSI 静默卸载；显式卸载正常清理原每机密码派生覆盖。Windows 管理员权限、组织政策及 UAC 决定实际授权，不承诺每次必弹密码。当前安装为旧 MSI 时仍遵循旧包的卸载行为，升级路径不受本次改动的应用密码门控影响。

## 兼容性

- 不变：ProductCode 生成方式、UpgradeCode、MSI 版本、MajorUpgrade 调度与旧包 UPGRADINGPRODUCTCODE 例外、InstallState/MsiProductCode、原生安装记录和清理逻辑。
- ARPNOREMOVE 会导致原生 ARP UninstallString 不生成。现有 Windows 卸载代码优先使用 InstallState/MsiProductCode，缺失时可由原生 MSI DisplayName/WindowsInstaller 条目匹配，不依赖新的 ARP 字符串。
- 后续 MSI 构建继承属性；不改现有自动更新、远控协议、服务、Flutter/Rust、API、线程、配置目录或资源消耗。
- R13 候选不发布 Stable。

## 验收（尚未执行 Windows 实机）

1. Windows 10/11/Server 新装及从 R12 升级：安装记录可见且无重复旧条目；核实传统 ARP 和现代设置界面各自按钮表现、软件资产采集。
2. 标准用户无法绕过组织/Windows 权限执行 per-machine 卸载；验证 UAC、管理员直接命令、既有快捷方式、企业静默卸载与修复。
3. 升级不要求应用密码，保留已有每机凭证覆盖、ID、配置及原系统服务；显式卸载按原机制清理服务、文件和每机凭证覆盖。
4. 构建 MSI，检查 Property、InstallExecuteSequence 及 CustomAction 表，确保 ARPNOREMOVE=1，ARPSYSTEMCOMPONENT 不启用，VerifyUninstallPassword 不调度/引用；确认构建及实机结果后再判定验收。
