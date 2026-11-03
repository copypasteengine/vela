# 2026-11-03 DNS 上游与进程规则

本轮基于已发布至 `main` 的 `5b2626e` 开发，DNS 与进程规则随本次主分支更新交由 GitHub Actions 构建发布。它们不包含在上一版 [v0.1.35](https://github.com/copypasteengine/pinroute/releases/tag/v0.1.35) 中。

## 实现

- 设置页提供自定义引导 DNS 与 HTTPS DoH 上游，每组 1 至 8 个。表单支持逐项错误提示、焦点定位、保存反馈和显式保存默认值；失败保留输入。
- 运行内核与独立探测内核使用同一组上游。保存先做格式和实际 Mihomo 配置校验，再通过既有配置事务持久化、热更新与回滚。关闭智能 DNS 时仅探测继续使用这些上游。
- DNS 属于本机偏好。不含设备偏好的恢复保留本机设置，含设备偏好的加密备份可携带自定义值；云同步不覆盖其他设备的 DNS。
- 配置格式升级至 4。默认 DNS 不新增序列化字段，云内容摘要继续沿用版本 2 规范；旧加密档案与同步基线仍可校验。
- 本地编辑与订阅导入支持 `PROCESS-NAME` / `PROCESS-PATH`。规则值、去重键和稳定 ID 保留大小写，拒绝逗号、控制字符及通配符，路径要求绝对路径和可执行文件名。
- 仅有生效的进程规则时设置 `find-process-mode: strict`，按需查找本机进程；规则全部停用、全部直连或全局策略时保持关闭。

## 验证

- TypeScript 检查与 Vite 生产构建通过。
- `cargo test -q --workspace --locked --offline -- --include-ignored`：192 项通过，0 失败（应用 182、助手 5、共享运行库 5）。
- 真实 Mihomo 校验自定义 DNS 的运行 / 探测配置；覆盖无节点时保存、非法输入拒绝、磁盘保存失败回退、加密备份恢复和旧云摘要兼容。
- macOS 实际启动隔离 Mihomo，将 `/usr/bin/curl` 请求送入本地 HTTP 代理。进程名和路径规则均拦截 curl，同时允许测试进程访问同一地址；热更新停用规则后 curl 恢复成功。未修改系统代理或启动 TUN。
- 真实 Chrome + 生产 React + Rust 后端回归通过。验证进程规则编辑与精确值保存、非法 DNS 拒绝、DNS 保存与显式恢复默认值；在两种主题下检查布局，原有取消连接、分页与状态刷新回归继续通过。

本机日志：`/private/tmp/pinroute-dns-process-tests.log`、`/private/tmp/pinroute-dns-process-frontend.log`、`/private/tmp/pinroute-dns-process-browser.log`。截图位于 `/private/tmp/pinroute-dns-process-browser/`。

## 边界与后续

- DNS 保存检查格式和内核兼容性，不代表当前网络能访问上游；当前只支持 HTTPS DoH，未加入 DoT 或内核扩展参数。
- 进程规则只匹配内核可识别的本机进程。局域网客户端不适用，无法识别时继续匹配后续规则；Windows / Linux 实机进程归属、权限和 TUN 路径尚待验证。
- 订阅导入差异预览、不支持规则的逐条原因和统一诊断事件视图仍待后续调整。
