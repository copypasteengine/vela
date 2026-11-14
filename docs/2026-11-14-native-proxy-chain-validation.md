# 链式代理原生客户端验收

日期：2026-11-14（Asia/Shanghai）

结果：通过。实际启动 `target/debug/vela`，通过 macOS Accessibility 操作 Tauri 原生窗口及系统键盘输入，使用真实 Mihomo 和 TCP socket；没有使用浏览器模拟、DOM 注入或伪造的出口核验结果。

## 测试方法

构建：

```sh
npm run build
cargo build -p vela --locked --features tray-smoke,tauri/custom-protocol
swiftc scripts/native-accessibility.swift -o /tmp/vela-native-chain-driver
python3 scripts/verify-native-proxy-chain.py --out /tmp/vela-native-chain-20261114-6
```

隔离设置中只预置节点连接参数，随后在真实界面选择入口、落地、输入线路名、保存、设为默认出口、编辑和移除入口。测试夹具仅启动客户端生成的运行配置，监听独立回环端口，不接管系统代理或 TUN。

HTTP CONNECT 入口 A/B、SOCKS5 落地和非 HTTP 二进制目标为独立的本机 TCP 服务。出口核验使用生产核验流程，实际通过链路访问公网 HTTPS 核验服务，没有预置地理信息。

## 已通过的检查

- 原生界面创建 HTTP → SOCKS5 链路并完成真实 HTTPS 出口核验。
- 链路完整往返传输 1,048,626 字节任意二进制数据，逐字节比较一致；入口、落地、目标服务均记录了实际流量。
- 入口 A 拒绝连接时，请求失败，目标服务连接数没有增加；恢复入口后传输恢复。
- 在界面将入口切换为 B，重新核验、选择出口并启动后，二进制流量经过 B，不再经过 A。
- 在界面移除前置入口，线路保留，重新核验后数据仅经过 SOCKS5 落地。
- 界面链路终点使用“目标服务”；创建界面没有“网站”文案。
- 测试结束后客户端和最后启动的 Mihomo 进程均已退出。

## 实测发现并修复

1. macOS 留下的 IPv6 接口作用域默认路由（`UGcIg`）被误判为全局 TUN 接管。现在忽略带 `I` 标志的接口作用域路由，仍识别非作用域的默认路由和分割默认路由。新增回归测试，网络诊断相关 3 项测试通过。
2. 新线路已持久化但核验启动被网络安全检查拒绝时，新建表单仍保留，重试会提示同名。现在展示已经保存的线路并保留错误提示，可从已保存结果重试核验。关闭外部 TUN 前的原生重测已确认显示“线路已保存”和“核验线路”。

## 证据及范围

原始证据目录：`/tmp/vela-native-chain-20261114-6`。

- `result.json`：5 项验收均通过。
- `network-events.json`：入口、落地、目标的真实连接和字节记录。
- `native-chain-dark.json`、`native-chain-light.json`、`native-chain-verified.json`、`native-chain-complete.json`：原生 Accessibility 控件树。

系统窗口截图调用返回 `could not create image from window`，本轮没有生成 PNG，因此不宣称完成截图视觉验收。测试覆盖本机双跳 TCP 和公网 HTTPS 核验，不代表已经验证远程代理质量、UDP/STUN、DNS 泄露或系统 TUN 接管。
