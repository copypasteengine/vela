# SwanRoute

SwanRoute 是一个多平台个人代理客户端，负责管理订阅、策略出口、系统代理、TUN、局域网共享与内核进程。界面基于 Tauri + React，支持 macOS、Windows 和 Linux。名称与天鹅图标对应“迁徙、跨区与线路”的含义，内部包名和应用标识继续使用 `pinroute` 以保持旧数据兼容。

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

## 路由与出口

- 选择地区时默认用 `url-test` 在同地区节点间自动选择，节点故障会转移。
- 在节点页把某条线路设为“地区固定”后，该地区对应的当前出口和所有地区规则都会锁到这条线路，不再自动跳 IP；再次点击可恢复自动。
- “固定节点”是全局单节点锁定。规则按从上到下匹配，本地规则优先于订阅规则。
- 未命中规则时，`规则直连` 使用本地网络；`规则+默认` 使用首屏出口；`全局` 忽略规则。

## 订阅配置

订阅会被解析为 SwanRoute 本地节点与规则，再由当前设置生成 Mihomo YAML。原始订阅 YAML 不会直接作为内核配置运行，因此订阅中的 DNS、TUN、控制器等设置不会覆盖 SwanRoute 界面配置。

订阅刷新时会重新核验节点归属地；已经核验的节点会复用上次核验结果，新增或未核验节点需完成检测后才能参与默认出口和地区规则。

如果订阅服务返回 Clash 标准的 `subscription-userinfo` 响应头，SwanRoute 会同时显示剩余流量、已用流量和到期日期。该信息只在刷新订阅时更新；不返回此响应头的订阅不会显示流量块。

## 内核更新

设置页支持检查、自动检查、自动安装（仅未连接时）和手动替换 Mihomo。用户内核放在应用数据目录的 `core/` 下，文件名必须为 `mihomo`（Windows 为 `mihomo.exe`）。设置页的“打开内核目录”会在目录中生成 `README.txt`，写明各平台下载、解压和放置方式；替换后点“重新检测”即可。

GitHub 官方下载无法直连时，应用会尝试公开的 GitHub 下载加速源，并始终用 GitHub Release API 提供的 SHA-256 摘要校验文件；没有摘要时不会使用镜像。所有内核替换都先执行 `-v` 验证，失败会保留当前内核。

TUN 模式使用的特权内核会在下次 TUN 连接时同步到助手安装目录。如果用户内核已变化，系统可能再次要求一次管理员授权。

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

The SwanRoute icon is adapted from “Swan breeze” by Lorc
(https://game-icons.net/1x1/lorc/swan-breeze.html), licensed under CC BY 3.0.
See `THIRD_PARTY_NOTICES.md` for details.
