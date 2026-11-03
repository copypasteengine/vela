# 2026-11-02 托盘图标与菜单精简

用户反馈连接后 macOS 状态栏图标变黑，动态提示撑宽菜单，首页条目过多。最终代码提交为 `0b12b6dd19a96352907f39d3457886de0bde9127`，位于 `tray-native-validation`。

## 修复

- `tray-icon` 的 macOS `set_icon` 会清除 `NSImage.isTemplate`。状态切换改用 `set_icon_with_as_template`，同时更新图片与模板属性。Windows/Linux 改用应用彩色图标作为底图，保留四种状态角标。
- 首页从 20 行缩减为 12 行（含两个分隔线）：状态、连接/断开、连接详情；出口地区、当前地区线路、路由设置、核验与更新；主窗口、设置、退出。
- 实测地区、完整 IP、内核当前线路、流量和提示移入“连接详情”。路由策略/接管方式归入“路由设置”，订阅刷新/地区复核归入“核验与更新”。
- 菜单文本按近似显示宽度截断，节点行保留名称和延迟；完整托盘错误保留，点击提示可在主窗口查看。首页仅显示固定的“有提示”标记。
- 原生菜单展开时延迟文字及列表结构变更，保持位置稳定；关闭后同步。勾选及可用性仍更新。连接状态在别处改变时，旧“连接/断开”文字对应的操作暂时禁用，避免执行相反动作。
- Linux 原生检查发现 Muda 0.20 的子菜单标题位于 GTK 容器内，`set_text` 可能只更新内部状态而不更新实际文字。菜单关闭后仅重新挂载标题改变的子菜单，保证告警标记和策略名称在屏幕上同步。

## 本机验证

- 完整 Rust 回归：157 个应用测试、5 个助手测试、5 个运行时测试，共 167 项通过，包含真实 Mihomo、套接字及退出清理场景。[测试摘要](audit-evidence/2026-11-02-tray-compact-validation.txt)
- `scripts/verify-tray-presentation.py` 启动隔离的真实 Tauri 应用，读取原生 `NSStatusItem` 图片及正式 `NSMenu` 尺寸。未连接、已连接、连接中、告警四种图片的哈希不同，全部保持 `isTemplate=true`；回到未连接时恢复相同图片。
- macOS 首页为 12 行，高 252 点，宽 166–179 点。注入超长错误后首页宽度不变，详情文本正确截断。[原生报告](audit-evidence/2026-11-02-tray-compact-macos.json)
- 测试使用独立配置，模拟连接状态来触发正式图标更新路径，不接管本机代理。本机验证不包含屏幕截图或自动鼠标点击。

## Windows/Linux 原生验证

Actions：https://github.com/copypasteengine/pinroute/actions/runs/41468710600

最终整轮 **success**，两平台前端构建、Rust 回归、测试应用构建与原生交互全部通过。

| 平台 | 完整 Rust 回归 | 原生交互 |
| --- | --- | --- |
| Windows Server 2022 | 应用 151 + 助手 2 + 运行时 4 | 9 组通过 |
| Ubuntu 22.04 / X11 / Openbox | 应用 154 + 助手 5 + 运行时 5 | 9 组通过 |

报告：[Windows](audit-evidence/2026-11-02-tray-compact-windows.json)、[Linux](audit-evidence/2026-11-02-tray-compact-linux.json)。原生截图裁剪：[Windows 首页](audit-evidence/2026-11-02-tray-compact-windows.png)、[Windows 逐层导航](audit-evidence/2026-11-02-tray-compact-windows-routing.png)、[Linux 首页](audit-evidence/2026-11-02-tray-compact-linux.png)、[Linux 逐层导航](audit-evidence/2026-11-02-tray-compact-linux-routing.png)。完整截图和逐步状态保留在 Actions artifacts。

脚本通过真实鼠标移动从首页展开“路由设置 → 流量策略”与“连接详情”，点击原生条目。另验证长提示到达时菜单尺寸稳定，以及勾选同步/回滚、失效固定线路、系统剪贴板、窗口恢复和真实退出清理。测试宿主展开正式托盘使用的同一个原生菜单对象；不覆盖系统通知区域图标入口发现，也不代表所有 Linux 桌面或 Wayland。

逐层导航需要读取附着在父菜单上的 Windows `HMENU`（与独立弹出同一子菜单的句柄不同），并读取 GTK 容器中的实际标题文字。测试已按这些原生差异修正，避免仅验证内部菜单模型。

GTK 标题问题由实际点击复现：第一次选中全局代理后后台 `globalProxy=true`，再次从首页展开菜单仍显示旧策略标题，导致按新标题定位失败。最终修复使重新挂载后的实际标题与后台状态一致；这也是逐层原生导航相对于直接展开内部子菜单新增的验证覆盖。

## 本地预览

已重新执行 `npm run tauri:dev`，通过 `NSWorkspace` 确认主应用 `launched=true`、`hidden=false`，日志无托盘创建或更新错误。用户可直接在本机查看修复后的状态栏和菜单。本分支未触发 main 正式发布。
