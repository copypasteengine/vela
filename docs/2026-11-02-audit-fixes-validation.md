# 复审问题修复与验证（2026-11-02）

[深度复审](2026-11-02-followup-code-audit.md) 中的 A01–A11 均已完成代码修复，并加入相应回归验证。当前工作区的前端构建、Rust 完整测试、应用及助手构建、Chrome 集成验证、发布工作流本地验证均通过。下文分别记录实际执行结果和平台验证边界。

审查基线为 `b64204c67b7386f9d9c50fb167dce6e26d0adee1`，修复尚未提交。执行环境为 macOS ARM64，Node.js `v24.20.0`、Rust `1.99.1`、Mihomo Meta `v1.19.33 darwin arm64`。

## 修复与对应验证

| 编号 | 修复后的行为 | 已执行的验证 |
| --- | --- | --- |
| A01 | 导出与恢复共用归档校验，以 12 MiB 序列化明文上限约束容量，移除与合法当前状态不一致的累计数量限制；保留附件大小及引用完整性检查。 | 两个订阅累计 2001 个节点真实加密、解密往返成功；201 个来源往返成功；超大归档在导出时即拒绝。 |
| A02 | Linux 修改每个设置前持久化预写记录，按原值和已记录目标值识别部分接管、部分恢复状态；兼容旧备份，避免覆盖外部代理。 | 使用真实备份文件逐个注入 9 个写入位置的失败，以及每个恢复中断位置，重试后均还原原值；外部接管保护回归通过。原生 gsettings 测试已加入，尚待 Linux 执行。 |
| A03 | 按稳定节点 ID 保留订阅节点名称，预留旧名称，避免重排或节点删除后外部 `dialer-proxy` 悄悄换绑。 | 真实 Mihomo 通过本地 HTTP 代理完成双层 CONNECT；订阅重排前后均返回上游 A 的标记 `A:2`。另外覆盖名称后缀保持及删除节点不换绑。 |
| A04 | 在配置锁内核对下载前的本地哈希，并原子创建恢复预览；下载期间有修改时进入冲突流程，保存本地加密副本。 | 真实本地 HTTP WebDAV 服务暂停归档响应，通过应用的 `save_rule` 保存规则，再释放响应；确认出现冲突、未生成恢复预览，且落盘副本可解密并包含本地修改。也验证无修改时可生成预览、预览后修改阻止应用。 |
| A05 | 完整恢复仅验证将要替换的新节点集合，普通导入继续合并校验现有节点。 | 旧节点引用缺失证书时，原合并校验确实失败；有效加密备份经过真实 Mihomo 校验后完成恢复，重新读取持久化文件确认旧故障节点已移除，恢复前快照仍保留。 |
| A06 | VLESS XHTTP 保留 `network`、Host、path、mode；HTTP 伪装及 HTTPUpgrade 映射正确；未知传输与暂不支持的 XHTTP `extra` 显式报错。 | 解析回归通过；生成的 XHTTP、HTTP 伪装和 HTTPUpgrade 配置由实际 Mihomo 接受。未使用外部 XHTTP 服务测试握手。 |
| A07 | Hysteria2 保留完整 `username:password`，各部分只进行一次百分号解码。 | 普通认证、编码冒号、`@`、`%` 和避免二次解码均通过；生成的 userpass 配置由实际 Mihomo 接受。未测试外部服务认证握手。 |
| A08 | 应用和助手共用有界版本探测：3 秒截止时间，标准输出、错误输出各最多 32 KiB，失败时终止并回收进程；异步入口使用阻塞任务线程。 | 真实子进程测试覆盖挂起、包装脚本退出但后代持有管道、无限输出及正常双管道输出；原 6 秒挂起场景在截止时间内返回。Unix 同时终止子进程组；Windows 原生行为未执行。 |
| A09 | 快照增加仅依赖规则相关内容的版本；规则内容变化自动刷新当前页，普通轮询不重复请求，过期响应不能覆盖新结果。 | 真实 Chrome 加载生产 React 构建并连接实际 Rust 数据方法：120 条规则、第二页、同数量内容替换、保留页码、延迟旧响应、4 秒稳定轮询均通过，无 JavaScript 异常。 |
| A10 | AppImage 自启使用经过存在性、绝对路径和可执行检查的 `APPIMAGE` 原始路径；普通安装保留当前程序路径。 | 删除模拟挂载目录后，真实执行保留的原始文件成功；原始文件缺失时拒绝启用。尚未执行真实 Linux AppImage 挂载及登录测试。 |
| A11 | 发布前原子创建指向构建提交的标签，再核对标签提交；既有标签不匹配时拒绝创建 Release 或覆盖附件，创建 Release 也显式指定提交。 | 提取并实际执行工作流中的发布 shell，用本地 `gh` 替身覆盖四种情况：主分支已前进的新标签、相同提交重跑、已有 Release 的错误标签、尚无 Release 的错误标签。四种均符合预期。 |

