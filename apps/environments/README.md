# Vela Environments

独立的浏览器与终端工作区预览。与 Vela 代理客户端同仓库、独立安装与运行。

## 当前可用

- 创建、编辑、启动、停止和移除本机环境；每个环境有自己的浏览器数据与默认工作目录。
- 手动添加 HTTP / HTTPS / SOCKS5 入口；解密 Vela / PinRoute 加密备份，预览并选择一个落地节点，导入完整前置链路及必要附件。
- 每个运行环境使用自己的 Mihomo 进程、端口和规则；不改变系统代理，没有自动选路和直连回退。主界面异常退出后，私有管道关闭，守护进程停止网关。
- 启动本机 Chrome / Edge 的专用配置目录，设置浏览器语言、CDP 时区与区域；关闭非代理 UDP 和 QUIC。具体网页、Worker 和媒体兼容性需要继续覆盖。
- 集成 PTY 终端；设置本次会话的 HTTP/SOCKS 代理、TZ 和区域变量，保留有界内存中的输出。沿用本机工具及凭据，不是系统隔离或凭据沙箱。
- 手动核验网关出口；再次检测发现 IP 变化时停止环境。此检查不是每个请求的出口锁定，也不是自动后台监控。
- 导出不含节点、地址、密码和终端文本的诊断报告。

## 明确边界

本机模式是默认路径，不运行虚拟机。忽略代理变量的工具、已有 IDE 进程和其他本机程序不受专用网关约束。时区、语言变量并非所有运行时都支持。

完整虚拟环境仅保留配置原型和拒绝启动的能力门禁，没有发布镜像、完整运行器或三平台隔离验收。Camoufox 未集成；云端电脑、SSH 环境接入未实现。不会将这些能力显示为可用，也不会自动安装重型组件。

没有自动共享浏览器与 CLI 登录，也未修改系统默认浏览器处理 OAuth 回调。遇到外部登录流程，应确认打开的是专用浏览器。

数据位于应用标识 `app.vela.environments` 对应的系统应用数据目录，不读取 Vela 的配置目录。代理凭据保存在本机应用配置中，继承当前用户目录访问权限；不做云同步。移除环境会把内部数据移入同目录的 `trash/`，外部工作目录保持原样；自动快照、恢复界面和文件传输尚未提供。

## 开发

需要 Node.js 22+、Rust、Tauri 平台依赖及本机 Chrome / Edge。

```sh
npm ci --prefix apps/environments
node scripts/prepare-sidecars.mjs --core-only
cd apps/environments
npm run tauri:dev
```

开发运行时可在“组件与能力”选择准备好的 Mihomo 文件。正式构建会把该内核作为独立副本放入附属应用；不打包 Vela、TUN 助手、QEMU 或浏览器。

```sh
npm run tauri:build -- --bundles app,dmg  # macOS
npm run tauri:build -- --bundles nsis    # Windows
npm run tauri:build -- --bundles deb,appimage  # Linux
```

附属应用和环境库使用独立 Cargo workspace/lockfile，重型依赖不进入普通 Vela 的构建。共享的 `vela-runtime` 和 `vela-backup-codec` 仍在根工作区。

## 验证

从仓库根目录运行：

```sh
cargo test --locked -p vela-backup-codec -p vela-runtime
cargo test --manifest-path crates/environment/Cargo.toml --locked
npm run build --prefix apps/environments
VELA_ENV_TEST_CORE="$PWD/src-tauri/resources/bin/mihomo" cargo test --manifest-path crates/environment/Cargo.toml --locked real_gateways -- --ignored
VELA_ENV_TEST_CORE="$PWD/src-tauri/resources/bin/mihomo" cargo test --manifest-path crates/environment/Cargo.toml --locked real_browser_and_terminal -- --ignored
```

Windows 将内核路径改为绝对 `.exe` 路径；浏览器测试需要可用的桌面会话。原生验收使用 `smoke,tauri/custom-protocol` 构建和独立临时目录，见 `scripts/verify-native.py`。

独立流水线 `.github/workflows/environments.yml` 构建三个平台安装包；仅 `environments-vX.Y.Z` 标签发布独立预览版本，不替换 Vela Release。尚未执行远端 CI，不能据本机结果宣称 Windows / Linux 原生验收通过。
