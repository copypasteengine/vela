# 手动节点协议参数核对（Mihomo v1.19.33）

状态：已据此完成完整节点模型、12 种协议表单、编辑 / 复制与无损 YAML 视图。清单以实际读取的 Mihomo v1.19.33 上游类型定义为依据。

新编辑器按协议区分认证、TLS、传输和高级参数，保留未被表单识别的原有字段。保存前先校验字段、前置代理引用和循环，再用内置 Mihomo 校验完整候选配置；连接参数变更会使旧核验缓存失效。

字段存在不表示所有组合有效。原生窗口已检查 12 种协议表单和 YAML 往返；真实内核测试覆盖代表配置与非法凭据；本机现有订阅完成实际连接与出口核验。尚未逐一具备全部协议及高级传输对应的真实服务端，不能将配置校验称为每种协议握手通过。具体范围见 [本轮验收记录](product-refinement-audit.md)。

后续完整操作回归发现 12 种协议的 `name` 字段被误标为 YAML 对象，已全部改为普通文本。解锁后的原生界面重新核对全部协议，并实际完成不可达 SOCKS5 节点的新增、编辑、重新核验、复制与分别删除；非法端口被拒，失败节点没有虚假归属地区。最新结果见 [底栏与概览回归验收](dock-overview-regression.md)。

## 编辑器结构

- 基本：服务器、端口、协议对应认证、可选名称。
- 安全：仅相应协议显示 TLS / Reality / 固有 TLS 参数；证书验证默认开启。
- 传输：按协议与传输类型显示相应字段，含 headers 等结构化参数。
- 高级：协议性能 / UDP / 拨号 / 插件参数，显示单位和适用平台。
- 单节点 YAML：完整参数对象的无损视图，表单不能表现的已存在字段不能被删除。
- 新建 / 编辑 / 复制共用模型。配置校验、真实握手、出口核验为不同结果。

## 通用拨号参数

