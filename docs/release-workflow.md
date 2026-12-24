# Vela 公开通道自动构建与回切私仓发布流程

## 1. 背景说明

本仓库（`copypasteengine/vela`）日常保持为 **私有仓库（PRIVATE）**，而 `.github/workflows/release.yml` 包含 macOS Apple Silicon、Windows x64、Linux x64 三平台构建与原生交互验证任务。当私有仓库的 GitHub Actions 周期免费额度/预算耗尽时，私仓直接 `push main` 会被 GitHub 直接拦截（报错 `The job was not started because an Actions budget is preventing further use.`）。

为稳定沿用 GitHub 托管 Runner 完成全平台编译与 Release 自动发布，同时确保源码仓始终回归私有状态，仓库已固化标准化脚本 [scripts/publish-via-public.mjs](../scripts/publish-via-public.mjs)（`npm run release:public`）。

---

## 2. 标准发布步骤

1. **本地开发与验证（私仓状态）**
   - 在本地 `main` 分支完成代码修改，并将用户可感知变化写入 [CHANGELOG.md](../CHANGELOG.md) 顶部的 `## [Unreleased]` 小节。
   - 按需运行本地检查：
     ```bash
     cargo test --manifest-path src-tauri/Cargo.toml
     npx tsc --noEmit && npm run build
     node scripts/verify-release.mjs
     ```
   - 确认所有需发布的改动已提交到本地 `main` 分支（切勿 `git add .` 带入未追踪目录 `apps/`），此时**不要**在私仓状态下直接 `git push origin main`。

2. **预演检查（可选）**
   ```bash
   node scripts/publish-via-public.mjs --dry-run
   ```
   仅执行分支、工作区干净度、GitHub CLI 登录态与仓库当前可见性检查，不会改动仓库状态或发起推送。

3. **执行公开通道一键发布**
   ```bash
   npm run release:public
   ```
   （如需调整等待超时，可运行 `node scripts/publish-via-public.mjs --timeout 60`。）

---

## 3. 脚本自动化流程与安全保障

`scripts/publish-via-public.mjs` 按以下顺序自动执行，并通过 `try { ... } finally { restorePrivate(); }` 与 `SIGINT` / `SIGTERM` 信号处理确保无论成功、失败或中途取消，**都会切回私仓**：

1. **前置检查**：确认当前位于 `main` 分支、无未提交的已追踪改动（跳过未追踪 `apps/`）、`gh auth status` 有效，并记录初始仓库可见性（`PRIVATE` / `PUBLIC`）及当前最新构建 ID。
2. **切至公开通道**：若仓库当前为 `PRIVATE`，调用 GitHub CLI 临时切换为 `PUBLIC`（含瞬时 `5xx` 自动重试与切换后状态复核），随后轮询 `git ls-remote origin refs/heads/main` 确认 Git 服务端就绪后再推送。
3. **触发构建发布**：
   - 若本地 `HEAD` 领先 `origin/main`，执行 `git push origin main`（失败时 6 秒后自动重试一次）触发 `.github/workflows/release.yml`；
   - 若本地 `HEAD` 与 `origin/main` 已一致（如此前推送被预算拦截），则调用 `gh workflow run release.yml --ref main` 触发最新提交构建。
4. **全程监控构建**：等待新的构建运行出现后每 20 秒轮询一次各 Job 状态，直至全部完成且结果为 `success`。
5. **验收 Release 产物**：按 `v0.1.<run_number>` 计算预期版本号，核对 Git Tag 指向的 Commit SHA 与本地 `HEAD` 一致，确认 Release 页面存在 `SHA256SUMS.txt` 及安装包资产。
6. **自动切回私仓并复核**：退出 `try` 时在 `finally` 中自动将仓库改回 `PRIVATE`，通过 `gh repo view` 确认 `isPrivate === true` 后才结束。

---

## 4. Release Notes 生成规则

`release.yml` 的发布步骤调用 `scripts/release-notes.mjs`，不会使用 GitHub 自动生成的“自上一版本以来的全部提交”作为说明正文：

1. 若 `CHANGELOG.md` 存在与当前版本同名的 `## [0.1.xxx]` 小节，直接使用该小节（历史手工版本或需要单独定稿的版本）。
2. 否则读取当前提交的 `## [Unreleased]`，并与**上一个已发布且为当前提交祖先的 Release Tag** 中的 `## [Unreleased]` 逐条比较。只输出本次新增或改写的 `- ` 条目，保留其 `###` 分组标题与续行；上一版已有的旧条目全部留在 `CHANGELOG.md` 中作为归档，不会再次出现在新的 Release 页面。
3. 没有任何新条目时（例如纯 CI / 构建重跑），回退为 `上一个 Tag..当前提交` 的提交标题列表，并在正文注明；不会把上一版的更新条目冒充成本版新增。
4. 下载表、校验文件、安装升级说明、源码提交、Run 链接与版本比较链接保持统一模板。

因此日常开发只需要把本次用户可感知的变动写在 `## [Unreleased]` 顶部（可追加新条目或改写尚未发布的条目）；已经随某个 Tag 发布的文字不要再改写，若确实补充了旧功能应新建一条描述本次差异。`node scripts/verify-release.mjs` 覆盖了“历史积压不重复输出”“分组/续行保留”“无新增时回退提交”等回归。

## 5. 异常兜底

若脚本在极少数外部中断场景下未能完成 `finally` 回切，可手动执行以下命令立即恢复私仓并核查状态：

```bash
gh repo edit copypasteengine/vela --visibility private --accept-visibility-change-consequences
gh repo view copypasteengine/vela --json nameWithOwner,visibility,isPrivate
```
