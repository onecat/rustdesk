# CatDesk 1.5.3-R9 / Build 1024: authenticated device telemetry candidate

基线：已发布 R8 / Build 1023（fc18f289f060f97a42dc08e5d5ffda59c84b3495）。按 CatDesk API Token 接口规范 V1.0，仅修改客户端设备上报与审计请求，不修改 JSON、路径、成功响应、远程认证或更新机制。

## 部署前提

在 GitHub 仓库 Settings → Secrets and variables → Actions 增加 repository secret `CATDESK_API_TOKEN`，与服务端配置使用同一个随机 32 字节 Token；支持 64 位十六进制或 43 位无填充 Base64URL。不得使用真实 Token 作为源码、日志、URL、命令行参数或文档示例。构建前置校验失败即终止，缺失凭证的本地开发版不发送匿名请求。已编译的 Token 可被逆向提取，仍需要服务端限流、设备授权和容量限制。CI 仅在必要构建步骤注入 Token，禁止保存含凭证编译产物的 Rust cache。

## 实施

- `src/hbbs_http/managed_api.rs`：Windows 定制版专用 HTTPS 请求，限定域名、443 端口和六个精确路径；每请求附加 Bearer，拒绝重定向，严格校验证书，不使用旧不安全 TLS 缓存。支持原配置的 HTTP/HTTPS/SOCKS 代理（HTTPS 隧道保持服务端证书校验）。暂不使用 rendezvous raw TCP API 代理，因为无法确认代理至 API 服务的严格 TLS；普通远程连接和其他 API 的原路径未改变。此为对 V1.0 TCP 兼容要求的安全优先取舍，恢复该回退需独立验证服务端代理安全。
- `sync.rs`：三个同步请求均使用专用封装，只有 2xx 可解析成功响应；401/403 最少 300 秒退避，429 默认 60 秒或采用 Retry-After（上限 900 秒）并抖动；正常心跳周期及 JSON 不变。当前私有域名不触发 sysinfo_ver。
- `connection.rs`：三类审计使用共用封装，保留 nonce、最多三次、10/30 秒退避及 120 秒重试期限；429/5xx Retry-After 有界，超出期限则不继续重试；401/403 不重试。进程级认证冷却抑制重复被拒绝的上报。
- 成功响应最多 256 KiB，错误正文不解析、不记录；不记录凭证或包含凭证的响应。
- 服务端须先支持新 Token，再部署测试版；全部升级并联调后才关闭 R8 匿名兼容。R9 推送只构建测试 MSI，不发布 Stable。

## 验收

源代码单元测试覆盖目的地址白名单、Token 格式与 Retry-After 边界。Windows MSI 构建须通过；测试六个路径（sysinfo_ver 可用测试环境单独验证）、错误 Token、重定向、无效证书、429、系统信息确认文本、审计空响应、nonce 去重、服务端 401/403 退避及正常连接功能。生产服务端未在本次修改范围内。

## 后续接口版本

R9 的原始认证方案仍有效。R10 / Build 1025 在原字段上追加设备遥测字段，详见 [CatDesk API V1.1 接口扩展规范](CATDESK_API_V1.1.md)。此处的“JSON 不变”仅描述 R9 认证改造阶段；R10 保持原字段兼容，但新增可选字段。