来自 [BasicOption](https://raw.githubusercontent.com/MetaCubeX/mihomo/v1.19.33/adapter/outbound/base.go)，由六个协议的公开配置类型嵌入。内部 proxy:"-" 字段已排除，不能变成用户可填写字段。

`tfo`、`mptcp`、`interface-name`、`routing-mark`、`ip-version`、`dialer-proxy`。

字段有平台及语义约束：例如 routing-mark 不应在不支持的平台伪装成有效选项；dialer-proxy 引用需要检查存在性和循环；TUN 中显式接口与回环地址的处理保持明确。

## 六种现有参数表单对应的完整顶层字段

### Shadowsocks

来源：[ShadowSocksOption](https://raw.githubusercontent.com/MetaCubeX/mihomo/v1.19.33/adapter/outbound/shadowsocks.go)；11 个直接公开字段，另有通用 BasicOption。

`name`、`server`、`port`、`password`、`cipher`、`udp`、`plugin`、`plugin-opts`、`udp-over-tcp`、`udp-over-tcp-version`、`client-fingerprint`。

### VMess

来源：[VmessOption](https://raw.githubusercontent.com/MetaCubeX/mihomo/v1.19.33/adapter/outbound/vmess.go)；34 个直接公开字段，另有通用 BasicOption。

`name`、`server`、`port`、`uuid`、`alterId`、`cipher`、`udp`、`network`、`tls`、`alpn`、`skip-cert-verify`、`name-cert-verify`、`fingerprint`、`certificate`、`private-key`、`servername`、`ech-opts`、`shadow-tls-opts`、`restls-opts`、`jls-opts`、`reality-opts`、`tlsmirror-opts`、`mekya-opts`、`mkcp-opts`、`http-opts`、`h2-opts`、`grpc-opts`、`ws-opts`、`packet-addr`、`xudp`、`packet-encoding`、`global-padding`、`authenticated-length`、`client-fingerprint`。

### VLESS

来源：[VlessOption](https://raw.githubusercontent.com/MetaCubeX/mihomo/v1.19.33/adapter/outbound/vless.go)；31 个直接公开字段，另有通用 BasicOption。

`name`、`server`、`port`、`uuid`、`flow`、`tls`、`alpn`、`udp`、`packet-addr`、`xudp`、`packet-encoding`、`encryption`、`network`、`ech-opts`、`shadow-tls-opts`、`restls-opts`、`jls-opts`、`reality-opts`、`http-opts`、`h2-opts`、`grpc-opts`、`ws-opts`、`xhttp-opts`、`ws-headers`、`skip-cert-verify`、`name-cert-verify`、`fingerprint`、`certificate`、`private-key`、`servername`、`client-fingerprint`。

### Trojan

来源：[TrojanOption](https://raw.githubusercontent.com/MetaCubeX/mihomo/v1.19.33/adapter/outbound/trojan.go)；22 个直接公开字段，另有通用 BasicOption。

`name`、`server`、`port`、`password`、`alpn`、`sni`、`skip-cert-verify`、`name-cert-verify`、`fingerprint`、`certificate`、`private-key`、`udp`、`network`、`ech-opts`、`shadow-tls-opts`、`restls-opts`、`jls-opts`、`reality-opts`、`grpc-opts`、`ws-opts`、`ss-opts`、`client-fingerprint`。

### Hysteria2

来源：[Hysteria2Option](https://raw.githubusercontent.com/MetaCubeX/mihomo/v1.19.33/adapter/outbound/hysteria2.go)；29 个直接公开字段，另有通用 BasicOption。

`name`、`server`、`port`、`ports`、`hop-interval`、`up`、`down`、`password`、`obfs`、`obfs-password`、`obfs-min-packet-size`、`obfs-max-packet-size`、`sni`、`ech-opts`、`skip-cert-verify`、`name-cert-verify`、`fingerprint`、`certificate`、`private-key`、`alpn`、`cwnd`、`bbr-profile`、`udp-mtu`、`handshake-timeout`、`realm-opts`、`initial-stream-receive-window`、`max-stream-receive-window`、`initial-connection-receive-window`、`max-connection-receive-window`。

### TUIC

来源：[TuicOption](https://raw.githubusercontent.com/MetaCubeX/mihomo/v1.19.33/adapter/outbound/tuic.go)；32 个直接公开字段，另有通用 BasicOption。

`name`、`server`、`port`、`token`、`uuid`、`password`、`ip`、`heartbeat-interval`、`alpn`、`reduce-rtt`、`request-timeout`、`udp-relay-mode`、`congestion-controller`、`disable-sni`、`max-udp-relay-packet-size`、`fast-open`、`max-open-streams`、`cwnd`、`bbr-profile`、`skip-cert-verify`、`name-cert-verify`、`fingerprint`、`certificate`、`private-key`、`recv-window-conn`、`recv-window`、`disable-mtu-discovery`、`max-datagram-frame-size`、`sni`、`ech-opts`、`udp-over-stream`、`udp-over-stream-version`。

## 必须保留的协议差异

| 项目 | 核对后的要求 |
| --- | --- |
| SS 插件 | plugin-opts 依插件变化，不能复用 VMess 的 TLS / transport 字段来拼装 |
| VMess | alterId 与 cipher 有独立含义，不能全部固定为 0 / auto 并宣称参数完整 |
| VLESS | flow、encryption、Reality 与 XHTTP 等参数实际存在，当前统一表单不能容纳 |
| SNI | VMess / VLESS 为 servername；Trojan / Hysteria2 / TUIC 为 sni |
| 指纹 | fingerprint 与 client-fingerprint 为不同字段；界面须区分证书指纹与客户端握手指纹 |
| TLS | Trojan / Hysteria2 / TUIC 的固有加密不应给出无效的关闭开关；仍需能配置证书、SNI、ALPN 等适用选项 |
| TUIC | 上游同时存在 token 分支与 UUID + password 分支；认证方式分别校验，不要求 token 模式填写虚假的 UUID |
| Hysteria2 | ports、hop-interval、up / down、obfs 及窗口等不能被一个固定整数端口与密码表单代替 |
| H2 与 HTTP | H2 的 path 为字符串、host 为列表；HTTP 的 path 为列表、headers 值为列表，不能混用 |
| WS 与 gRPC | 除 path / Host / service name 外，还有 early data、headers、gRPC 用户代理、连接与流限制等 |
| 可选值 | “未配置，使用内核默认”与显式 false / 0 / 空字符串要分开，避免表单无意覆盖内核默认 |
| 外部文件 | 证书等路径引用需要可读性及备份可移植性检查，导出列出未包含的外部文件 |

## 本轮读取到的嵌套参数

以下为同一批源文件中的实际配置结构。TLS / ECH / Reality 等定义位于其它文件的部分，不将其标成已完成完整传递审计。

### Shadowsocks 的嵌套结构

- `simpleObfsOption`：`mode`、`host`。
- `v2rayObfsOption`：`mode`、`host`、`path`、`tls`、`ech-opts`、`fingerprint`、`certificate`、`private-key`、`headers`、`skip-cert-verify`、`name-cert-verify`、`mux`、`v2ray-http-upgrade`、`v2ray-http-upgrade-fast-open`。
- `gostObfsOption`：`mode`、`host`、`path`、`tls`、`ech-opts`、`fingerprint`、`certificate`、`private-key`、`headers`、`skip-cert-verify`、`name-cert-verify`、`mux`。
- `shadowTLSOption`：`password`、`host`、`fingerprint`、`certificate`、`private-key`、`skip-cert-verify`、`name-cert-verify`、`version`、`alpn`。
- `restlsOption`：`password`、`host`、`version-hint`、`restls-script`、`fingerprint`、`skip-cert-verify`、`name-cert-verify`、`force-tls12`。
- `jlsOption`：`host`、`username`、`password`、`alpn`。
- `kcpTunOption`：`key`、`crypt`、`mode`、`conn`、`autoexpire`、`scavengettl`、`mtu`、`ratelimit`、`sndwnd`、`rcvwnd`、`datashard`、`parityshard`、`dscp`、`nocomp`、`acknodelay`、`nodelay`、`interval`、`resend`、`nc`、`sockbuf`、`smuxver`、`smuxbuf`、`framesize`、`streambuf`、`keepalive`。

### VMess 的嵌套结构

- `MKCPOptions`：`mtu`、`tti`、`uplink-capacity`、`downlink-capacity`、`congestion`、`write-buffer`、`read-buffer`、`seed`、`header`。
- `MekyaOptions`：`url`、`h2-pool-size`、`max-write-delay`、`max-request-size`、`polling-interval-initial`、`max-write-size`、`max-write-duration-ms`、`max-simultaneous-write-connection`、`packet-writing-buffer`、`kcp`。
- `HTTPOptions`：`method`、`path`、`headers`。
- `HTTP2Options`：`host`、`path`。
- `GrpcOptions`：`grpc-service-name`、`grpc-user-agent`、`ping-interval`、`max-connections`、`min-streams`、`max-streams`。
- `WSOptions`：`path`、`headers`、`max-early-data`、`early-data-header-name`、`v2ray-http-upgrade`、`v2ray-http-upgrade-fast-open`。

### VLESS 的嵌套结构

- `XHTTPOptions`：`path`、`host`、`mode`、`headers`、`no-grpc-header`、`x-padding-bytes`、`x-padding-obfs-mode`、`x-padding-key`、`x-padding-header`、`x-padding-placement`、`x-padding-method`、`uplink-http-method`、`session-placement`、`session-key`、`session-table`、`session-length`、`seq-placement`、`seq-key`、`uplink-data-placement`、`uplink-data-key`、`uplink-chunk-size`、`sc-max-each-post-bytes`、`sc-min-posts-interval-ms`、`reuse-settings`、`download-settings`。
- `XHTTPReuseSettings`：`max-concurrency`、`max-connections`、`c-max-reuse-times`、`h-max-request-times`、`h-max-reusable-secs`、`h-keep-alive-period`。
- `XHTTPDownloadSettings`：`path`、`host`、`headers`、`reuse-settings`、`server`、`port`、`tls`、`alpn`、`ech-opts`、`shadow-tls-opts`、`restls-opts`、`jls-opts`、`reality-opts`、`skip-cert-verify`、`name-cert-verify`、`fingerprint`、`certificate`、`private-key`、`servername`、`client-fingerprint`。

### Trojan 的嵌套结构

- `TrojanSSOption`：`enabled`、`method`、`password`。

### Hysteria2 的嵌套结构

- `Hysteria2RealmOption`：`enable`、`server-url`、`token`、`realm-id`、`stun-servers`、`sni`、`skip-cert-verify`、`name-cert-verify`、`fingerprint`、`certificate`、`private-key`、`alpn`。

## 其它已有导入能力

当前分享链接解析还识别 SSR、Hysteria、AnyTLS、Snell、SOCKS5、HTTP(S)，但没有对应的完整参数表单。方案将这些入口纳入统一能力清单；其专用字段需继续核对当前内核定义，暂不以猜测填入本审计。

YAML 是单节点代理对象入口，不接受全局内核配置来覆盖控制器、脚本或应用生成的路由。未来内核新增字段可以保留并标明支持情况，不能把内核对未知字段的宽松忽略当成支持证明。

## 实施验收

1. 每项字段能从表单序列化到正确内核键，单位与默认语义正确。
2. YAML → 表单 → YAML 不丢已有配置，编辑保留节点 ID 和有效引用。
3. 切换协议后隐藏参数不串用；切回恢复本协议草稿。
4. 非法认证、证书、Reality / transport 组合在保存前明确报错。
5. 用实际内核校验，常用路径用真实服务器 / 可控网关握手；错误保留当前有效连接和输入。
6. 保存完整字段不等于可用性已经核验；变更拨号与认证参数使旧核验结果失效。
