# TUN 内网兼容与「内网直连」设置重构（2026-12-24）

## 现象与根因

系统代理模式下，只有遵循系统代理设置的软件会走 Vela；macOS / Windows / Linux 的代理忽略列表会跳过 localhost、私有网段和用户填写的公司域名，所以内网通常可用。切到 TUN 后整机流量（包括 DNS）进入虚拟网卡，原来的忽略列表完全不参与内核配置，于是出现断崖式差异。

旧配置生成（`src-tauri/src/config.rs::root_base`）的实际行为：

| 场景 | 旧行为 | 结果 |
| --- | --- | --- |
| 访问内网 IP / 主机名 | `tun.auto-route: true`，未配置任何默认 `route-exclude-address` | 私有网段、mDNS/SSDP 组播也进入 TUN；没有私有直连规则时命中 `MATCH,PIN-CURRENT` 被送往代理 |
| 解析 `printer.local` 等 | `fake-ip-filter` 有 `*.local`，但默认 `nameserver` 只有 AliDNS / DNSPod 公共 DoH，没有对应 `nameserver-policy` | 过滤了 Fake-IP，却把真实查询发给公共 DoH，返回 NXDOMAIN |
| 访问 `git.corp.example.com` 等公司域名 | 不在 `fake-ip-filter`，也不是任何规则的目标 | 得到 Fake-IP 后命中兜底代理；公共 DoH 也不可能知道公司内网记录或内外网同域记录 |
| 连接 DHCP / VPN 下发的 `corp.example.com` 搜索域 | 未读取系统搜索域 / 分流域 | 同公司域名，解析与路由都错 |
| 关闭「智能 DNS 解析」后使用 TUN | `dns.enable: false` 且不写 `dns-hijack`，但 TUN 仍接管 53 端口 | 被捕获的 DNS 包按普通流量走代理/规则，解析直接失效 |
| 自定义 Fake-IP 落入私有段 | 没有内置排除项，但简单追加私有段会吞掉虚拟地址池 | 需要避免自动排除与 Fake-IP 池重叠 |

此外，旧设置页把「系统代理忽略列表」「连接兼容性（MTU / 网段 / 网卡范围）」「指定网站解析」「设备网址」「解析兼容性」等高级项全部平铺，且同一个内网需求分散在系统代理列表、TUN 排除网段、DNS 指定网站三处，术语（Fake-IP、引导 DNS、直连出口 DNS、直连查询遵循策略）没有面向任务解释。

## 设计：一个共享意图，三层落地

新增 `src-tauri/src/intranet.rs`，把现有 `SystemProxyBypassPreferences` 从“系统代理忽略列表”升级为共享的**内网直连**策略。没有新增需要用户理解的配置字段，旧数据与旧备份直接沿用。

自动模式（`useDefaults: true`，默认）会生成三部分：

1. **路由排除** `tun.route-exclude-address`
   - `10/8`、`172.16/12`、`192.168/16`、`127/8`、`169.254/16`、`100.64/10`、`224/4`、`240/4`
   - `::1/128`、`fc00::/7`、`fe80::/10`、`ff00::/8`
   - 当前网络的 DNS 服务器（macOS / Linux 可检测到；已被更宽网段覆盖的自动省略，公网解析器补 `/32` 或 `/128`）
   - 用户明确填写的 IP / CIDR，以及保留给高级用户的 `tun.excludedRoutes`
   - 与 Fake-IP 池重叠的自动条目会被跳过；用户显式排除与 Fake-IP 冲突仍沿用原有校验报错。
2. **DNS 分流** `dns.nameserver-policy` / `dns.proxy-server-nameserver-policy`
   - 本地后缀与反向区 → `system`
   - 操作系统检测到的搜索域 / 分流域（如 `corp.example.com`）→ `system`
   - 用户额外填写的域名 → `system`
   - 同时合并进 `proxy-server-nameserver-policy`，节点服务器若使用公司内网主机名也能解析。
   - **不覆盖显式策略**：高级 DNS 中为同一域名 / 同一后缀指定的解析器、hosts 优先级更高。
3. **规则** `rules`（仅 TUN 运行时生成，排在所有用户规则与 `MATCH` 之前）
   - 内置本地后缀：`DOMAIN-SUFFIX,local,DIRECT` 等
   - 自动搜索域与用户 `*.域名`：`DOMAIN-SUFFIX,<域名>,DIRECT`
   - 用户精确域名：`DOMAIN,<主机名>,DIRECT`
   - 即使公司域名被公司 DNS 解析为公网地址（内外网同域），TUN 中的连接仍会命中直连规则；这也不受「全局」模式忽略普通用户规则的影响。

Fake-IP 的取舍：

- `.local` / `.lan` / `.internal` 等**本地后缀**加入 `fake-ip-filter`，应用得到真实局域网地址，适合打印机、NAS、mDNS 周边工具；这些地址通常落在路由排除范围，连 TUN 都不进入。
- 自动搜索域、用户显式公司域名**保留 Fake-IP 映射**，由 mihomo 在直连拨号时按 `nameserver-policy` 查询真实地址。使用内置 Mihomo v1.19.33 做过本地回环实测：`nas.corp.test`（Fake-IP 198.18.x）命中 `DomainSuffix(corp.test) using DIRECT`，随后经专用解析器取得 127.0.0.1 并成功直连；被过滤的域名则直接返回真实解析结果。两种路径均可直连。
- 用户若在高级规则里为某域名显式指定了专用 DNS，该域名按旧逻辑进入 `fake-ip-filter` 返回真实地址，并优先使用用户解析器，自动策略不会抢占。
- 保留原有 `localhost.ptlogin2.qq.com`、`*.msftconnecttest.com`、`*.msftncsi.com` 连通性检查例外（扩展为 `+.` 以覆盖多级子域）。

