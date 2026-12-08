# CatDesk 1.5.3-R10 / Build 1025 — approved Stable promotion

用户于 2026-12-08 明确批准直接发布正式版。使用已经成功构建的测试 MSI，不重新编译，不更换二进制产物。

- 来源：GitHub Actions #66 / run 48066789686，artifact 16172984700。
- 源码 SHA：`c7486d4c9d0b39b41a8a6384b78b719a92f01032`。
- MSI：`rustdesk-managed-1.5.3-R10-x86_64.msi`。
- MSI revision：30001025。
- MSI SHA-256：`2b27cf5ed675d3a23e7fc60c3d8989033626a534ca7843cdba046ab39ff74945`。
- MSI 大小：26406912 bytes。
- 发布流程：固定 run、artifact、源码 SHA、ZIP digest、MSI hash/size；验证元数据并检查当前 Stable，发布不可变 Release，再核验发布资产一致性并晋升 Stable（100% rollout，非强制）。
- 此提交仅触发已批准的特定产物晋升，不修改应用代码；普通 push 不晋升 Stable。
- Token 校验、Bridge、Windows MSI 构建及产物上传已确认成功。未独立完成生产 API V1.1 联调、Windows 实机回归及单元测试执行验证；用户指示直接发布，不能将这些未验证项目标记为通过。
- 当前为已批准的发布请求；正式 Release 与 Stable 是否生效以实际 Actions 结果和发布资产为准。

参见 [API V1.1](CATDESK_API_V1.1.md) 和 [功能基线](../CATDESK_FEATURES.md)。

- 发布触发修正：首次 workflow #67 在 Job 启动前失败；修正 YAML 发布条件后重试，仍固定同一个已成功构建的产物。

- Workflow #68 已完成原 MSI 的 ZIP、SHA-256、大小、版本与源码验证，创建 Release 时返回 HTTP 403，Stable 未更新。用户已配置独立发布 Secret `CATDESK_RELEASE_TOKEN`；仅发布 Release 和 Stable 的步骤使用该凭证，构建和产物读取仍使用原 GitHub Token。再次请求晋升同一产物。

## 正式发布结果

- GitHub Actions [#69](https://github.com/onecat/rustdesk/actions/runs/48093142448) 的 publish-release 成功；发布日志 UTC 2026-12-08 15:24:39 确认 Stable 指向 R10。
- [正式 Release](https://github.com/onecat/rustdesk/releases/tag/managed-1.5.3-R10) 已创建，正式 tag 回读指向原构建 SHA；发布资产逐字节比较与 Stable manifest 回读均通过。
- Stable: 1.5.3-R10 / 1025，rollout 100，mandatory false；未重新构建，继续使用原 MSI。
- 发布权限已通过专用 Secret 解决；生产 API 联调、完整实机回归仍未独立执行。
