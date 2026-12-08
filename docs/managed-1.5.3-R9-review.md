# CatDesk 1.5.3-R9 / Build 1024 — Review 与测试构建记录

日期：2026-12-08  
开发分支：`rustdesk-managed-1.5.3-r9`  
API 改造提交：`2adc5d8560401c6af37bf98066bb339ff25bdd56`  
正式基线：R8 / Build 1023；功能矩阵见 [CATDESK_FEATURES.md](../CATDESK_FEATURES.md)。

## 本次静态 Review

范围：R9 七个变更文件及关联的 API 地址生成、代理配置、Windows 文件名配置锁、Cargo 依赖、build.py 和 MSI 构建流程。

| 项目 | 静态检查结果 |
|---|---|
| API-01 | 六条精确路径、固定 HTTPS host/443、拒绝 userinfo/query/fragment/非规范地址；Bearer 仅由专用请求附加 |
| API-02 | Rustls、严格证书验证、禁止重定向及匿名回退；不复用旧 TLS 降级逻辑 |
| API-03 | 保留显式代理配置；该六路径不走 raw TCP API 代理；须实测代理兼容性 |
| API-04 | 2xx 才返回成功内容；401/403、429 冷却及正常调度逻辑存在 |
| API-05 | 保留 nonce、三次尝试及退避；检查 120 秒内启动重试限制（非整个网络请求的硬超时） |
| API-06 | 256 KiB 成功正文限制；非 2xx 正文不解析；检测成功正文中的明文 Token |
| API-07 | GitHub Secret 格式校验、构建步骤注入、Rust cache 禁止保存；用户确认已设置 Secret，CI 实际校验仍未执行 |
| API-08 | 原调用点和 JSON 结构保留；服务端兼容性和审计落库须实测 |
| REL-01/02 | R9/1024 元数据一致；push 只构建测试包，publish-release 仅在显式 workflow_dispatch 且 publish_release 为 true 时运行 |

本次未执行 Windows 编译、单元测试或服务端集成测试；不能将静态检查标记为运行时 PASS。未发现要求立即改动 R9 核心设计的明确阻断项。

## 待验证与已知限制

- 当前私有 API 的正常 heartbeat 流程不会触发 sysinfo_ver；专项测试应直接覆盖认证封装及服务端路径，不以日常心跳作为证明。
- 编译内置 Token 可被提取，服务端仍须限流和设备授权。
- 已共享的严格 HTTP client 在同步线程和审计任务并发情况下需验证连接复用及运行时生命周期；验证 HTTP/HTTPS/SOCKS 代理、证书失败、重定向、401/403/429、异常响应、审计 nonce 及正常连接。
- 检查 Secret 格式、编译产物、构建日志不含明文凭证；不要将真实 Token 写入本文件。
- R8 匿名兼容仅在迁移完成后关闭。未对生产 API 发送测试数据。

## 测试构建

用户已确认仓库配置 `CATDESK_API_TOKEN`，批准继续 R9 实施。此文档提交用于触发 R9 已配置的 push 测试构建，不改变客户端代码、版本、发行资产或 Stable manifest。实际 Actions run、Secret 验证、MSI 和测试结果须以 GitHub 运行记录为准。

- [ ] GitHub Actions Secret 校验成功
- [ ] Windows x64 MSI 构建成功，产物包含 R9/1024 与 SHA-256 元数据
- [ ] API 单元测试与客户端/服务端联调
- [ ] Windows 实机验收及 R8 回归
- [ ] 用户批准正式发布后才晋升 Stable