关闭“自动放行本机、局域网和内网域名”即完全手动：不生成任何自动网段、自动后缀、系统搜索域、内置规则，只保留用户显式条目与上述无路由影响的连通性检查过滤；需要时仍可在规则页自建直连规则。

## 系统 DNS 发现

新增 `src-tauri/src/system_dns.rs` 与只读命令 `get_system_dns_info`：

- macOS：解析 `scutil --dns`，收集全局搜索域、命名服务器，以及带自己 nameserver 的 scoped split-DNS `domain`；跳过 `options: mdns` 的特殊块。
- Linux：`/etc/resolv.conf` 的 `nameserver` / `search` / `domain`，并合并 `resolvectl domain` 的路由域（跳过 `~.`）。
- Windows：域账号环境变量 `USERDNSDOMAIN`；实际查询由 mihomo 的 `system` 解析器使用完整系统配置。非域账号或多自定义后缀时在「内网直连」追加公司域名即可。
- 配置构建路径使用 3 秒短缓存，避免逐节点探测时反复启动 `scutil`；设置页刷新直接读取最新值。

`get_system_dns_info` 只返回 DNS 服务器与后缀名称，不包含订阅、节点、凭据或查询内容。

## TUN 下关闭智能 DNS 的修复

`enable_tun && !dns_enhanced` 时生成：

```yaml
dns:
  enable: true
  enhanced-mode: redir-host
  nameserver: [system]
  proxy-server-nameserver: [system]
tun:
  dns-hijack: [any:53, tcp://any:53]
```

非 TUN 的系统代理模式仍保持原语义：关闭即 `dns.enable: false`。该配置已由内置 Mihomo `-t` 校验通过。

## 热更新

`set_system_proxy_bypass` 在已连接 TUN 时改走 `transact_routing_data`：候选配置完整校验后通过控制器热重载，失败恢复旧内核配置与旧设置；`needs_core_config_validation` 已纳入该字段。断开状态保存下次连接生效；已连接系统代理时继续原有 OS 绕过列表即时应用。TUN 的 MTU / 网卡范围 / 用户原始 `excludedRoutes` 仍在 TUN 已连接时要求先断开，避免在活动虚拟网卡上做高风险改动。

## 设置页信息架构

- 「DNS 与解析」更名为「内网与 DNS」。
- 顶部常驻 **内网直连** 卡片：一个自动开关、当前网络实际识别到的 DNS 与内网域名（可刷新）、可选的额外域名 / 地址文本区。强调“系统代理与 TUN 同时生效”。
- **普通网站解析**：智能 DNS 开关移至真实控制对象旁边；推荐 DoH 一行摘要；直接出口 DNS 等收进「高级解析选项」折叠。
- 指定网站解析、设备网址映射、解析例外与虚拟地址段合并进「高级 DNS 规则」折叠。默认首屏只有内网直连与普通网站解析两个任务块。
- **TUN 兼容性**：默认只显示“内网流量默认不进入 TUN”的状态说明与一个折叠的「高级 TUN 选项」（MTU、额外放行地址、网卡接管范围）。已有自定义值的用户仍直接看到展开的值，可一键恢复默认后折叠。
- 设置搜索仍能找到被折叠的专家项，跳转时自动展开祖先 `details`。所有样式使用现有深 / 浅主题 token。

## Windows 断开后的 DNS 缓存残留（后续修复）

Windows 的 sing-tun 在 `NativeTun.Close()` 中调用 `windnsapi.FlushResolverCache()`，但 Vela 的 Windows 助手/本地内核是用终止进程方式停止 mihomo 的，不会执行这段优雅关闭。TUN 模式下 Windows DNS Client 可能继续缓存 mihomo 返回的 Fake-IP（`198.18.x.x`），于是断开后、甚至之后切到系统代理模式仍会把域名拨到已消失的虚拟地址；双网卡环境下看起来像出口和 DNS 一起被搞乱。

修复：共享 `vela_runtime::flush_dns_cache()` 在 Windows 调用 `dnsapi!DnsFlushResolverCache`，失败回退隐藏窗口的 `ipconfig /flushdns`。调用点：助手 `stop_child_locked`（含心跳丢失、升级、服务停止）、应用 `cleanup_runtime`（断开/切换）、`RunEvent::Exit`、`State::new` 启动恢复、以及「诊断 → 清理残留状态」。macOS / Linux 保持原有信号优雅停止路径，此函数为空操作。

## 验证记录

- `cargo test --manifest-path src-tauri/Cargo.toml --lib --offline`：通过，含新增的自动计划、手动退出、显式策略优先、Fake-IP 重叠、系统 DNS 解析、TUN 系统解析回退与内置 Mihomo `-t` 校验。
- 使用仓库内置 Mihomo v1.19.33 对生成的两份配置（智能 DNS 开 / 关）执行 `-t` 均成功。
- 本地回环 Mihomo 实验验证 `nameserver-policy` + `fake-ip-filter` + `DOMAIN-SUFFIX DIRECT` 对 Fake-IP 与真实地址两种公司域名的直连拨号路径。
- `npx tsc --noEmit`、`npm run build` 通过。
- `npm run test:ui`（Chrome + 生产前端 + 生产 Rust 后端 fixture）通过，已同步更新折叠面板、更名后的导航与共享直连名单用例。
- 未在真实公司网络 / 真机 TUN 上做接管测试：TUN 需要系统助手授权并会改变本机路由，本次只验证配置生成、内核接受性、回环行为与设置交互。实际升级后建议在公司的 Wi‑Fi / VPN 环境下连接 TUN，依次验证内网域名解析、内网 Web 服务与非 HTTP 内网端口。
