# PinRoute

PinRoute 是一个多平台个人代理客户端，负责管理订阅、策略出口、系统代理、TUN、局域网共享与内核进程。界面基于 Tauri + React，支持 macOS、Windows 和 Linux。

## 平台支持

- macOS 12+：Apple Silicon，系统代理使用 `networksetup`，TUN 使用 LaunchDaemon helper
- Windows 10/11：x64，系统代理由当前用户 Internet Settings 接管，TUN 使用 Windows 服务 helper
- Linux：x64，系统代理支持 GNOME `gsettings`，TUN 使用 systemd helper 并通过 Polkit 授权

Linux 完整构建需要 `libwebkit2gtk-4.1-dev`、`libayatana-appindicator3-dev`、`librsvg2-dev`、`libxdo-dev`、`patchelf` 等依赖。TUN 模式还要求系统运行 systemd，并安装 Polkit 授权代理。

## 本地开发

需要 Node.js 22+、Rust 1.90+，以及当前平台对应的 Tauri 构建工具链。

```bash
npm ci
npm run tauri:dev
```

本地测试与打包：

```bash
npm test
npm run tauri:build
```

构建时会自动下载对应平台的 Mihomo、准备 Wintun（Windows），并编译提权 helper。运行时二进制不会提交进仓库，产物位于 `target/release/bundle/`。

## 自动发布

每次向 `main` 分支推送，GitHub Actions 会并行构建 macOS Apple Silicon、Windows x64 和 Linux x64，测试通过后发布一个新的 GitHub Release。也可以在 Actions 页面手动运行 `Build and release desktop app`。

- 版本号：`0.1.<GitHub run number>`，每次运行自动递增
- 标签：与版本号对应，例如 `v0.1.42`
- macOS：DMG、ZIP
- Windows：NSIS 安装程序
- Linux：AppImage、DEB
- 所有平台：独立 SHA-256 文件以及汇总的 `SHA256SUMS.txt`
- 手动改版本：`npm run version:set -- 0.1.42 42`

macOS 构建使用 ad-hoc 签名；Windows 未配置代码签名证书。首次运行时系统可能显示安全提示，请确认文件来自本仓库的 Release 后再允许打开。

## Third-party assets

The PinRoute icon is adapted from “Swan breeze” by Lorc
(https://game-icons.net/1x1/lorc/swan-breeze.html), licensed under CC BY 3.0.
See `THIRD_PARTY_NOTICES.md` for details.