## 实际执行结果和证据

| 命令 | 结果 | 证据 |
| --- | --- | --- |
| `npm run build` | TypeScript 检查与 Vite 生产构建通过。 | [前端构建日志](audit-evidence/2026-11-02-fixed-frontend-build.txt) |
| `cargo test --workspace --locked --offline -- --include-ignored` | 143 项通过，0 失败：应用 133、助手 5、runtime 5。 | [完整测试日志](audit-evidence/2026-11-02-fixed-tests.txt) |
| `cargo build --workspace --locked --offline` | 应用、助手及工作区依赖实际编译通过。 | [Rust 构建日志](audit-evidence/2026-11-02-fixed-rust-build.txt) |
| `node scripts/verify-audit-fixes.mjs` | Chrome 与 Rust 后端集成验证通过。 | [结果](audit-evidence/2026-11-02-fixed-browser.txt)、[页面截图](audit-evidence/2026-11-02-rules-fixed.png) |
| `node scripts/verify-release.mjs` | 发布工作流的四种提交一致性场景通过。 | [结果](audit-evidence/2026-11-02-fixed-release.txt) |
| `git diff --check` | 无空白错误。 | 本地最终检查 |

143 项中包含一个浏览器后端服务入口测试；普通完整测试未设置专用环境变量时，该入口直接返回。浏览器交互断言由独立的 Chrome 验证脚本执行，其结果和截图单独保存。Linux 原生 gsettings 测试受目标平台条件编译控制，不计入本机的 143 项。

原始 6 项失败复现及 126 项基线测试日志保留在审查报告中，可与修复后的结果对照。

## 验证方式与边界

- Mihomo 转发、配置校验和恢复测试启动项目准备的实际内核进程。HTTP 上游与 WebDAV 使用隔离的本地测试服务；加密、落盘、应用配置事务使用项目实际代码，没有使用用户云端账号。
- Chrome 验证使用实际生产前端包及 Rust 后端方法；Tauri IPC 传输改接本地 HTTP，窗口和事件插件接口由测试适配。因此该结果覆盖页面与后端数据行为，不等同于原生 Tauri WebView 验证。
- Linux 恢复已完成故障注入验证。另有 `native_gsettings_roundtrip_in_an_isolated_session` 测试，在独立 D-Bus 会话、独立 dconf 配置目录中真实读写 gsettings；发布 CI 的 Linux 依赖已补齐，现有 `--include-ignored` 命令会执行它。本机没有 Linux 执行环境，因此不声称原生测试已通过。
- Windows/Linux 原生构建和桌面系统行为、真实 AppImage 登录自启、外部 XHTTP/Hysteria2 服务握手，以及 GitHub 远端发布未在本轮执行。XHTTP 非空 `extra` 当前明确拒绝自动转换，需要导入完整 Mihomo YAML。

## 复跑方法

先按项目现有流程准备当前平台的 Mihomo 资源，再从仓库根目录运行：

```sh
npm run build
cargo test --workspace --locked --offline -- --include-ignored
cargo build --workspace --locked --offline
node scripts/verify-audit-fixes.mjs
node scripts/verify-release.mjs
git diff --check
```

Chrome 验证需要本机 Chrome，以及支持全局 `WebSocket` 的 Node.js；本次使用 Node.js 24。macOS 默认查找 `/Applications/Google Chrome.app/Contents/MacOS/Google Chrome`，其它位置可通过 `PINROUTE_TEST_CHROME` 指定。脚本会创建隔离的浏览器用户目录和后端数据目录，退出时清理。

Linux 原生验证需要 `dbus-run-session`、dconf 和 GNOME proxy schemas，可单独运行：

```sh
cargo test -p pinroute --lib --locked --offline \
  system_proxy::linux::audit_additional::native_gsettings_roundtrip_in_an_isolated_session \
  -- --exact --ignored --nocapture
```
