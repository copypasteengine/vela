# ClashMac Issues 对照调研：Vela 后续改进建议

调研日期：2026-11-04。Vela 基线：v0.1.54，提交 `361048abc72dbb4ce14895378b6ad3466edb0e4a`。

通过 GitHub API 读取 [ClashMac 公开 Issues](https://github.com/666OS/ClashMac/issues) 的开放及关闭记录：共 363 条记录，排除 5 条 Pull Request 后为 **358 条 Issue，其中开放 192 条、关闭 166 条**。扫描全部标题，重点阅读网络恢复、配置、DNS、状态展示、性能和操作效率相关正文，并读取 24 个重点 Issue 的评论线程。广告、重复反馈和与功能无关的讨论不纳入建议。

以下结论来自公开反馈和 Vela 源码对照。本轮未执行真实睡眠、切换网络、第三方 VPN 共存或长时间负载实验；这些场景的风险需要后续验证。Issue 的开关状态不等于功能是否实现：例如 [#38 的维护者回复](https://github.com/666OS/ClashMac/issues/38#issuecomment-3728819141) 说明测试版已支持全局快捷键，但 Issue 仍开放；[#89](https://github.com/666OS/ClashMac/issues/89) 已关闭，维护者回复却是“暂无” WebDAV 计划。

**建议优先处理状态真实性、网络恢复和内网 DNS，再扩展规则与便捷操作。** 对方反馈中多项基础诉求 Vela 已有实现，应把已有能力作为回归基线。

| 顺序 | 方向 | Vela 当前判断 | 价值与工作量 |
| --- | --- | --- | --- |
| 1 | 失败核验的延迟、时间和状态保持一致 | 已确认代码中的展示语义缺陷 | 高价值，小范围修复 |
| 2 | 睡眠唤醒、换网、断网重连后的检查与恢复 | 有心跳及清理，缺少专门的网络生命周期处理；实际故障待复现 | 高价值，跨平台工作量较大 |
| 3 | 内网 DNS、域名专用解析、Fake-IP 例外与 hosts | 明确的功能缺口 | 高价值，中等工作量 |
| 4 | 切换节点后的已有连接处理 | 已有说明和单条结束操作，缺少批量与可选策略 | 中高价值，中等工作量 |
| 5 | GEOSITE / RULE-SET 与订阅导入差异解释 | 明确的兼容性缺口 | 高价值，分阶段实施 |
| 6 | 从活动连接创建规则、复制终端代理命令、全局快捷键 | 明确的操作入口缺口 | 高频操作收益，适合拆成小版本 |
| 7 | macOS / Linux 的 VPN 与路由冲突诊断 | 详细自动诊断目前主要在 Windows | 中高价值，需各平台实机验证 |
| 8 | 隐藏窗口与长时间运行的资源基线 | 已有限流、分页和日志轮转；没有据此确认内存泄漏 | 先测量，再按瓶颈优化 |
| 9 | 客户端版本检查与安装指引 | 有内核更新，缺少独立的客户端更新检查 | 中等价值，依赖更新分发渠道 |

**1. 核验失败后，旧延迟不应显示成刚刚测得的结果。**

参考 [#377](https://github.com/666OS/ClashMac/issues/377)。Vela 的 [`apply_probe_result`](../src-tauri/src/app.rs#L2015) 在后台核验失败时保留旧 `geo` 和 `latency_ms`，同时把 `checked_at` 更新为当前时间；[`NodeView`](../src-tauri/src/state.rs#L348) 原样传递这些字段。[节点列表](../src/components/NodesPage.tsx#L374) 会在地区后标注“历史结果”，但延迟仍按正常数值着色，下面显示新的检查时间。

因此，某节点上次测得 40 ms，本次后台检测失败后，可能同时显示“核验失败”和“40 ms · 刚刚”。这是信息表达不一致；现有 `probe_error` 隔离机制仍会阻止失败节点正常参与选路，不能把展示问题描述为已确认的错误选路。

建议区分“最近尝试时间”和“最近成功时间”。当前核验失败时显示“失败 / 暂不可用”；历史延迟如保留，应单独标明历史值和原成功时间。区分用户取消、检测基础设施失败和节点检测失败，避免把未测到当成节点不可用。

验收：首次成功 → 后台失败 → 重试成功，分别核对列表、排序、托盘、固定节点入口及实际候选；确认旧结果不会获得新时间戳的含义。

**2. 将睡眠唤醒、换网和离线恢复做成明确的运行流程。**

参考 [#317](https://github.com/666OS/ClashMac/issues/317)、[#323](https://github.com/666OS/ClashMac/issues/323)、[#352](https://github.com/666OS/ClashMac/issues/352)、[#365](https://github.com/666OS/ClashMac/issues/365) 和 [#297](https://github.com/666OS/ClashMac/issues/297)。同一种“界面显示运行但网页打不开”可能来自不同原因；[#355](https://github.com/666OS/ClashMac/issues/355) 给出了强制重载丢失监听端口的独立复现，不能据此解释所有睡眠故障。

Vela 已有 [`start_heartbeat`](../src-tauri/src/app.rs#L2407)、系统代理归属检查、监听端口检查、出口复核及 [`cleanup_runtime`](../src-tauri/src/app/connection.rs#L359)。启动时还有真实转发路径的就绪检查。当前未找到操作系统睡眠／唤醒、默认网络变化的专门订阅与恢复流程；持续监听端口仍不等于业务转发可用。

建议监听唤醒、默认网卡／地址变化，在网络稳定后检查控制器、监听、DNS 和实际转发，按失败环节恢复；设置去抖和有限重试，保持用户选定地区和固定节点。用户主动断开后，恢复任务必须失效。未连上互联网时，断开和本地清理仍应可用。不要用一个公网探测地址失败就直接判定整个代理失效。

验收：系统代理／TUN 两种模式分别覆盖长短睡眠、Wi-Fi 与热点切换、有线切换、断网后恢复、助手不响应、手动断开抢占恢复任务；检查用户原有代理设置是否恢复、是否误覆盖其他 VPN、是否出现自动重连循环。此项是优先验证和增强，尚未确认 Vela 已出现同样实机故障。

**3. 增加可维护的内网 DNS 配置。**

参考 [#367](https://github.com/666OS/ClashMac/issues/367)、[#327](https://github.com/666OS/ClashMac/issues/327)、[#326](https://github.com/666OS/ClashMac/issues/326)、[#320](https://github.com/666OS/ClashMac/issues/320) 及 [#34 的具体需求](https://github.com/666OS/ClashMac/issues/34#issuecomment-3635383884)。用户真正需要的包括“公司域名走公司 DNS”和“更新订阅不丢个人设置”。

Vela 的 [`DnsPreferences`](../src-tauri/src/dns.rs#L8) 目前只有引导 IP 和 HTTPS DoH 上游。[运行配置](../src-tauri/src/config.rs#L559) 的 Fake-IP 例外是固定列表；没有用户可配置的 `nameserver-policy`、静态 hosts 和自定义 Fake-IP 例外。订阅 DNS 不覆盖本机偏好是当前明确的产品规则，但也意味着仅添加 DIRECT 规则不一定能解决公司内网解析。

建议先增加“域名 → 指定 DNS／系统 DNS”、Fake-IP 例外和静态 hosts，再补充节点服务器专用解析需求。DNS 测试可输入目标域名，并解释本次采用哪条解析策略。个人 DNS 偏好在订阅更新后保留；导入时说明哪些 DNS 字段未采用，并允许预览后选择导入支持的字段。多订阅冲突时要求明确优先级，避免后导入者静默覆盖本机配置。

验收：公司域名在 DIRECT、系统代理及 TUN 下都使用预期解析器；公共域名保持既有策略；更新订阅、重启、备份恢复后的策略一致；内网解析失败不静默落到公共 DNS。

**4. 明确切换线路对已有连接的影响。**

参考 [#154](https://github.com/666OS/ClashMac/issues/154)、[#69](https://github.com/666OS/ClashMac/issues/69)。已有 TCP／长连接继续使用建立时的出口，本身不代表切换失败。

Vela 的[地区切换提示](../src-tauri/src/app.rs#L1241) 已明确“新连接使用新线路”，[连接详情](../src/components/ConnectionsPage.tsx#L414) 也能结束单条连接。仍缺少“结束该进程／该节点的连接”、批量结束，以及用户可选的“切换时结束受影响连接”。

建议默认保留已有会话，提供按进程、节点或选中项结束的操作，展示预计影响数量；固定节点、自动出口、地区切换使用一致说明。不要每次切换都默认关闭全部连接，以免打断下载和会议。

验收：长连接保留模式下继续原线路，新请求进入新线路；主动结束后应用重连走新线路；不能误关其他地区、直连或新会话的连接。

**5. 补规则集支持，并让导入结果可解释。**

参考 [#159](https://github.com/666OS/ClashMac/issues/159)、[#273](https://github.com/666OS/ClashMac/issues/273)、[#216](https://github.com/666OS/ClashMac/issues/216)、[#200](https://github.com/666OS/ClashMac/issues/200)。

Vela 的 [`MatchType`](../src-tauri/src/models.rs#L386) 尚无 GEOSITE / RULE-SET；[订阅规则解析](../src-tauri/src/subscription.rs#L470) 会跳过这些类型并给出诊断。[YAML 导入](../src-tauri/src/subscription.rs#L372) 主要提取 `proxies` 与 `rules`，不等于完整执行原始 Clash 配置；仅使用 `proxy-providers` 的订阅也缺少完整加载链路。自定义策略组统一映射默认出口，原有多策略组的全部语义不会保留。

建议先扩展导入预览：采用了什么、忽略了什么、目标被映射到哪里，以及哪些规则因此无法生效。再实现规则集管理：资源来源、格式、更新状态、缓存、更新失败保留旧版本、损坏文件拒绝应用。先验证一种规则集格式和更新链路，再扩展 MRS 等格式与代理提供者；将目标映射到 Vela 的地区／节点／默认出口模型。

验收：导入前能看见不支持项；资源下载失败时现有规则继续工作；错误格式不会破坏当前配置；更新订阅不删除用户规则；规则命中解释能指出规则集及实际出口。

**6. 增加三个高频操作入口。**

| 操作 | 参考 | 当前情况 | 建议边界 |
| --- | --- | --- | --- |
| 从连接创建规则 | [#34](https://github.com/666OS/ClashMac/issues/34)、[#349](https://github.com/666OS/ClashMac/issues/349)、[#79](https://github.com/666OS/ClashMac/issues/79) | 连接页已有域名、进程、命中规则；还需切到规则页重新输入 | 从当前连接预填规则草稿，确认范围、目标和优先级后保存；复用现有事务，不直接拼接原订阅 YAML |
| 复制终端代理命令 | [#60](https://github.com/666OS/ClashMac/issues/60) | 已能复制局域网地址，尚无终端命令入口 | 支持 zsh/bash、PowerShell，并提供对应取消命令；取实际监听端口，只作用于当前终端会话 |
| 全局快捷键 | [#38](https://github.com/666OS/ClashMac/issues/38)、[#340](https://github.com/666OS/ClashMac/issues/340) | 有托盘操作，没有系统级快捷键注册 | 显示主窗口、连接／断开、切换路由策略；可配置冲突提示，与托盘复用操作入口及忙碌状态 |

**7. 扩展 VPN 共存诊断，不承诺任意组合共存。**

参考 [#263](https://github.com/666OS/ClashMac/issues/263)、[#332](https://github.com/666OS/ClashMac/issues/332)、[#306](https://github.com/666OS/ClashMac/issues/306)。Vela 的 [`network_diagnostics`](../src-tauri/src/network_diagnostics.rs#L62) 在 Windows 上检查其他接管者，macOS / Linux 目前给出范围说明。系统代理归属监控本身已有三平台实现，不能与这里的路由冲突诊断混为一谈。

建议补充默认路由、虚拟网卡、系统解析器和代理归属的可解释诊断，再设计特定网段排除、公司 VPN／Tailscale 场景。默认路由、DNS、MTU 都可能影响共存，单加一个 IP 排除项并不保证解决。当前 TUN MTU 为固定 9000；应通过受控实验评估可配置项，不把对方评论中“改成 1500”的个案直接当作通用修复。

**8. 把资源消耗转化为可测量的验收指标。**

参考 [#337](https://github.com/666OS/ClashMac/issues/337)、[#359](https://github.com/666OS/ClashMac/issues/359)、[#347](https://github.com/666OS/ClashMac/issues/347)、[#106](https://github.com/666OS/ClashMac/issues/106)。

Vela 已有隐藏窗口暂停快照轮询、增量快照、节点及连接分页、60 个流量采样点，以及每日志文件 2 MiB、3 份归档、7 天清理的[轮转策略](../crates/runtime/src/logs.rs#L17)。这些措施不能替代完整应用的长期测量。[内核监视器](../src-tauri/src/telemetry.rs#L175) 仍持续消费流量、连接和内存流，前端 [`useKernelLive`](../src/useKernelLive.ts#L37) 也未按当前页面或窗口可见性停止消费。

建议建立前台、后台、托盘菜单展开、睡眠恢复和高连接数的 CPU／内存／磁盘写入基线，执行至少一轮 24 小时稳定性测试。分别测主程序、WebView、内核和助手，避免把内核内存当成整个应用占用。根据测量结果按需订阅连接详情、合并更新和降低后台渲染，保留必要的安全检查与恢复能力。当前没有证据可断言 Vela 已存在对方报告的内存泄漏。

**9. 区分客户端更新与内核更新。**

参考 [#373](https://github.com/666OS/ClashMac/issues/373)、[#319](https://github.com/666OS/ClashMac/issues/319)、[#161](https://github.com/666OS/ClashMac/issues/161)。Vela 已有 Mihomo 更新管理，客户端仍依靠 Release 安装包。

建议先提供客户端版本检查、中文更新明细、系统／架构匹配和对应安装包入口，再评估自动安装与回滚。当前 Vela 仓库为私有，实施前需要确定可读取的版本清单和下载渠道；直接访问匿名 GitHub Releases 接口不能作为完整方案。

**已有能力，应继续验证而非重复立项。**

| 对方诉求 | Vela 对照结果 |
| --- | --- |
| 系统代理被其他软件抢占却仍显示接管（[#376](https://github.com/666OS/ClashMac/issues/376)） | 心跳调用三平台 `verify_active`，检测到变化后停止接管并保留他人的设置；补真实软件抢占回归 |
| 重载丢端口（[#355](https://github.com/666OS/ClashMac/issues/355)） | 运行配置明确写入 `mixed-port`；重载取当前端口并拒绝未就绪状态；应继续测热重载后的实际转发 |
| 断网无法关闭 TUN（[#297](https://github.com/666OS/ClashMac/issues/297)） | 清理依赖本地代理恢复、进程停止和本机助手；断开后的公网查询在异步任务中，不是关闭前置条件；补助手无响应和系统恢复实验 |
| 更新订阅丢个人设置（[#191](https://github.com/666OS/ClashMac/issues/191)、[#212](https://github.com/666OS/ClashMac/issues/212)、[#372](https://github.com/666OS/ClashMac/issues/372)） | 本机偏好和用户规则独立保存，已有变更预览与事务回滚；持续验证刷新／恢复后的保留行为 |
| 单节点测试、延迟排序（[#302](https://github.com/666OS/ClashMac/issues/302)、[#262](https://github.com/666OS/ClashMac/issues/262)） | 已有单节点真实出口核验和地区内按延迟排序；修正失败结果展示即可 |
| 链式代理（[#218](https://github.com/666OS/ClashMac/issues/218)） | 参数表单已有前置代理节点，后端有依赖解析、循环检查、名称重写和探测链路；可改善选择体验，无需从零增加协议支持 |
| 局域网连接地址（[#220](https://github.com/666OS/ClashMac/issues/220)） | 设置页已有实际局域网地址、端口及复制按钮 |
| WebDAV / iCloud（[#89](https://github.com/666OS/ClashMac/issues/89)、[#108](https://github.com/666OS/ClashMac/issues/108)） | 已有加密备份、同步预览和冲突保留；iCloud 跨设备实机验证仍需补齐 |
| 多订阅与格式转换（[#210](https://github.com/666OS/ClashMac/issues/210)） | 已支持多订阅共同选路及多种分享链接、Base64、Clash/Mihomo YAML；更适合补过滤／重命名与导入兼容性，再评估可选 Sub-Store 接入 |

**推荐推进批次。**

1. **状态与恢复**：先修旧延迟／新时间混合展示；建立睡眠、换网、离线断开和热重载的回归场景；补有界恢复与故障说明。同时可交付复制终端命令这个小功能。
2. **内网与分流**：内网 DNS、Fake-IP 例外、hosts；连接转规则；切换节点后的批量连接处理；扩展导入预览与首批规则集支持。
3. **平台与长期体验**：macOS / Linux 冲突诊断、全局快捷键、长时间资源测试及优化、客户端更新入口。

自动按 Wi-Fi 切换可留待网络生命周期能力成熟后评估（[#325](https://github.com/666OS/ClashMac/issues/325)、[#346](https://github.com/666OS/ClashMac/issues/346)、[#366](https://github.com/666OS/ClashMac/issues/366)）；macOS 的 SSID 权限、同名网络及权限拒绝都需要明确处理。完整任意脚本覆写、内置浏览器环境、多内核和移动版暂不列入近期批次，它们会显著增加维护面，当前更直接的收益来自上述缺口。
