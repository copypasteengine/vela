# AGENTS.md

## 发布路径（固定沿用）

- 本仓库默认保持 **PRIVATE（私有）**，由于私有仓库 GitHub Actions 预算限制，**禁止**在私仓状态下直接推送 `main` 来触发全平台打包发布。
- 需要打包发布新版本时，请在本地 `main` 分支完成以下步骤：
  1. 更新 [CHANGELOG.md](CHANGELOG.md) 中 `## [Unreleased]` 下的变更说明，确保所有工作区修改均已本地提交（保持工作区干净；未追踪目录 `apps/` 除外）。
  2. 运行必要本地验证（如 `cargo test --manifest-path src-tauri/Cargo.toml`、`npx tsc --noEmit`、`npm run build`、`node scripts/verify-release.mjs`、`npm run test:ui`）。
  3. 统一执行 `npm run release:public`（即 [scripts/publish-via-public.mjs](scripts/publish-via-public.mjs)，流程详见 [docs/release-workflow.md](docs/release-workflow.md)）。
- 该脚本会在 `try / finally` 与中断信号保护下自动完成：临时切至公开仓库（`PUBLIC`）→ 推送 `main`（或手动触发构建）→ 轮询等待全平台构建与 Release 发布成功 → 校验 Tag / Commit / 安装包清单 → **无条件切回私有仓库（`PRIVATE`）并复核状态**。

## 仓库卫生

- 切勿使用 `git add .` 或 `git add -A`，避免误提交本地未追踪目录 `apps/` 或临时截图产物 `docs/audit-evidence/`。
