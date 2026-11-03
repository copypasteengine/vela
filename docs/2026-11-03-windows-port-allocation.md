# Windows 自动构建端口分配修复

发布构建 [41590528338](https://github.com/copypasteengine/pinroute/actions/runs/41590528338) 的 Windows 测试失败；GeoIP 首次下载和节点失败切换测试均报“无法分配 TCP/UDP 均可用的本地端口”，底层为 Windows `WSAEACCES`（10013）。同一提交的 macOS 构建及另一台 Windows runner 的原生验证通过，表明该问题与 runner 的端口占用 / 保留状态有关。

## 原因与修复

Mihomo 的代理端口需要 TCP 与 UDP 同时可用。原实现反复绑定 TCP 端口 0，让系统选择端口，再检查同端口 UDP。在 Windows 上，TCP 可用的临时端口可能属于 UDP 受限范围；重复请求系统分配可能连续落入该范围，耗尽 64 次尝试。TCP 绑定遇到访问拒绝或占用时，原实现还会立即失败。

现在先尝试系统分配；失败后从非特权端口范围选取不同的候选，并在持有 TCP socket 时确认 UDP 可绑定。TCP / UDP 占用和访问拒绝会换端口重试，仍以 64 次为上限；其他 socket 错误立即返回并保留底层原因。不会修改系统端口保留配置或用户设置的代理端口。

## 验证

- 新增 / 加强的四项回归在修复前有三项失败，覆盖 UDP 单独占用后的重新选址、TCP 占用与拒绝重试、尝试次数上限和非端口错误直接返回；修复后全部通过。
- 本地完整测试 `cargo test -q --workspace --locked --offline -- --include-ignored`：195 项通过（应用 185、助手 5、共享运行库 5），包含真实 Mihomo 配置、连接与探测集成测试。
- 本次修复由下一次主分支推送触发三平台构建，Windows runner 上的最终验证以该构建结果为准。

本机证据：`/private/tmp/pinroute-release-36-windows.log`、`/private/tmp/pinroute-port-regression-before.log`、`/private/tmp/pinroute-windows-port-fix-tests.log`。
