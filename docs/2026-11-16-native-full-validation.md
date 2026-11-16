# 2026-11-16 本地桌面客户端真实操作验收

本轮在 macOS arm64 上真实启动 Vela `.app`，通过系统 Accessibility、键盘事件和原生文件窗口操作客户端，没有使用浏览器模拟、Playwright、DOM 脚本或伪造节点出口信息。覆盖六个主要页面和核心操作流程；这不是 Windows 实机验收，也不能据此宣称所有平台、所有功能均已通过。

最终从空数据启动的生产流程重跑：`production-verified/report.json` 全部 16 项通过；设置套件 32 项、真实连接套件 6 项、历史与快捷键回归套件 5 项通过。项目内保留精简结果：[验收摘要](audit-evidence/2026-11-16-native-full-summary.json)。各套件存在范围重叠，这些数量不是代码覆盖率。

## 构建和隔离

- `npm run build` 通过；Tauri debug `.app` 构建通过。
- 固定测试二进制：`target/debug/bundle/macos/Vela.app/Contents/MacOS/vela`。
- 包标识：`app.vela.acceptance.20261116`，与现有客户端数据隔离。
- 编译包含 `tray-smoke`。生产流程测试不设置测试通道环境变量，执行真实 AppState 启动；设置、连接、历史回归套件使用独立测试目录和明确的测试初始状态。后者不能代替生产启动验证。
- 生产流程中的订阅由真实本地 HTTP 服务提供；连接测试运行真实 Mihomo 和 TCP 服务。未接管宿主系统代理或 TUN，未写入个人云服务。
- 原始证据根目录：`/tmp/vela-native-full-20261116`。临时目录中的证据不是长期归档，本文件记录结论及复现入口。

## 已通过的真实操作

| 范围 | 操作和断言 | 证据目录 |
| --- | --- | --- |
| 生产启动与导航 | 空数据启动、内置核心就绪，进入概览、连接、节点、规则、订阅、设置 | `production-current`、`production-verified` |
| 规则 | 非法输入、URL 规范化、搜索、启停、编辑、取消删除、确认删除；核对真实持久化状态 | 同上 |
| 手动节点 | 非法链接校验、YAML 添加和编辑；不可访问测试端口保持未验证状态 | 同上、`backup-final` |
| HTTP 订阅 | 下载预览、确认导入、自动更新开关、停用和恢复、刷新取消和确认；取消时保留旧节点，确认后替换节点 | `production-current`、`production-verified` |
| DNS 与网络设置 | 非法值保留并提示，独立保存和草稿保留，IPv4/IPv6 hosts、例外和默认值恢复，保存后真实 DNS 查询；TUN 参数保存和恢复默认 | `settings-functional-3/native-settings-ewt3efpv` |
| 终端命令 | 未连接时六组命令复制，核对真实局域网地址和自定义端口 | 同上 |
| 快捷键 | 系统注册、录制不误触发、Escape 取消、离开设置恢复原快捷键，隐藏窗口后通过系统快捷键恢复 | 同上、`review-final/native-review-hkmao90o` |
| 真实传输与图表 | Mihomo 实际传输 74,448,896 字节；切换页面和隐藏恢复后流量历史继续；断开后清空历史和停止核心 | `settings-functional-3/native-settings-ewt3efpv` |
| 连接管理 | 真实流量出现在列表、搜索、详情、按 IP 创建规则预填和取消；单条结束、批量取消和确认；读取 socket 验证连接确实终止 | `connections-final`，6 项通过，源服务发送 1,462,272 字节 |
| 诊断与日志 | 系统真实网络检查、重新检查、读取日志、来源不可用提示、搜索无结果 | `production-current`、`production-verified` |
| 自动快照 | 快照列表、恢复预览、取消保持数据；另验证实际快照恢复后静默启动设置立即刷新 | `production-current`、`review-final/native-review-hkmao90o` |
| 加密备份 | 空密码和重复密码校验、系统 Save 窗口导出、错误密码拒绝且数据保持、系统 Open 窗口导入、正确密码预览和确认恢复，核对节点和订阅 | `backup-final`；导出文件 1,734 字节，另存 SHA-256 |
| 生命周期 | 原生红色关闭按钮隐藏，第二实例唤回已有窗口，退出和重启后节点及订阅保持 | `production-followup` |
| 数据删除 | 删除订阅先取消再确认、关联订阅节点删除而手动节点保留，再删除手动节点 | `production-followup` |
| WebDAV 回归 | 使用隔离凭据服务保存设置，访问真实本地 HTTP WebDAV 历史；请求期间禁止切换服务，返回对应服务和保留数量 | `review-final/native-review-hkmao90o`，5 项回归通过 |

