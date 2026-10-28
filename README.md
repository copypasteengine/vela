# PinRoute

PinRoute 是一个面向个人使用的 macOS 代理客户端。它负责管理订阅、策略出口、系统代理、TUN、局域网共享与内核进程，界面基于 Tauri + React 构建。

## 本地开发

需要 macOS 12 或更高版本、Apple Silicon、Node.js 22+、Rust 1.90+ 和 Xcode Command Line Tools。

```bash
npm ci
npm run tauri:dev
```

本地测试与打包：

```bash
npm test
npm run tauri:build -- --bundles app,dmg
```

构建时会自动下载 Mihomo 并编译提权 helper，产物位于 `src-tauri/target/release/bundle/`。这些运行时二进制不会提交进仓库。

## 自动发布

每次向 `main` 分支推送，GitHub Actions 会依次测试、构建 Apple Silicon 版本，并发布一个新的 GitHub Release。也可以在 Actions 页面手动运行 `Build and release macOS app`。

- 版本号：`0.1.<GitHub run number>`，每次运行自动递增
- 标签：与版本号对应，例如 `v0.1.42`
- 产物：DMG、ZIP、SHA-256 校验文件
- 手动改版本：`npm run version:set -- 0.1.42 42`

当前构建使用 ad-hoc 签名，不依赖 Apple Developer 证书。首次打开时如被 Gatekeeper 拦截，请在 Finder 中右键应用并选择“打开”。
