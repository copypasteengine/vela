// Audited against Mihomo v1.19.33 adapter/outbound option types.
// Nested maps use a typed YAML value editor; unknown existing keys are preserved.
export type NodeField = { path: string; label: string; type: "text" | "number" | "bool" | "list" | "object"; group: string; choices?: string[]; secret?: boolean; help?: string };
export const PROTOCOL_FIELDS: Record<string, { label: string; fields: NodeField[] }> = {
  "ss": {
    "label": "Shadowsocks",
    "fields": [
      {
        "path": "name",
        "label": "名称",
        "type": "text",
        "group": "基本信息"
      },
      {
        "path": "server",
        "label": "服务器",
        "type": "text",
        "group": "基本信息"
      },
      {
        "path": "port",
        "label": "端口",
        "type": "number",
        "group": "基本信息"
      },
      {
        "path": "password",
        "label": "密码",
        "type": "text",
        "group": "基本信息",
        "secret": true
      },
      {
        "path": "cipher",
        "label": "加密方式",
        "type": "text",
        "group": "基本信息"
      },
      {
        "path": "udp",
        "label": "允许 UDP",
        "type": "bool",
        "group": "高级参数"
      },
      {
        "path": "plugin",
        "label": "插件",
        "type": "text",
        "group": "高级参数",
        "choices": [
          "obfs",
          "v2ray-plugin",
          "gost-plugin",
          "shadow-tls",
          "restls",
          "jls",
          "kcptun"
        ]
      },
      {
        "path": "plugin-opts",
        "label": "插件参数",
        "type": "object",
        "group": "高级参数"
      },
      {
        "path": "udp-over-tcp",
        "label": "UDP over TCP",
        "type": "bool",
        "group": "高级参数"
      },
      {
        "path": "udp-over-tcp-version",
        "label": "UDP over TCP 版本",
        "type": "number",
        "group": "高级参数"
      },
      {
        "path": "client-fingerprint",
        "label": "客户端握手指纹",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "tfo",
        "label": "TCP Fast Open",
        "type": "bool",
        "group": "拨号设置"
      },
      {
        "path": "mptcp",
        "label": "多路径 TCP",
        "type": "bool",
        "group": "拨号设置"
      },
      {
        "path": "interface-name",
        "label": "绑定网卡",
        "type": "text",
        "group": "拨号设置"
      },
      {
        "path": "routing-mark",
        "label": "路由标记（Linux）",
        "type": "number",
        "group": "拨号设置",
        "help": "仅适用于 Linux；macOS 不设置此项"
      },
      {
        "path": "ip-version",
        "label": "IP 版本偏好",
        "type": "text",
        "group": "拨号设置",
        "choices": [
          "dual",
          "ipv4",
          "ipv6",
          "ipv4-prefer",
          "ipv6-prefer"
        ]
      },
      {
        "path": "dialer-proxy",
        "label": "前置代理节点",
        "type": "text",
        "group": "拨号设置",
        "help": "引用现有节点名称，不能形成循环"
      }
    ]
  },
  "ssr": {
    "label": "ShadowsocksR",
    "fields": [
      {
        "path": "name",
        "label": "名称",
        "type": "text",
        "group": "基本信息"
      },
      {
        "path": "server",
        "label": "服务器",
        "type": "text",
        "group": "基本信息"
      },
      {
        "path": "port",
        "label": "端口",
        "type": "number",
        "group": "基本信息"
      },
      {
        "path": "password",
        "label": "密码",
        "type": "text",
        "group": "基本信息",
        "secret": true
      },
      {
        "path": "cipher",
        "label": "加密方式",
        "type": "text",
        "group": "基本信息"
      },
      {
        "path": "obfs",
        "label": "混淆方式",
        "type": "text",
        "group": "高级参数"
      },
      {
        "path": "obfs-param",
        "label": "混淆参数",
        "type": "text",
        "group": "高级参数"
      },
      {
        "path": "protocol",
        "label": "SSR 协议",
        "type": "text",
        "group": "基本信息"
      },
      {
        "path": "protocol-param",
        "label": "SSR 协议参数",
        "type": "text",
        "group": "基本信息"
      },
      {
        "path": "udp",
        "label": "允许 UDP",
        "type": "bool",
        "group": "高级参数"
      },
      {
        "path": "tfo",
        "label": "TCP Fast Open",
        "type": "bool",
        "group": "拨号设置"
      },
      {
        "path": "mptcp",
        "label": "多路径 TCP",
        "type": "bool",
        "group": "拨号设置"
      },
      {
        "path": "interface-name",
        "label": "绑定网卡",
        "type": "text",
        "group": "拨号设置"
      },
      {
        "path": "routing-mark",
        "label": "路由标记（Linux）",
        "type": "number",
        "group": "拨号设置",
        "help": "仅适用于 Linux；macOS 不设置此项"
      },
      {
        "path": "ip-version",
        "label": "IP 版本偏好",
        "type": "text",
        "group": "拨号设置",
        "choices": [
          "dual",
          "ipv4",
          "ipv6",
          "ipv4-prefer",
          "ipv6-prefer"
        ]
      },
      {
        "path": "dialer-proxy",
        "label": "前置代理节点",
        "type": "text",
        "group": "拨号设置",
        "help": "引用现有节点名称，不能形成循环"
      }
    ]
  },
  "vmess": {
    "label": "VMess",
    "fields": [
      {
        "path": "name",
        "label": "名称",
        "type": "text",
        "group": "基本信息"
      },
      {
        "path": "server",
        "label": "服务器",
        "type": "text",
        "group": "基本信息"
      },
      {
        "path": "port",
        "label": "端口",
        "type": "number",
        "group": "基本信息"
      },
      {
        "path": "uuid",
        "label": "UUID",
        "type": "text",
        "group": "基本信息"
      },
      {
        "path": "alterId",
        "label": "Alter ID",
        "type": "number",
        "group": "基本信息"
      },
      {
        "path": "cipher",
        "label": "加密方式",
        "type": "text",
        "group": "基本信息"
      },
      {
        "path": "udp",
        "label": "允许 UDP",
        "type": "bool",
        "group": "高级参数"
      },
      {
        "path": "network",
        "label": "传输方式",
        "type": "text",
        "group": "传输设置",
        "choices": [
          "tcp",
          "ws",
          "grpc",
          "h2",
          "http",
          "mkcp",
          "mekya"
        ]
      },
      {
        "path": "tls",
        "label": "启用 TLS",
        "type": "bool",
        "group": "TLS 与安全"
      },
      {
        "path": "alpn",
        "label": "ALPN 协议",
        "type": "list",
        "group": "TLS 与安全"
      },
      {
        "path": "skip-cert-verify",
        "label": "跳过证书验证",
        "type": "bool",
        "group": "TLS 与安全",
        "help": "未配置时验证证书，开启将跳过验证"
      },
      {
        "path": "name-cert-verify",
        "label": "证书名称校验",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "fingerprint",
        "label": "证书指纹",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "certificate",
        "label": "客户端证书",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "private-key",
        "label": "客户端私钥",
        "type": "text",
        "group": "TLS 与安全",
        "secret": true
      },
      {
        "path": "servername",
        "label": "服务器名称 SNI",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "ech-opts.enable",
        "label": "enable",
        "type": "bool",
        "group": "ECH"
      },
      {
        "path": "ech-opts.config",
        "label": "config",
        "type": "text",
        "group": "ECH"
      },
      {
        "path": "ech-opts.query-server-name",
        "label": "query-server-name",
        "type": "text",
        "group": "ECH"
      },
      {
        "path": "shadow-tls-opts.password",
        "label": "密码",
        "type": "text",
        "group": "ShadowTLS",
        "secret": true
      },
      {
        "path": "shadow-tls-opts.version",
        "label": "协议版本",
        "type": "number",
        "group": "ShadowTLS"
      },
      {
        "path": "restls-opts.password",
        "label": "密码",
        "type": "text",
        "group": "Restls",
        "secret": true
      },
      {
        "path": "restls-opts.version-hint",
        "label": "version-hint",
        "type": "text",
        "group": "Restls"
      },
      {
        "path": "restls-opts.restls-script",
        "label": "restls-script",
        "type": "text",
        "group": "Restls"
      },
      {
        "path": "jls-opts.username",
        "label": "用户名",
        "type": "text",
        "group": "JLS"
      },
      {
        "path": "jls-opts.password",
        "label": "密码",
        "type": "text",
        "group": "JLS",
        "secret": true
      },
      {
        "path": "reality-opts.public-key",
        "label": "Reality 公钥",
        "type": "text",
        "group": "Reality"
      },
      {
        "path": "reality-opts.short-id",
        "label": "Reality Short ID",
        "type": "text",
        "group": "Reality"
      },
      {
        "path": "reality-opts.support-x25519mlkem768",
        "label": "support-x25519mlkem768",
        "type": "bool",
        "group": "Reality"
      },
      {
        "path": "tlsmirror-opts.primary-key",
        "label": "primary-key",
        "type": "text",
        "group": "TLS Mirror"
      },
      {
        "path": "tlsmirror-opts.explicit-nonce-ciphersuites",
        "label": "explicit-nonce-ciphersuites",
        "type": "object",
        "group": "TLS Mirror"
      },
      {
        "path": "tlsmirror-opts.defer-instance-derived-write-time.base-nanoseconds",
        "label": "base-nanoseconds",
        "type": "number",
        "group": "TLS Mirror"
      },
      {
        "path": "tlsmirror-opts.defer-instance-derived-write-time.uniform-random-multiplier-nanoseconds",
        "label": "uniform-random-multiplier-nanoseconds",
        "type": "number",
        "group": "TLS Mirror"
      },
      {
        "path": "tlsmirror-opts.transport-layer-padding.enabled",
        "label": "enabled",
        "type": "bool",
        "group": "TLS Mirror"
      },
      {
        "path": "tlsmirror-opts.connection-enrolment.primary-ingress-outbound",
        "label": "primary-ingress-outbound",
        "type": "text",
        "group": "TLS Mirror"
      },
      {
        "path": "tlsmirror-opts.connection-enrolment.primary-egress-outbound",
        "label": "primary-egress-outbound",
        "type": "text",
        "group": "TLS Mirror"
      },
      {
        "path": "tlsmirror-opts.embedded-traffic-generator.steps",
        "label": "steps",
        "type": "object",
        "group": "TLS Mirror"
      },
      {
        "path": "tlsmirror-opts.sequence-watermarking-enabled",
        "label": "sequence-watermarking-enabled",
        "type": "bool",
        "group": "TLS Mirror"
      },
      {
        "path": "mekya-opts.url",
        "label": "url",
        "type": "text",
        "group": "Mekya"
      },
      {
        "path": "mekya-opts.h2-pool-size",
        "label": "h2-pool-size",
        "type": "number",
        "group": "Mekya"
      },
      {
        "path": "mekya-opts.max-write-delay",
        "label": "max-write-delay",
        "type": "number",
        "group": "Mekya"
      },
      {
        "path": "mekya-opts.max-request-size",
        "label": "max-request-size",
        "type": "number",
        "group": "Mekya"
      },
      {
        "path": "mekya-opts.polling-interval-initial",
        "label": "polling-interval-initial",
        "type": "number",
        "group": "Mekya"
      },
      {
        "path": "mekya-opts.max-write-size",
        "label": "max-write-size",
        "type": "number",
        "group": "Mekya"
      },
      {
        "path": "mekya-opts.max-write-duration-ms",
        "label": "max-write-duration-ms",
        "type": "number",
        "group": "Mekya"
      },
      {
        "path": "mekya-opts.max-simultaneous-write-connection",
        "label": "max-simultaneous-write-connection",
        "type": "number",
        "group": "Mekya"
      },
      {
        "path": "mekya-opts.packet-writing-buffer",
        "label": "packet-writing-buffer",
        "type": "number",
        "group": "Mekya"
      },
      {
        "path": "mekya-opts.kcp.mtu",
        "label": "mtu",
        "type": "number",
        "group": "Mekya"
      },
      {
        "path": "mekya-opts.kcp.tti",
        "label": "tti",
        "type": "number",
        "group": "Mekya"
      },
      {
        "path": "mekya-opts.kcp.uplink-capacity",
        "label": "uplink-capacity",
        "type": "number",
        "group": "Mekya"
      },
      {
        "path": "mekya-opts.kcp.downlink-capacity",
        "label": "downlink-capacity",
        "type": "number",
        "group": "Mekya"
      },
      {
        "path": "mekya-opts.kcp.congestion",
        "label": "congestion",
        "type": "bool",
        "group": "Mekya"
      },
      {
        "path": "mekya-opts.kcp.write-buffer",
        "label": "write-buffer",
        "type": "number",
        "group": "Mekya"
      },
      {
        "path": "mekya-opts.kcp.read-buffer",
        "label": "read-buffer",
        "type": "number",
        "group": "Mekya"
      },
      {
        "path": "mekya-opts.kcp.seed",
        "label": "seed",
        "type": "text",
        "group": "Mekya"
      },
      {
        "path": "mekya-opts.kcp.header",
        "label": "header",
        "type": "text",
        "group": "Mekya"
      },
      {
        "path": "mkcp-opts.mtu",
        "label": "mtu",
        "type": "number",
        "group": "mKCP"
      },
      {
        "path": "mkcp-opts.tti",
        "label": "tti",
        "type": "number",
        "group": "mKCP"
      },
      {
        "path": "mkcp-opts.uplink-capacity",
        "label": "uplink-capacity",
        "type": "number",
        "group": "mKCP"
      },
      {
        "path": "mkcp-opts.downlink-capacity",
        "label": "downlink-capacity",
        "type": "number",
        "group": "mKCP"
      },
      {
        "path": "mkcp-opts.congestion",
        "label": "congestion",
        "type": "bool",
        "group": "mKCP"
      },
      {
        "path": "mkcp-opts.write-buffer",
        "label": "write-buffer",
        "type": "number",
        "group": "mKCP"
      },
      {
        "path": "mkcp-opts.read-buffer",
        "label": "read-buffer",
        "type": "number",
        "group": "mKCP"
      },
      {
        "path": "mkcp-opts.seed",
        "label": "seed",
        "type": "text",
        "group": "mKCP"
      },
      {
        "path": "mkcp-opts.header",
        "label": "header",
        "type": "text",
        "group": "mKCP"
      },
      {
        "path": "http-opts.method",
        "label": "method",
        "type": "text",
        "group": "HTTP 传输"
      },
      {
        "path": "http-opts.path",
        "label": "路径",
        "type": "list",
        "group": "HTTP 传输"
      },
      {
        "path": "http-opts.headers",
        "label": "请求头",
        "type": "object",
        "group": "HTTP 传输"
      },
      {
        "path": "h2-opts.host",
        "label": "Host",
        "type": "list",
        "group": "HTTP/2"
      },
      {
        "path": "h2-opts.path",
        "label": "路径",
        "type": "text",
        "group": "HTTP/2"
      },
      {
        "path": "grpc-opts.grpc-service-name",
        "label": "服务名称",
        "type": "text",
        "group": "gRPC"
      },
      {
        "path": "grpc-opts.grpc-user-agent",
        "label": "用户代理",
        "type": "text",
        "group": "gRPC"
      },
      {
        "path": "grpc-opts.ping-interval",
        "label": "保活间隔",
        "type": "number",
        "group": "gRPC"
      },
      {
        "path": "grpc-opts.max-connections",
        "label": "最大连接数",
        "type": "number",
        "group": "gRPC"
      },
      {
        "path": "grpc-opts.min-streams",
        "label": "最少流数",
        "type": "number",
        "group": "gRPC"
      },
      {
        "path": "grpc-opts.max-streams",
        "label": "最大流数",
        "type": "number",
        "group": "gRPC"
      },
      {
        "path": "ws-opts.path",
        "label": "路径",
        "type": "text",
        "group": "WebSocket"
      },
      {
        "path": "ws-opts.headers",
        "label": "请求头",
        "type": "object",
        "group": "WebSocket"
      },
      {
        "path": "ws-opts.max-early-data",
        "label": "最大早期数据（字节）",
        "type": "number",
        "group": "WebSocket"
      },
      {
        "path": "ws-opts.early-data-header-name",
        "label": "早期数据头名称",
        "type": "text",
        "group": "WebSocket"
      },
      {
        "path": "ws-opts.v2ray-http-upgrade",
        "label": "v2ray-http-upgrade",
        "type": "bool",
        "group": "WebSocket"
      },
      {
        "path": "ws-opts.v2ray-http-upgrade-fast-open",
        "label": "v2ray-http-upgrade-fast-open",
        "type": "bool",
        "group": "WebSocket"
      },
      {
        "path": "packet-addr",
        "label": "Packet address",
        "type": "bool",
        "group": "高级参数"
      },
      {
        "path": "xudp",
        "label": "XUDP",
        "type": "bool",
        "group": "高级参数"
      },
      {
        "path": "packet-encoding",
        "label": "UDP 包编码",
        "type": "text",
        "group": "高级参数"
      },
      {
        "path": "global-padding",
        "label": "global-padding",
        "type": "bool",
        "group": "高级参数"
      },
      {
        "path": "authenticated-length",
        "label": "authenticated-length",
        "type": "bool",
        "group": "高级参数"
      },
      {
        "path": "client-fingerprint",
        "label": "客户端握手指纹",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "tfo",
        "label": "TCP Fast Open",
        "type": "bool",
        "group": "拨号设置"
      },
      {
        "path": "mptcp",
        "label": "多路径 TCP",
        "type": "bool",
        "group": "拨号设置"
      },
      {
        "path": "interface-name",
        "label": "绑定网卡",
        "type": "text",
        "group": "拨号设置"
      },
      {
        "path": "routing-mark",
        "label": "路由标记（Linux）",
        "type": "number",
        "group": "拨号设置",
        "help": "仅适用于 Linux；macOS 不设置此项"
      },
      {
        "path": "ip-version",
        "label": "IP 版本偏好",
        "type": "text",
        "group": "拨号设置",
        "choices": [
          "dual",
          "ipv4",
          "ipv6",
          "ipv4-prefer",
          "ipv6-prefer"
        ]
      },
      {
        "path": "dialer-proxy",
        "label": "前置代理节点",
        "type": "text",
        "group": "拨号设置",
        "help": "引用现有节点名称，不能形成循环"
      }
    ]
  },
  "vless": {
    "label": "VLESS",
    "fields": [
      {
        "path": "name",
        "label": "名称",
        "type": "text",
        "group": "基本信息"
      },
      {
        "path": "server",
        "label": "服务器",
        "type": "text",
        "group": "基本信息"
      },
      {
        "path": "port",
        "label": "端口",
        "type": "number",
        "group": "基本信息"
      },
      {
        "path": "uuid",
        "label": "UUID",
        "type": "text",
        "group": "基本信息"
      },
      {
        "path": "flow",
        "label": "Flow",
        "type": "text",
        "group": "基本信息",
        "choices": [
          "xtls-rprx-vision"
        ]
      },
      {
        "path": "tls",
        "label": "启用 TLS",
        "type": "bool",
        "group": "TLS 与安全"
      },
      {
        "path": "alpn",
        "label": "ALPN 协议",
        "type": "list",
        "group": "TLS 与安全"
      },
      {
        "path": "udp",
        "label": "允许 UDP",
        "type": "bool",
        "group": "高级参数"
      },
      {
        "path": "packet-addr",
        "label": "Packet address",
        "type": "bool",
        "group": "高级参数"
      },
      {
        "path": "xudp",
        "label": "XUDP",
        "type": "bool",
        "group": "高级参数"
      },
      {
        "path": "packet-encoding",
        "label": "UDP 包编码",
        "type": "text",
        "group": "高级参数"
      },
      {
        "path": "encryption",
        "label": "VLESS 加密参数",
        "type": "text",
        "group": "基本信息"
      },
      {
        "path": "network",
        "label": "传输方式",
        "type": "text",
        "group": "传输设置",
        "choices": [
          "tcp",
          "ws",
          "grpc",
          "h2",
          "http",
          "xhttp",
          "mkcp",
          "mekya"
        ]
      },
      {
        "path": "ech-opts.enable",
        "label": "enable",
        "type": "bool",
        "group": "ECH"
      },
      {
        "path": "ech-opts.config",
        "label": "config",
        "type": "text",
        "group": "ECH"
      },
      {
        "path": "ech-opts.query-server-name",
        "label": "query-server-name",
        "type": "text",
        "group": "ECH"
      },
      {
        "path": "shadow-tls-opts.password",
        "label": "密码",
        "type": "text",
        "group": "ShadowTLS",
        "secret": true
      },
      {
        "path": "shadow-tls-opts.version",
        "label": "协议版本",
        "type": "number",
        "group": "ShadowTLS"
      },
      {
        "path": "restls-opts.password",
        "label": "密码",
        "type": "text",
        "group": "Restls",
        "secret": true
      },
      {
        "path": "restls-opts.version-hint",
        "label": "version-hint",
        "type": "text",
        "group": "Restls"
      },
      {
        "path": "restls-opts.restls-script",
        "label": "restls-script",
        "type": "text",
        "group": "Restls"
      },
      {
        "path": "jls-opts.username",
        "label": "用户名",
        "type": "text",
        "group": "JLS"
      },
      {
        "path": "jls-opts.password",
        "label": "密码",
        "type": "text",
        "group": "JLS",
        "secret": true
      },
      {
        "path": "reality-opts.public-key",
        "label": "Reality 公钥",
        "type": "text",
        "group": "Reality"
      },
      {
        "path": "reality-opts.short-id",
        "label": "Reality Short ID",
        "type": "text",
        "group": "Reality"
      },
      {
        "path": "reality-opts.support-x25519mlkem768",
        "label": "support-x25519mlkem768",
        "type": "bool",
        "group": "Reality"
      },
      {
        "path": "http-opts.method",
        "label": "method",
        "type": "text",
        "group": "HTTP 传输"
      },
      {
        "path": "http-opts.path",
        "label": "路径",
        "type": "list",
        "group": "HTTP 传输"
      },
      {
        "path": "http-opts.headers",
        "label": "请求头",
        "type": "object",
        "group": "HTTP 传输"
      },
      {
        "path": "h2-opts.host",
        "label": "Host",
        "type": "list",
        "group": "HTTP/2"
      },
      {
        "path": "h2-opts.path",
        "label": "路径",
        "type": "text",
        "group": "HTTP/2"
      },
      {
        "path": "grpc-opts.grpc-service-name",
        "label": "服务名称",
        "type": "text",
        "group": "gRPC"
      },
      {
        "path": "grpc-opts.grpc-user-agent",
        "label": "用户代理",
        "type": "text",
        "group": "gRPC"
      },
      {
        "path": "grpc-opts.ping-interval",
        "label": "保活间隔",
        "type": "number",
        "group": "gRPC"
      },
      {
        "path": "grpc-opts.max-connections",
        "label": "最大连接数",
        "type": "number",
        "group": "gRPC"
      },
      {
        "path": "grpc-opts.min-streams",
        "label": "最少流数",
        "type": "number",
        "group": "gRPC"
      },
      {
        "path": "grpc-opts.max-streams",
        "label": "最大流数",
        "type": "number",
        "group": "gRPC"
      },
      {
        "path": "ws-opts.path",
        "label": "路径",
        "type": "text",
        "group": "WebSocket"
      },
      {
        "path": "ws-opts.headers",
        "label": "请求头",
        "type": "object",
        "group": "WebSocket"
      },
      {
        "path": "ws-opts.max-early-data",
        "label": "最大早期数据（字节）",
        "type": "number",
        "group": "WebSocket"
      },
      {
        "path": "ws-opts.early-data-header-name",
        "label": "早期数据头名称",
        "type": "text",
        "group": "WebSocket"
      },
      {
        "path": "ws-opts.v2ray-http-upgrade",
        "label": "v2ray-http-upgrade",
        "type": "bool",
        "group": "WebSocket"
      },
      {
        "path": "ws-opts.v2ray-http-upgrade-fast-open",
        "label": "v2ray-http-upgrade-fast-open",
        "type": "bool",
        "group": "WebSocket"
      },
      {
        "path": "xhttp-opts.path",
        "label": "路径",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.host",
        "label": "Host",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.mode",
        "label": "mode",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.headers",
        "label": "请求头",
        "type": "object",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.no-grpc-header",
        "label": "no-grpc-header",
        "type": "bool",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.x-padding-bytes",
        "label": "x-padding-bytes",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.x-padding-obfs-mode",
        "label": "x-padding-obfs-mode",
        "type": "bool",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.x-padding-key",
        "label": "x-padding-key",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.x-padding-header",
        "label": "x-padding-header",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.x-padding-placement",
        "label": "x-padding-placement",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.x-padding-method",
        "label": "x-padding-method",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.uplink-http-method",
        "label": "uplink-http-method",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.session-placement",
        "label": "session-placement",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.session-key",
        "label": "session-key",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.session-table",
        "label": "session-table",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.session-length",
        "label": "session-length",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.seq-placement",
        "label": "seq-placement",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.seq-key",
        "label": "seq-key",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.uplink-data-placement",
        "label": "uplink-data-placement",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.uplink-data-key",
        "label": "uplink-data-key",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.uplink-chunk-size",
        "label": "uplink-chunk-size",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.sc-max-each-post-bytes",
        "label": "sc-max-each-post-bytes",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.sc-min-posts-interval-ms",
        "label": "sc-min-posts-interval-ms",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.reuse-settings.max-concurrency",
        "label": "max-concurrency",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.reuse-settings.max-connections",
        "label": "最大连接数",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.reuse-settings.c-max-reuse-times",
        "label": "c-max-reuse-times",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.reuse-settings.h-max-request-times",
        "label": "h-max-request-times",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.reuse-settings.h-max-reusable-secs",
        "label": "h-max-reusable-secs",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.reuse-settings.h-keep-alive-period",
        "label": "h-keep-alive-period",
        "type": "number",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.download-settings.path",
        "label": "路径",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.download-settings.host",
        "label": "Host",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.download-settings.headers",
        "label": "请求头",
        "type": "object",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.download-settings.reuse-settings.max-concurrency",
        "label": "max-concurrency",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.download-settings.reuse-settings.max-connections",
        "label": "最大连接数",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.download-settings.reuse-settings.c-max-reuse-times",
        "label": "c-max-reuse-times",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.download-settings.reuse-settings.h-max-request-times",
        "label": "h-max-request-times",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.download-settings.reuse-settings.h-max-reusable-secs",
        "label": "h-max-reusable-secs",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.download-settings.reuse-settings.h-keep-alive-period",
        "label": "h-keep-alive-period",
        "type": "number",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.download-settings.server",
        "label": "服务器",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.download-settings.port",
        "label": "端口",
        "type": "number",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.download-settings.tls",
        "label": "启用 TLS",
        "type": "bool",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.download-settings.alpn",
        "label": "ALPN 协议",
        "type": "list",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.download-settings.ech-opts.enable",
        "label": "enable",
        "type": "bool",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.download-settings.ech-opts.config",
        "label": "config",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.download-settings.ech-opts.query-server-name",
        "label": "query-server-name",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.download-settings.shadow-tls-opts.password",
        "label": "密码",
        "type": "text",
        "group": "XHTTP",
        "secret": true
      },
      {
        "path": "xhttp-opts.download-settings.shadow-tls-opts.version",
        "label": "协议版本",
        "type": "number",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.download-settings.restls-opts.password",
        "label": "密码",
        "type": "text",
        "group": "XHTTP",
        "secret": true
      },
      {
        "path": "xhttp-opts.download-settings.restls-opts.version-hint",
        "label": "version-hint",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.download-settings.restls-opts.restls-script",
        "label": "restls-script",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.download-settings.jls-opts.username",
        "label": "用户名",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.download-settings.jls-opts.password",
        "label": "密码",
        "type": "text",
        "group": "XHTTP",
        "secret": true
      },
      {
        "path": "xhttp-opts.download-settings.reality-opts.public-key",
        "label": "Reality 公钥",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.download-settings.reality-opts.short-id",
        "label": "Reality Short ID",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.download-settings.reality-opts.support-x25519mlkem768",
        "label": "support-x25519mlkem768",
        "type": "bool",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.download-settings.skip-cert-verify",
        "label": "跳过证书验证",
        "type": "bool",
        "group": "XHTTP",
        "help": "未配置时验证证书，开启将跳过验证"
      },
      {
        "path": "xhttp-opts.download-settings.name-cert-verify",
        "label": "证书名称校验",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.download-settings.fingerprint",
        "label": "证书指纹",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.download-settings.certificate",
        "label": "客户端证书",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.download-settings.private-key",
        "label": "客户端私钥",
        "type": "text",
        "group": "XHTTP",
        "secret": true
      },
      {
        "path": "xhttp-opts.download-settings.servername",
        "label": "服务器名称 SNI",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "xhttp-opts.download-settings.client-fingerprint",
        "label": "客户端握手指纹",
        "type": "text",
        "group": "XHTTP"
      },
      {
        "path": "ws-headers",
        "label": "ws-headers",
        "type": "object",
        "group": "高级参数"
      },
      {
        "path": "skip-cert-verify",
        "label": "跳过证书验证",
        "type": "bool",
        "group": "TLS 与安全",
        "help": "未配置时验证证书，开启将跳过验证"
      },
      {
        "path": "name-cert-verify",
        "label": "证书名称校验",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "fingerprint",
        "label": "证书指纹",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "certificate",
        "label": "客户端证书",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "private-key",
        "label": "客户端私钥",
        "type": "text",
        "group": "TLS 与安全",
        "secret": true
      },
      {
        "path": "servername",
        "label": "服务器名称 SNI",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "client-fingerprint",
        "label": "客户端握手指纹",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "tfo",
        "label": "TCP Fast Open",
        "type": "bool",
        "group": "拨号设置"
      },
      {
        "path": "mptcp",
        "label": "多路径 TCP",
        "type": "bool",
        "group": "拨号设置"
      },
      {
        "path": "interface-name",
        "label": "绑定网卡",
        "type": "text",
        "group": "拨号设置"
      },
      {
        "path": "routing-mark",
        "label": "路由标记（Linux）",
        "type": "number",
        "group": "拨号设置",
        "help": "仅适用于 Linux；macOS 不设置此项"
      },
      {
        "path": "ip-version",
        "label": "IP 版本偏好",
        "type": "text",
        "group": "拨号设置",
        "choices": [
          "dual",
          "ipv4",
          "ipv6",
          "ipv4-prefer",
          "ipv6-prefer"
        ]
      },
      {
        "path": "dialer-proxy",
        "label": "前置代理节点",
        "type": "text",
        "group": "拨号设置",
        "help": "引用现有节点名称，不能形成循环"
      }
    ]
  },
  "trojan": {
    "label": "Trojan",
    "fields": [
      {
        "path": "name",
        "label": "名称",
        "type": "text",
        "group": "基本信息"
      },
      {
        "path": "server",
        "label": "服务器",
        "type": "text",
        "group": "基本信息"
      },
      {
        "path": "port",
        "label": "端口",
        "type": "number",
        "group": "基本信息"
      },
      {
        "path": "password",
        "label": "密码",
        "type": "text",
        "group": "基本信息",
        "secret": true
      },
      {
        "path": "alpn",
        "label": "ALPN 协议",
        "type": "list",
        "group": "TLS 与安全"
      },
      {
        "path": "sni",
        "label": "服务器名称 SNI",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "skip-cert-verify",
        "label": "跳过证书验证",
        "type": "bool",
        "group": "TLS 与安全",
        "help": "未配置时验证证书，开启将跳过验证"
      },
      {
        "path": "name-cert-verify",
        "label": "证书名称校验",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "fingerprint",
        "label": "证书指纹",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "certificate",
        "label": "客户端证书",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "private-key",
        "label": "客户端私钥",
        "type": "text",
        "group": "TLS 与安全",
        "secret": true
      },
      {
        "path": "udp",
        "label": "允许 UDP",
        "type": "bool",
        "group": "高级参数"
      },
      {
        "path": "network",
        "label": "传输方式",
        "type": "text",
        "group": "传输设置",
        "choices": [
          "tcp",
          "ws",
          "grpc"
        ]
      },
      {
        "path": "ech-opts.enable",
        "label": "enable",
        "type": "bool",
        "group": "ECH"
      },
      {
        "path": "ech-opts.config",
        "label": "config",
        "type": "text",
        "group": "ECH"
      },
      {
        "path": "ech-opts.query-server-name",
        "label": "query-server-name",
        "type": "text",
        "group": "ECH"
      },
      {
        "path": "shadow-tls-opts.password",
        "label": "密码",
        "type": "text",
        "group": "ShadowTLS",
        "secret": true
      },
      {
        "path": "shadow-tls-opts.version",
        "label": "协议版本",
        "type": "number",
        "group": "ShadowTLS"
      },
      {
        "path": "restls-opts.password",
        "label": "密码",
        "type": "text",
        "group": "Restls",
        "secret": true
      },
      {
        "path": "restls-opts.version-hint",
        "label": "version-hint",
        "type": "text",
        "group": "Restls"
      },
      {
        "path": "restls-opts.restls-script",
        "label": "restls-script",
        "type": "text",
        "group": "Restls"
      },
      {
        "path": "jls-opts.username",
        "label": "用户名",
        "type": "text",
        "group": "JLS"
      },
      {
        "path": "jls-opts.password",
        "label": "密码",
        "type": "text",
        "group": "JLS",
        "secret": true
      },
      {
        "path": "reality-opts.public-key",
        "label": "Reality 公钥",
        "type": "text",
        "group": "Reality"
      },
      {
        "path": "reality-opts.short-id",
        "label": "Reality Short ID",
        "type": "text",
        "group": "Reality"
      },
      {
        "path": "reality-opts.support-x25519mlkem768",
        "label": "support-x25519mlkem768",
        "type": "bool",
        "group": "Reality"
      },
      {
        "path": "grpc-opts.grpc-service-name",
        "label": "服务名称",
        "type": "text",
        "group": "gRPC"
      },
      {
        "path": "grpc-opts.grpc-user-agent",
        "label": "用户代理",
        "type": "text",
        "group": "gRPC"
      },
      {
        "path": "grpc-opts.ping-interval",
        "label": "保活间隔",
        "type": "number",
        "group": "gRPC"
      },
      {
        "path": "grpc-opts.max-connections",
        "label": "最大连接数",
        "type": "number",
        "group": "gRPC"
      },
      {
        "path": "grpc-opts.min-streams",
        "label": "最少流数",
        "type": "number",
        "group": "gRPC"
      },
      {
        "path": "grpc-opts.max-streams",
        "label": "最大流数",
        "type": "number",
        "group": "gRPC"
      },
      {
        "path": "ws-opts.path",
        "label": "路径",
        "type": "text",
        "group": "WebSocket"
      },
      {
        "path": "ws-opts.headers",
        "label": "请求头",
        "type": "object",
        "group": "WebSocket"
      },
      {
        "path": "ws-opts.max-early-data",
        "label": "最大早期数据（字节）",
        "type": "number",
        "group": "WebSocket"
      },
      {
        "path": "ws-opts.early-data-header-name",
        "label": "早期数据头名称",
        "type": "text",
        "group": "WebSocket"
      },
      {
        "path": "ws-opts.v2ray-http-upgrade",
        "label": "v2ray-http-upgrade",
        "type": "bool",
        "group": "WebSocket"
      },
      {
        "path": "ws-opts.v2ray-http-upgrade-fast-open",
        "label": "v2ray-http-upgrade-fast-open",
        "type": "bool",
        "group": "WebSocket"
      },
      {
        "path": "ss-opts.enabled",
        "label": "enabled",
        "type": "bool",
        "group": "Trojan Shadowsocks 封装"
      },
      {
        "path": "ss-opts.method",
        "label": "method",
        "type": "text",
        "group": "Trojan Shadowsocks 封装"
      },
      {
        "path": "ss-opts.password",
        "label": "密码",
        "type": "text",
        "group": "Trojan Shadowsocks 封装",
        "secret": true
      },
      {
        "path": "client-fingerprint",
        "label": "客户端握手指纹",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "tfo",
        "label": "TCP Fast Open",
        "type": "bool",
        "group": "拨号设置"
      },
      {
        "path": "mptcp",
        "label": "多路径 TCP",
        "type": "bool",
        "group": "拨号设置"
      },
      {
        "path": "interface-name",
        "label": "绑定网卡",
        "type": "text",
        "group": "拨号设置"
      },
      {
        "path": "routing-mark",
        "label": "路由标记（Linux）",
        "type": "number",
        "group": "拨号设置",
        "help": "仅适用于 Linux；macOS 不设置此项"
      },
      {
        "path": "ip-version",
        "label": "IP 版本偏好",
        "type": "text",
        "group": "拨号设置",
        "choices": [
          "dual",
          "ipv4",
          "ipv6",
          "ipv4-prefer",
          "ipv6-prefer"
        ]
      },
      {
        "path": "dialer-proxy",
        "label": "前置代理节点",
        "type": "text",
        "group": "拨号设置",
        "help": "引用现有节点名称，不能形成循环"
      }
    ]
  },
  "hysteria2": {
    "label": "Hysteria2",
    "fields": [
      {
        "path": "name",
        "label": "名称",
        "type": "text",
        "group": "基本信息"
      },
      {
        "path": "server",
        "label": "服务器",
        "type": "text",
        "group": "基本信息"
      },
      {
        "path": "port",
        "label": "端口",
        "type": "number",
        "group": "基本信息"
      },
      {
        "path": "ports",
        "label": "跳跃端口",
        "type": "text",
        "group": "高级参数"
      },
      {
        "path": "hop-interval",
        "label": "跳跃间隔",
        "type": "text",
        "group": "高级参数",
        "help": "例如 30s"
      },
      {
        "path": "up",
        "label": "上行带宽",
        "type": "text",
        "group": "高级参数",
        "help": "例如 100 Mbps；留空采用内核默认"
      },
      {
        "path": "down",
        "label": "下行带宽",
        "type": "text",
        "group": "高级参数",
        "help": "例如 100 Mbps；留空采用内核默认"
      },
      {
        "path": "password",
        "label": "密码",
        "type": "text",
        "group": "基本信息",
        "secret": true
      },
      {
        "path": "obfs",
        "label": "混淆方式",
        "type": "text",
        "group": "高级参数"
      },
      {
        "path": "obfs-password",
        "label": "混淆密码",
        "type": "text",
        "group": "高级参数",
        "secret": true
      },
      {
        "path": "obfs-min-packet-size",
        "label": "obfs-min-packet-size",
        "type": "number",
        "group": "高级参数"
      },
      {
        "path": "obfs-max-packet-size",
        "label": "obfs-max-packet-size",
        "type": "number",
        "group": "高级参数"
      },
      {
        "path": "sni",
        "label": "服务器名称 SNI",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "ech-opts.enable",
        "label": "enable",
        "type": "bool",
        "group": "ECH"
      },
      {
        "path": "ech-opts.config",
        "label": "config",
        "type": "text",
        "group": "ECH"
      },
      {
        "path": "ech-opts.query-server-name",
        "label": "query-server-name",
        "type": "text",
        "group": "ECH"
      },
      {
        "path": "skip-cert-verify",
        "label": "跳过证书验证",
        "type": "bool",
        "group": "TLS 与安全",
        "help": "未配置时验证证书，开启将跳过验证"
      },
      {
        "path": "name-cert-verify",
        "label": "证书名称校验",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "fingerprint",
        "label": "证书指纹",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "certificate",
        "label": "客户端证书",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "private-key",
        "label": "客户端私钥",
        "type": "text",
        "group": "TLS 与安全",
        "secret": true
      },
      {
        "path": "alpn",
        "label": "ALPN 协议",
        "type": "list",
        "group": "TLS 与安全"
      },
      {
        "path": "cwnd",
        "label": "拥塞窗口",
        "type": "number",
        "group": "高级参数"
      },
      {
        "path": "bbr-profile",
        "label": "BBR 配置",
        "type": "text",
        "group": "高级参数"
      },
      {
        "path": "udp-mtu",
        "label": "UDP MTU",
        "type": "number",
        "group": "高级参数"
      },
      {
        "path": "handshake-timeout",
        "label": "握手超时（毫秒）",
        "type": "number",
        "group": "高级参数"
      },
      {
        "path": "realm-opts.enable",
        "label": "enable",
        "type": "bool",
        "group": "Realm"
      },
      {
        "path": "realm-opts.server-url",
        "label": "server-url",
        "type": "text",
        "group": "Realm"
      },
      {
        "path": "realm-opts.token",
        "label": "Token",
        "type": "text",
        "group": "Realm",
        "secret": true
      },
      {
        "path": "realm-opts.realm-id",
        "label": "realm-id",
        "type": "text",
        "group": "Realm"
      },
      {
        "path": "realm-opts.stun-servers",
        "label": "stun-servers",
        "type": "list",
        "group": "Realm"
      },
      {
        "path": "realm-opts.sni",
        "label": "服务器名称 SNI",
        "type": "text",
        "group": "Realm"
      },
      {
        "path": "realm-opts.skip-cert-verify",
        "label": "跳过证书验证",
        "type": "bool",
        "group": "Realm",
        "help": "未配置时验证证书，开启将跳过验证"
      },
      {
        "path": "realm-opts.name-cert-verify",
        "label": "证书名称校验",
        "type": "text",
        "group": "Realm"
      },
      {
        "path": "realm-opts.fingerprint",
        "label": "证书指纹",
        "type": "text",
        "group": "Realm"
      },
      {
        "path": "realm-opts.certificate",
        "label": "客户端证书",
        "type": "text",
        "group": "Realm"
      },
      {
        "path": "realm-opts.private-key",
        "label": "客户端私钥",
        "type": "text",
        "group": "Realm",
        "secret": true
      },
      {
        "path": "realm-opts.alpn",
        "label": "ALPN 协议",
        "type": "list",
        "group": "Realm"
      },
      {
        "path": "initial-stream-receive-window",
        "label": "初始流接收窗口（字节）",
        "type": "number",
        "group": "高级参数"
      },
      {
        "path": "max-stream-receive-window",
        "label": "最大流接收窗口（字节）",
        "type": "number",
        "group": "高级参数"
      },
      {
        "path": "initial-connection-receive-window",
        "label": "初始连接接收窗口（字节）",
        "type": "number",
        "group": "高级参数"
      },
      {
        "path": "max-connection-receive-window",
        "label": "最大连接接收窗口（字节）",
        "type": "number",
        "group": "高级参数"
      },
      {
        "path": "tfo",
        "label": "TCP Fast Open",
        "type": "bool",
        "group": "拨号设置"
      },
      {
        "path": "mptcp",
        "label": "多路径 TCP",
        "type": "bool",
        "group": "拨号设置"
      },
      {
        "path": "interface-name",
        "label": "绑定网卡",
        "type": "text",
        "group": "拨号设置"
      },
      {
        "path": "routing-mark",
        "label": "路由标记（Linux）",
        "type": "number",
        "group": "拨号设置",
        "help": "仅适用于 Linux；macOS 不设置此项"
      },
      {
        "path": "ip-version",
        "label": "IP 版本偏好",
        "type": "text",
        "group": "拨号设置",
        "choices": [
          "dual",
          "ipv4",
          "ipv6",
          "ipv4-prefer",
          "ipv6-prefer"
        ]
      },
      {
        "path": "dialer-proxy",
        "label": "前置代理节点",
        "type": "text",
        "group": "拨号设置",
        "help": "引用现有节点名称，不能形成循环"
      }
    ]
  },
  "tuic": {
    "label": "TUIC",
    "fields": [
      {
        "path": "name",
        "label": "名称",
        "type": "text",
        "group": "基本信息"
      },
      {
        "path": "server",
        "label": "服务器",
        "type": "text",
        "group": "基本信息"
      },
      {
        "path": "port",
        "label": "端口",
        "type": "number",
        "group": "基本信息"
      },
      {
        "path": "token",
        "label": "Token",
        "type": "text",
        "group": "基本信息",
        "secret": true
      },
      {
        "path": "uuid",
        "label": "UUID",
        "type": "text",
        "group": "基本信息"
      },
      {
        "path": "password",
        "label": "密码",
        "type": "text",
        "group": "基本信息",
        "secret": true
      },
      {
        "path": "ip",
        "label": "ip",
        "type": "text",
        "group": "高级参数"
      },
      {
        "path": "heartbeat-interval",
        "label": "心跳间隔（毫秒）",
        "type": "number",
        "group": "高级参数"
      },
      {
        "path": "alpn",
        "label": "ALPN 协议",
        "type": "list",
        "group": "TLS 与安全"
      },
      {
        "path": "reduce-rtt",
        "label": "启用 0-RTT",
        "type": "bool",
        "group": "高级参数"
      },
      {
        "path": "request-timeout",
        "label": "请求超时（毫秒）",
        "type": "number",
        "group": "高级参数"
      },
      {
        "path": "udp-relay-mode",
        "label": "UDP 中继模式",
        "type": "text",
        "group": "高级参数",
        "choices": [
          "native",
          "quic"
        ]
      },
      {
        "path": "congestion-controller",
        "label": "拥塞控制",
        "type": "text",
        "group": "高级参数",
        "choices": [
          "cubic",
          "new_reno",
          "bbr"
        ]
      },
      {
        "path": "disable-sni",
        "label": "禁用 SNI",
        "type": "bool",
        "group": "TLS 与安全"
      },
      {
        "path": "max-udp-relay-packet-size",
        "label": "max-udp-relay-packet-size",
        "type": "number",
        "group": "高级参数"
      },
      {
        "path": "fast-open",
        "label": "快速打开",
        "type": "bool",
        "group": "高级参数"
      },
      {
        "path": "max-open-streams",
        "label": "最大并行流",
        "type": "number",
        "group": "高级参数"
      },
      {
        "path": "cwnd",
        "label": "拥塞窗口",
        "type": "number",
        "group": "高级参数"
      },
      {
        "path": "bbr-profile",
        "label": "BBR 配置",
        "type": "text",
        "group": "高级参数"
      },
      {
        "path": "skip-cert-verify",
        "label": "跳过证书验证",
        "type": "bool",
        "group": "TLS 与安全",
        "help": "未配置时验证证书，开启将跳过验证"
      },
      {
        "path": "name-cert-verify",
        "label": "证书名称校验",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "fingerprint",
        "label": "证书指纹",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "certificate",
        "label": "客户端证书",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "private-key",
        "label": "客户端私钥",
        "type": "text",
        "group": "TLS 与安全",
        "secret": true
      },
      {
        "path": "recv-window-conn",
        "label": "连接接收窗口（字节）",
        "type": "number",
        "group": "高级参数"
      },
      {
        "path": "recv-window",
        "label": "接收窗口（字节）",
        "type": "number",
        "group": "高级参数"
      },
      {
        "path": "disable-mtu-discovery",
        "label": "disable-mtu-discovery",
        "type": "bool",
        "group": "高级参数"
      },
      {
        "path": "max-datagram-frame-size",
        "label": "max-datagram-frame-size",
        "type": "number",
        "group": "高级参数"
      },
      {
        "path": "sni",
        "label": "服务器名称 SNI",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "ech-opts.enable",
        "label": "enable",
        "type": "bool",
        "group": "ECH"
      },
      {
        "path": "ech-opts.config",
        "label": "config",
        "type": "text",
        "group": "ECH"
      },
      {
        "path": "ech-opts.query-server-name",
        "label": "query-server-name",
        "type": "text",
        "group": "ECH"
      },
      {
        "path": "udp-over-stream",
        "label": "UDP over stream",
        "type": "bool",
        "group": "高级参数"
      },
      {
        "path": "udp-over-stream-version",
        "label": "UDP over stream 版本",
        "type": "number",
        "group": "高级参数"
      },
      {
        "path": "tfo",
        "label": "TCP Fast Open",
        "type": "bool",
        "group": "拨号设置"
      },
      {
        "path": "mptcp",
        "label": "多路径 TCP",
        "type": "bool",
        "group": "拨号设置"
      },
      {
        "path": "interface-name",
        "label": "绑定网卡",
        "type": "text",
        "group": "拨号设置"
      },
      {
        "path": "routing-mark",
        "label": "路由标记（Linux）",
        "type": "number",
        "group": "拨号设置",
        "help": "仅适用于 Linux；macOS 不设置此项"
      },
      {
        "path": "ip-version",
        "label": "IP 版本偏好",
        "type": "text",
        "group": "拨号设置",
        "choices": [
          "dual",
          "ipv4",
          "ipv6",
          "ipv4-prefer",
          "ipv6-prefer"
        ]
      },
      {
        "path": "dialer-proxy",
        "label": "前置代理节点",
        "type": "text",
        "group": "拨号设置",
        "help": "引用现有节点名称，不能形成循环"
      }
    ]
  },
  "hysteria": {
    "label": "Hysteria",
    "fields": [
      {
        "path": "name",
        "label": "名称",
        "type": "text",
        "group": "基本信息"
      },
      {
        "path": "server",
        "label": "服务器",
        "type": "text",
        "group": "基本信息"
      },
      {
        "path": "port",
        "label": "端口",
        "type": "number",
        "group": "基本信息"
      },
      {
        "path": "ports",
        "label": "跳跃端口",
        "type": "text",
        "group": "高级参数"
      },
      {
        "path": "protocol",
        "label": "SSR 协议",
        "type": "text",
        "group": "基本信息"
      },
      {
        "path": "obfs-protocol",
        "label": "obfs-protocol",
        "type": "text",
        "group": "高级参数"
      },
      {
        "path": "up",
        "label": "上行带宽",
        "type": "text",
        "group": "高级参数",
        "help": "例如 100 Mbps；留空采用内核默认"
      },
      {
        "path": "up-speed",
        "label": "up-speed",
        "type": "number",
        "group": "高级参数"
      },
      {
        "path": "down",
        "label": "下行带宽",
        "type": "text",
        "group": "高级参数",
        "help": "例如 100 Mbps；留空采用内核默认"
      },
      {
        "path": "down-speed",
        "label": "down-speed",
        "type": "number",
        "group": "高级参数"
      },
      {
        "path": "auth",
        "label": "auth",
        "type": "text",
        "group": "高级参数"
      },
      {
        "path": "auth-str",
        "label": "auth-str",
        "type": "text",
        "group": "高级参数"
      },
      {
        "path": "obfs",
        "label": "混淆方式",
        "type": "text",
        "group": "高级参数"
      },
      {
        "path": "sni",
        "label": "服务器名称 SNI",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "ech-opts.enable",
        "label": "enable",
        "type": "bool",
        "group": "ECH"
      },
      {
        "path": "ech-opts.config",
        "label": "config",
        "type": "text",
        "group": "ECH"
      },
      {
        "path": "ech-opts.query-server-name",
        "label": "query-server-name",
        "type": "text",
        "group": "ECH"
      },
      {
        "path": "skip-cert-verify",
        "label": "跳过证书验证",
        "type": "bool",
        "group": "TLS 与安全",
        "help": "未配置时验证证书，开启将跳过验证"
      },
      {
        "path": "name-cert-verify",
        "label": "证书名称校验",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "fingerprint",
        "label": "证书指纹",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "certificate",
        "label": "客户端证书",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "private-key",
        "label": "客户端私钥",
        "type": "text",
        "group": "TLS 与安全",
        "secret": true
      },
      {
        "path": "alpn",
        "label": "ALPN 协议",
        "type": "list",
        "group": "TLS 与安全"
      },
      {
        "path": "recv-window-conn",
        "label": "连接接收窗口（字节）",
        "type": "number",
        "group": "高级参数"
      },
      {
        "path": "recv-window",
        "label": "接收窗口（字节）",
        "type": "number",
        "group": "高级参数"
      },
      {
        "path": "disable-mtu-discovery",
        "label": "disable-mtu-discovery",
        "type": "bool",
        "group": "高级参数"
      },
      {
        "path": "fast-open",
        "label": "快速打开",
        "type": "bool",
        "group": "高级参数"
      },
      {
        "path": "hop-interval",
        "label": "跳跃间隔",
        "type": "number",
        "group": "高级参数",
        "help": "例如 30s"
      },
      {
        "path": "tfo",
        "label": "TCP Fast Open",
        "type": "bool",
        "group": "拨号设置"
      },
      {
        "path": "mptcp",
        "label": "多路径 TCP",
        "type": "bool",
        "group": "拨号设置"
      },
      {
        "path": "interface-name",
        "label": "绑定网卡",
        "type": "text",
        "group": "拨号设置"
      },
      {
        "path": "routing-mark",
        "label": "路由标记（Linux）",
        "type": "number",
        "group": "拨号设置",
        "help": "仅适用于 Linux；macOS 不设置此项"
      },
      {
        "path": "ip-version",
        "label": "IP 版本偏好",
        "type": "text",
        "group": "拨号设置",
        "choices": [
          "dual",
          "ipv4",
          "ipv6",
          "ipv4-prefer",
          "ipv6-prefer"
        ]
      },
      {
        "path": "dialer-proxy",
        "label": "前置代理节点",
        "type": "text",
        "group": "拨号设置",
        "help": "引用现有节点名称，不能形成循环"
      }
    ]
  },
  "anytls": {
    "label": "AnyTLS",
    "fields": [
      {
        "path": "name",
        "label": "名称",
        "type": "text",
        "group": "基本信息"
      },
      {
        "path": "server",
        "label": "服务器",
        "type": "text",
        "group": "基本信息"
      },
      {
        "path": "port",
        "label": "端口",
        "type": "number",
        "group": "基本信息"
      },
      {
        "path": "password",
        "label": "密码",
        "type": "text",
        "group": "基本信息",
        "secret": true
      },
      {
        "path": "alpn",
        "label": "ALPN 协议",
        "type": "list",
        "group": "TLS 与安全"
      },
      {
        "path": "sni",
        "label": "服务器名称 SNI",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "ech-opts.enable",
        "label": "enable",
        "type": "bool",
        "group": "ECH"
      },
      {
        "path": "ech-opts.config",
        "label": "config",
        "type": "text",
        "group": "ECH"
      },
      {
        "path": "ech-opts.query-server-name",
        "label": "query-server-name",
        "type": "text",
        "group": "ECH"
      },
      {
        "path": "shadow-tls-opts.password",
        "label": "密码",
        "type": "text",
        "group": "ShadowTLS",
        "secret": true
      },
      {
        "path": "shadow-tls-opts.version",
        "label": "协议版本",
        "type": "number",
        "group": "ShadowTLS"
      },
      {
        "path": "restls-opts.password",
        "label": "密码",
        "type": "text",
        "group": "Restls",
        "secret": true
      },
      {
        "path": "restls-opts.version-hint",
        "label": "version-hint",
        "type": "text",
        "group": "Restls"
      },
      {
        "path": "restls-opts.restls-script",
        "label": "restls-script",
        "type": "text",
        "group": "Restls"
      },
      {
        "path": "jls-opts.username",
        "label": "用户名",
        "type": "text",
        "group": "JLS"
      },
      {
        "path": "jls-opts.password",
        "label": "密码",
        "type": "text",
        "group": "JLS",
        "secret": true
      },
      {
        "path": "client-fingerprint",
        "label": "客户端握手指纹",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "skip-cert-verify",
        "label": "跳过证书验证",
        "type": "bool",
        "group": "TLS 与安全",
        "help": "未配置时验证证书，开启将跳过验证"
      },
      {
        "path": "name-cert-verify",
        "label": "证书名称校验",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "fingerprint",
        "label": "证书指纹",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "certificate",
        "label": "客户端证书",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "private-key",
        "label": "客户端私钥",
        "type": "text",
        "group": "TLS 与安全",
        "secret": true
      },
      {
        "path": "udp",
        "label": "允许 UDP",
        "type": "bool",
        "group": "高级参数"
      },
      {
        "path": "client-metadata",
        "label": "client-metadata",
        "type": "text",
        "group": "高级参数"
      },
      {
        "path": "idle-session-check-interval",
        "label": "idle-session-check-interval",
        "type": "number",
        "group": "高级参数"
      },
      {
        "path": "idle-session-timeout",
        "label": "idle-session-timeout",
        "type": "number",
        "group": "高级参数"
      },
      {
        "path": "min-idle-session",
        "label": "min-idle-session",
        "type": "number",
        "group": "高级参数"
      },
      {
        "path": "disable-reuse",
        "label": "disable-reuse",
        "type": "bool",
        "group": "高级参数"
      },
      {
        "path": "tfo",
        "label": "TCP Fast Open",
        "type": "bool",
        "group": "拨号设置"
      },
      {
        "path": "mptcp",
        "label": "多路径 TCP",
        "type": "bool",
        "group": "拨号设置"
      },
      {
        "path": "interface-name",
        "label": "绑定网卡",
        "type": "text",
        "group": "拨号设置"
      },
      {
        "path": "routing-mark",
        "label": "路由标记（Linux）",
        "type": "number",
        "group": "拨号设置",
        "help": "仅适用于 Linux；macOS 不设置此项"
      },
      {
        "path": "ip-version",
        "label": "IP 版本偏好",
        "type": "text",
        "group": "拨号设置",
        "choices": [
          "dual",
          "ipv4",
          "ipv6",
          "ipv4-prefer",
          "ipv6-prefer"
        ]
      },
      {
        "path": "dialer-proxy",
        "label": "前置代理节点",
        "type": "text",
        "group": "拨号设置",
        "help": "引用现有节点名称，不能形成循环"
      }
    ]
  },
  "snell": {
    "label": "Snell",
    "fields": [
      {
        "path": "name",
        "label": "名称",
        "type": "text",
        "group": "基本信息"
      },
      {
        "path": "server",
        "label": "服务器",
        "type": "text",
        "group": "基本信息"
      },
      {
        "path": "port",
        "label": "端口",
        "type": "number",
        "group": "基本信息"
      },
      {
        "path": "psk",
        "label": "预共享密钥",
        "type": "text",
        "group": "基本信息",
        "secret": true
      },
      {
        "path": "udp",
        "label": "允许 UDP",
        "type": "bool",
        "group": "高级参数"
      },
      {
        "path": "version",
        "label": "协议版本",
        "type": "number",
        "group": "基本信息"
      },
      {
        "path": "reuse",
        "label": "reuse",
        "type": "bool",
        "group": "高级参数"
      },
      {
        "path": "obfs-opts",
        "label": "obfs-opts",
        "type": "object",
        "group": "高级参数"
      },
      {
        "path": "client-fingerprint",
        "label": "客户端握手指纹",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "tfo",
        "label": "TCP Fast Open",
        "type": "bool",
        "group": "拨号设置"
      },
      {
        "path": "mptcp",
        "label": "多路径 TCP",
        "type": "bool",
        "group": "拨号设置"
      },
      {
        "path": "interface-name",
        "label": "绑定网卡",
        "type": "text",
        "group": "拨号设置"
      },
      {
        "path": "routing-mark",
        "label": "路由标记（Linux）",
        "type": "number",
        "group": "拨号设置",
        "help": "仅适用于 Linux；macOS 不设置此项"
      },
      {
        "path": "ip-version",
        "label": "IP 版本偏好",
        "type": "text",
        "group": "拨号设置",
        "choices": [
          "dual",
          "ipv4",
          "ipv6",
          "ipv4-prefer",
          "ipv6-prefer"
        ]
      },
      {
        "path": "dialer-proxy",
        "label": "前置代理节点",
        "type": "text",
        "group": "拨号设置",
        "help": "引用现有节点名称，不能形成循环"
      }
    ]
  },
  "socks5": {
    "label": "SOCKS5",
    "fields": [
      {
        "path": "name",
        "label": "名称",
        "type": "text",
        "group": "基本信息"
      },
      {
        "path": "server",
        "label": "服务器",
        "type": "text",
        "group": "基本信息"
      },
      {
        "path": "port",
        "label": "端口",
        "type": "number",
        "group": "基本信息"
      },
      {
        "path": "username",
        "label": "用户名",
        "type": "text",
        "group": "基本信息"
      },
      {
        "path": "password",
        "label": "密码",
        "type": "text",
        "group": "基本信息",
        "secret": true
      },
      {
        "path": "tls",
        "label": "启用 TLS",
        "type": "bool",
        "group": "TLS 与安全"
      },
      {
        "path": "udp",
        "label": "允许 UDP",
        "type": "bool",
        "group": "高级参数"
      },
      {
        "path": "skip-cert-verify",
        "label": "跳过证书验证",
        "type": "bool",
        "group": "TLS 与安全",
        "help": "未配置时验证证书，开启将跳过验证"
      },
      {
        "path": "name-cert-verify",
        "label": "证书名称校验",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "fingerprint",
        "label": "证书指纹",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "certificate",
        "label": "客户端证书",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "private-key",
        "label": "客户端私钥",
        "type": "text",
        "group": "TLS 与安全",
        "secret": true
      },
      {
        "path": "tfo",
        "label": "TCP Fast Open",
        "type": "bool",
        "group": "拨号设置"
      },
      {
        "path": "mptcp",
        "label": "多路径 TCP",
        "type": "bool",
        "group": "拨号设置"
      },
      {
        "path": "interface-name",
        "label": "绑定网卡",
        "type": "text",
        "group": "拨号设置"
      },
      {
        "path": "routing-mark",
        "label": "路由标记（Linux）",
        "type": "number",
        "group": "拨号设置",
        "help": "仅适用于 Linux；macOS 不设置此项"
      },
      {
        "path": "ip-version",
        "label": "IP 版本偏好",
        "type": "text",
        "group": "拨号设置",
        "choices": [
          "dual",
          "ipv4",
          "ipv6",
          "ipv4-prefer",
          "ipv6-prefer"
        ]
      },
      {
        "path": "dialer-proxy",
        "label": "前置代理节点",
        "type": "text",
        "group": "拨号设置",
        "help": "引用现有节点名称，不能形成循环"
      }
    ]
  },
  "http": {
    "label": "HTTP / HTTPS",
    "fields": [
      {
        "path": "name",
        "label": "名称",
        "type": "text",
        "group": "基本信息"
      },
      {
        "path": "server",
        "label": "服务器",
        "type": "text",
        "group": "基本信息"
      },
      {
        "path": "port",
        "label": "端口",
        "type": "number",
        "group": "基本信息"
      },
      {
        "path": "username",
        "label": "用户名",
        "type": "text",
        "group": "基本信息"
      },
      {
        "path": "password",
        "label": "密码",
        "type": "text",
        "group": "基本信息",
        "secret": true
      },
      {
        "path": "tls",
        "label": "启用 TLS",
        "type": "bool",
        "group": "TLS 与安全"
      },
      {
        "path": "sni",
        "label": "服务器名称 SNI",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "skip-cert-verify",
        "label": "跳过证书验证",
        "type": "bool",
        "group": "TLS 与安全",
        "help": "未配置时验证证书，开启将跳过验证"
      },
      {
        "path": "name-cert-verify",
        "label": "证书名称校验",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "fingerprint",
        "label": "证书指纹",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "certificate",
        "label": "客户端证书",
        "type": "text",
        "group": "TLS 与安全"
      },
      {
        "path": "private-key",
        "label": "客户端私钥",
        "type": "text",
        "group": "TLS 与安全",
        "secret": true
      },
      {
        "path": "headers",
        "label": "请求头",
        "type": "object",
        "group": "高级参数"
      },
      {
        "path": "tfo",
        "label": "TCP Fast Open",
        "type": "bool",
        "group": "拨号设置"
      },
      {
        "path": "mptcp",
        "label": "多路径 TCP",
        "type": "bool",
        "group": "拨号设置"
      },
      {
        "path": "interface-name",
        "label": "绑定网卡",
        "type": "text",
        "group": "拨号设置"
      },
      {
        "path": "routing-mark",
        "label": "路由标记（Linux）",
        "type": "number",
        "group": "拨号设置",
        "help": "仅适用于 Linux；macOS 不设置此项"
      },
      {
        "path": "ip-version",
        "label": "IP 版本偏好",
        "type": "text",
        "group": "拨号设置",
        "choices": [
          "dual",
          "ipv4",
          "ipv6",
          "ipv4-prefer",
          "ipv6-prefer"
        ]
      },
      {
        "path": "dialer-proxy",
        "label": "前置代理节点",
        "type": "text",
        "group": "拨号设置",
        "help": "引用现有节点名称，不能形成循环"
      }
    ]
  },
  "direct": {
    "label": "指定网卡直连",
    "fields": [
      {
        "path": "name",
        "label": "节点名称",
        "type": "text",
        "group": "基本信息",
        "help": "用于在规则或 DNS 解析中识别该直连出口，例如：有线网卡直连"
      },
      {
        "path": "interface-name",
        "label": "出站网卡",
        "type": "text",
        "group": "基本信息",
        "help": "流量将不经过代理服务器，直接从选定的本地网卡发出（需要连接物理或可用路由网卡）"
      }
    ]
  }
};