## 本轮发现并修复

助手未安装且没有本地日志时，`helper_logs` 原来直接返回错误，导致诊断面板无法展示日志。现在保留可用日志，并将“助手日志暂不可用”列为来源状态。已重新构建 `.app` 并在真实客户端的诊断页面验证读取和过滤。

测试驱动也修正了当前界面字段名称、折叠项、英文原生 Save/Open/Cancel 控件，以及原生文件窗口需要全局键盘事件的问题。这些是测试脚本故障，不列为产品缺陷。早期报告中的失败保留原样，不能把它们当作整套测试通过记录；应结合后续通过报告。

## 稳定性与代码检查

- 真实客户端完成 300 秒采样，147 个样本、无采样缺口，结束后原生页面操作仍响应。
- 所采进程树 RSS 从 211,877,888 到 211,992,576 字节，峰值 211,992,576 字节。此范围不保证包含分离的 WebView/助手服务，不能作为整个软件内存总量。
- 证据：`production-current/soak/status.json`。五分钟观察不能证明长期无泄漏，也不能验证用户所述 Windows 长时间运行超时。
- Rust workspace 测试：308 + 8 + 5 = 321 项通过。未配置浏览器测试入口，没有运行浏览器。修复后另跑网络告警清理定向测试通过。
- Python 测试脚本语法检查与 `git diff --check` 通过。

## 未完成的覆盖边界

1. **Windows 实机**：当前仅有 macOS，没有可用 Windows 桌面或虚拟机。UAC 是否实际弹出、助手服务安装/卸载、Windows 原生路由检查与长时间运行，均没有实机通过结论。此前的 Windows 模块独立交叉编译检查不能代替运行。
2. **系统网络接管**：宿主已有 Shadowrocket 的 utun6 广域路由；生产客户端如实识别并阻止冲突。没有关闭用户 VPN，也没有测试成功接管系统代理/TUN、真实远端代理出口或多 VPN 共存。loopback 真实传输通过不等于上述功能通过。
3. **云同步完整往返**：本地 WebDAV 设置和历史请求已通过；真实云服务、iCloud、多设备冲突、上传下载完整往返仍未验收。早期钥匙串认证失败在固定 `.app` 重测时未复现，没有修改或解锁用户钥匙串。
4. **系统生命周期**：未执行真实系统睡眠/唤醒、切换 Wi-Fi、断网重连、重启登录自启、24 小时运行、发布包升级或核心在线升级。
5. **视觉证据**：系统截图返回 `could not create image from window`。保留了原生 Accessibility 树、操作记录、客户端日志、持久化状态及网络断言，但不能据此宣称像素级视觉验收通过。
6. **其他平台与协议**：Linux、Windows 安装包，以及所有协议与远端服务组合未穷举；托盘全部菜单逐项鼠标操作也未在本轮完整覆盖。

## 复现入口

使用已构建的 `.app` 内二进制，避免开发热重载覆盖 `target/debug/vela` 后改变运行模式。生产套件要求全新隔离标识对应的数据目录；`--reuse-data` 仅配合明确的 `--only` 补测，禁止指向日常使用数据。

```sh
python3 scripts/verify-native-full.py --binary '<Vela.app>/Contents/MacOS/vela' --data '<隔离 Application Support 目录>' --out '<新证据目录>' --driver '<native-accessibility 编译程序>'
python3 scripts/verify-native-connections.py --binary '<Vela.app>/Contents/MacOS/vela' --out '<新证据目录>' --driver '<native-accessibility 编译程序>'
python3 scripts/verify-native-settings.py --binary '<Vela.app>/Contents/MacOS/vela' --out '<证据目录>' --driver '<native-accessibility 编译程序>' --allow-missing-screenshots
python3 scripts/verify-native-review.py --binary '<Vela.app>/Contents/MacOS/vela' --out '<证据目录>' --driver '<native-accessibility 编译程序>' --allow-missing-screenshots
```

测试需要操作原生客户端窗口，会临时占用键盘焦点。
