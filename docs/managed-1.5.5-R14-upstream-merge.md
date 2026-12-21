# CatDesk 1.5.5-R14 上游本地合并记录

日期：2026-12-21

## 范围与版本

- 定制起点：`rustdesk-managed-1.5.3-r13`，`d7337e15c00f68f09efe40b9cfc1887ddc90db65`。
- 官方基线：1.5.3 → 1.5.5（`c8fcee54fa301850cbe22190e0c2dc38ba4f67bf`），包含 132 个新增上游提交；采用正式标签，不跟随 nightly。
- 本地候选：`rustdesk-managed-1.5.5-r14`，Managed 版本 1.5.5-R14 / Build 1029 / MSI revision 30001029；API V1.4 不变。
- 本次仅合并源码及必要的版本/构建配置，未推送、未触发 Actions、未发布。Stable 不变。

## 冲突解决和回归范围

| 文件 | 融合处理 |
|---|---|
| `flutter/lib/desktop/pages/desktop_home_page.dart` | 保留 Windows Managed Dashboard 分支和禁用官方更新卡片的条件，吸收上游原生服务缺失提示；不改变 Managed Dashboard 布局。 |
| `src/common.rs` | 保留 Managed 禁止公共 STUN 的原有本地路由检查；同时合并 libsodium 初始化及其他上游变更。 |
| `src/hbbs_http/sync.rs` | Windows 保持空闲 300 秒、活动/内部 tick 3 秒及状态切换补发；非 Windows 使用上游可配置范围及默认值。保留 Managed API Token、限流、资产及配置同步，继承上游取消预设地址簿密码上传的修复。 |
| `src/rendezvous_mediator.rs` | 兼容上游 KCP 标志，默认非直连监听，实际直连监听才设置标志；保留私有服务器与 relay 策略。 |
| `src/server.rs` | `ConnectionMeta` 同时保留 `direct_ip_listener` 与上游 `is_kcp`。 |
| `src/server/connection.rs` | 跟随上游借用 transport 的生命周期、关闭处理，保留固定密码入口限制及入口隔离的会话缓存。 |

其他上游和定制同时变更的文件：`.github/workflows/ci.yml`、`Cargo.toml`、`build.py`、`flutter/lib/common.dart`、`flutter/lib/common/widgets/peers_view.dart`、`flutter/lib/desktop/pages/connection_page.dart`、`flutter/lib/desktop/pages/desktop_setting_page.dart`、`flutter/lib/models/server_model.dart`、`res/msi/Package/Components/RustDesk.wxs`、`src/auth_2fa.rs`、`src/client.rs`、`src/core_main.rs`、`src/flutter_ffi.rs`、`src/ipc.rs`、`src/lang/cn.rs`、`src/lang/en.rs`、`src/lang/tw.rs`、`src/platform/windows.rs`、`src/ui_interface.rs`。这些自动合并路径需要下一阶段 Windows 回归，特别是服务/IPC、远程连接、键盘、剪贴板、MSI 安装升级、界面和 API。

`libs/hbb_common` 升级至 `4aa4ed26519b15ede45ca3fa5b955c687b4cd3ae`。检查了原 pin 到新 pin 的 9 个提交（包括 TCP/WebSocket 错误传递、键盘选项、批量写入保护），11 个网络策略补丁锚点全部匹配；实际应用后 `--check` 成功，再还原干净子模块供构建时正常应用。

R13 原生 MSI 安装记录保持可见，管理员正常维护规则不变；合入上游防火墙规则选择支持。未新增安装条目隐藏参数。

遵循已有定制 CI 策略，不引入上游新增加的自动 PR evidence workflow；保留现有手动构建入口，R14 未加入 push 自动触发分支；Stable 发布门禁不放开。增加已存在的心跳及密码策略测试过滤器，供后续授权编译时运行。

## 静态检查与待验收

- Git 冲突已全部解决；与上游相比，R13 的原 98 个定制文件均仍有定制差异。
- Cargo.toml / Cargo.lock / Flutter pubspec / Managed/MSI 版本与 Build 一致；变更涉及的 YAML、TOML、Python 源码及 WiX XML 解析通过。
- 两个 Flutter bridge 锁文件补丁 `git apply --check` 通过；网络策略脚本应用及校验通过。
- Git whitespace 检查仅有上游原有文档和补丁格式警告，没有本次冲突处理新增警告。
- 未执行 Rust/Flutter 编译、自动化测试、MSI 打包、安装、升级、实机远程会话或网络抓包。不能将静态检查视为验收/完整 Review 通过。
- 后续用户明确授权后，先完成 CI 构建及回归测试；Stable 发布仍须单独批准。
