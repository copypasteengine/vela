# Vela DESIGN.md

> **Vela Pure v2** · Architectural Zero-Card Materiality · Obsidian Graphite Dark & Warm Alabaster Light  
> Grounded in [src/styles/tokens.css](src/styles/tokens.css) and [design-system/vela/MASTER.md](design-system/vela/MASTER.md).

---

## 1. Visual Theme & Atmosphere

Vela is a cross-platform desktop proxy client (Tauri 2 + React 19 + Mihomo) built around real exit verification, region-first routing, and low-friction daily control in a minimum `1000×680` window.

- **Architectural Zero-Card Materiality**: Data-dense workbenches (`连接`, `节点`, `规则`, `订阅`, `设置`) reject nested, shadowed card boxes. Structure comes from whitespace, alignment, and crisp `1px` architectural hairlines (`--hairline`, `--hairline-subtle`).
- **Dual-Stage Contrast**:
  - **Overview (`概览`)**: Full-bleed vector world map stage with graticule lines, highlighted exit region, animated route arc, and frameless dual-horizon foreground (verified exit on the left, borderless live traffic telemetry on the right).
  - **Workbenches (`连接 / 节点 / 规则 / 订阅 / 设置`)**: Quiet, high-contrast surfaces where tabular numbers, rule priorities, and diagnostic details remain legible without visual noise competing behind text.
- **Brand Identity**: Minimalist black-gold mirrored V geometric mark (`#171717` charcoal + `#DDBB7C` warm gold, source `assets/vela-mark.svg`), paired with Obsidian Graphite Dark and Warm Alabaster Light themes.

---

## 2. Color Palette & Roles

All colors MUST be consumed via CSS tokens from [src/styles/tokens.css](src/styles/tokens.css). Never hardcode hex values or `rgba()` in page stylesheets.

### 2.1 Semantic Color Discipline

- **Luminous Emerald (`--ok`)** is strictly reserved for **live network state**: connected indicator, active exit arc, verified low latency (`< 120 ms`), active routing pills, and positive confirmation.
- **Champagne Gold (`--accent`)** is strictly reserved for **brand & structural emphasis**: Vela mark, pinned/selected region accents, traffic ranking bars, and active region filter pills.
- Do not mix `--ok` and `--accent` indiscriminately on generic buttons or decorative chrome.

### 2.2 Token Reference (Dark vs. Light)

| Semantic Role | Token | Dark (`:root`) | Light (`:root[data-theme="light"]`) | Usage |
| :--- | :--- | :--- | :--- | :--- |
| Canvas | `--bg` | `#0a0c10` | `#f6f5f1` | Main window background (Obsidian / Warm Alabaster) |
| Raised Surface | `--bg-raised` | `#11141c` | `#ffffff` | Toolbar strips, group headers, solid sub-panels |
| Elevated Solid | `--surface-solid` | `#141821` | `#ffffff` | Solid popovers, focused inputs, opaque containers |
| Hover Fill | `--bg-hover` | `rgba(255, 255, 255, 0.052)` | `rgba(20, 24, 32, 0.048)` | List row and button hover state |
| Active Fill | `--bg-active` | `rgba(255, 255, 255, 0.082)` | `rgba(20, 24, 32, 0.075)` | Pressed/selected subtle fill |
| Hairline | `--hairline` | `rgba(255, 255, 255, 0.088)` | `rgba(20, 24, 32, 0.095)` | Standard structural dividers and control outlines |
| Subtle Hairline | `--hairline-subtle` | `rgba(255, 255, 255, 0.055)` | `rgba(20, 24, 32, 0.06)` | Row-to-row separators inside lists |
| Strong Hairline | `--hairline-strong` | `rgba(255, 255, 255, 0.16)` | `rgba(20, 24, 32, 0.18)` | Hover borders, active pills, input focus |
| Primary Ink | `--text` | `#f2f4f8` | `#14171f` | Headings, node names, primary metrics (WCAG AA ≥ 4.5:1) |
| Secondary Ink | `--text-soft` | `#c4cbd8` | `#3a4150` | Body descriptions, metadata values |
| Muted Ink | `--text-muted` | `#8b95a8` | `#555e70` | Subtitles, column headers, timestamps |
| Faint Ink | `--text-faint` | `#7f899d` | `#5d6577` | Secondary separators, idle labels |
| Brand / Gold | `--accent` | `#e5c89b` | `#7a5214` | Brand mark, pinned status, ranking bars, region filter highlight |
| Live / Success | `--ok` | `#5cd9a6` | `#0f6d4f` | Connected state, exit arc, low latency (`< 120 ms`) |
| Caution / Warn | `--warn` | `#e6b96d` | `#86550d` | Medium latency (`120–300 ms`), stale/historical IP notice |
| Critical / Danger | `--danger` | `#ee7f76` | `#b52b2b` | Errors, high latency (`> 300 ms`), timeouts, destructive actions |
| Floating Chrome | `--chrome-bg` | `rgba(16, 19, 27, 0.84)` | `rgba(255, 254, 251, 0.88)` | Floating Dock, popovers, Spotlight palette |
| Strong Chrome | `--chrome-bg-strong` | `rgba(19, 23, 32, 0.96)` | `rgba(255, 255, 255, 0.98)` | Spatial drill-down cards, sheets, confirmation modals |
| Active Nav Pill | `--nav-thumb` | `#f2f4f8` (fg `#0a0c10`) | `#14171f` (fg `#ffffff`) | High-contrast active tab indicator in the Dock |

---

## 3. Typography Rules

- **UI Sans (`--font-ui`)**: `"SF Pro Text", "SF Pro Display", -apple-system, BlinkMacSystemFont, "PingFang SC", "Hiragino Sans GB", "Noto Sans SC", "Segoe UI", "Microsoft YaHei", "Helvetica Neue", sans-serif` — always native system rendering, never external web fonts.
- **Monospace (`--mono`)**: `"SF Mono", "SFMono-Regular", ui-monospace, Menlo, Consolas, monospace` with `font-variant-numeric: tabular-nums` enforced on all IP addresses, ports, latency (`ms`), traffic rates (`B/s`–`MB/s`), byte totals, and rule indices.

| Role | Token / Size | Weight | Tracking | Line Height | Usage |
| :--- | :--- | :--- | :--- | :--- | :--- |
| Overview Exit Hero | `30–34px` | `600` | `-0.028em` | `1.10` | Active exit country/region headline on Overview |
| Page Title | `--fs-title` (`21px`) | `600` | `--track-title` (`-0.026em`) | `--lead-title` (`1.20`) | Page titles (`连接`, `节点`, `规则`, `订阅`, `设置`) |
| Section Subhead | `--fs-sub` (`14.5px`) | `600` | `--track-sub` (`-0.015em`) | `--lead-compact` (`1.32`) | Group headings, drawer titles, node group names |
| Body / Row Title | `--fs-body` (`13.5px`) | `550–620` | `--track-body` (`0em`) | `--lead-body` (`1.48`) | Node names, connection hosts, setting labels |
| Compact Label | `--fs-sm` (`12.5px`) | `500` | `0em` | `1.35` | Segmented controls, toolbar buttons, badges |
| Metadata / Caption | `--fs-meta` (`11.5px`) | `450–550` | `--track-meta` (`0.015em`) | `1.35` | Secondary IP/ASN lines, timestamps, shortcut hints |

*Hard floor*: Necessary body/status copy must remain `>= 11.5px` (`--fs-meta`). Avoid `8–10px` micro-text.

---

## 4. Component Stylings

- **Floating Morphing Dock (`CommandBar`)**: Centered full-pill floating island (`--chrome-bg`, `backdrop-filter`, `--chrome-border`, `--chrome-shadow`). Houses the 6 primary pages (`概览`, `连接`, `节点`, `规则`, `订阅`, `设置`), a hairline divider, the live region trigger (`● 地区 ⌃` that morphs upward into `RegionPanel` without opening a centered modal), and the primary power control (`已连接` / `一键连接`).
- **Topbar Chrome (`44px`)**: Frameless drag region with macOS traffic lights / Windows-Linux window controls, brand mark, centered dynamic Route Whisper portal (`#vela-topbar-center`), global segmented switches (`直连|分流|全局` and `代理|TUN`), quick delay test, terminal proxy copy (`>_`), Spotlight (`⌘K`), and theme toggle.
- **Segmented Controls (`SegmentedSwitch`)**: Sliding active thumb (`--seg-track` + `--seg-thumb`) with crisp `1px` `--hairline` frame; instant zero-bounce response.
- **Buttons**:
  - Primary solid pill/rounded (`--hz-ink-bg` / `--hz-ink-fg`), subtle hairline pill (`--bg-input` + `--hairline`), icon action (`28×28px`, `--radius-sm` `8px`).
  - Region-scoped toolbar actions are explicitly grouped inside a tinted pill (`.nodes-region-actions`) with a short region tag and separated by a vertical hairline (`.nodes-actions-sep`) from global actions.
- **Zero-Card List Rows**:
  - **Nodes (`.node-row` / `.node-pass`)**: Flat hairline-separated rows (`1px solid --line-subtle`). State-carrying actions (chain link `.active`, current exit `.active`, pinned `.active`) cluster on the trailing edge adjacent to latency so hover-only actions (`Zap`, `QrCode`, `Pencil`, `RefreshCw`) never leave visual gaps when idle.
  - **Connections (`.conn-pass`)**: Compact 2-line ledger (`8px 10px` padding, `4px` internal gap) with process badge, target host, mono traffic totals, exit pill, and rule pill; clicking expands inline rule-drafting & connection actions.
  - **Rules**: Priority-ordered `#01`, `#02` hairline rows with source badge, rule type pill, target arrow, and elastic switch.
- **Elastic Switches**: Pill track (`--switch-track-off` / `--switch-track-on`) with crisp circular thumb and tactile `150ms` motion.

---

## 5. Layout Principles

- **Window Geometry**: Minimum `1000×680`, centered content budget `--content-width: 1220px`, horizontal gutter `--page-gutter: 28px` (`20px` at `<= 1080px`).
- **No App-Wide Left Sidebar**: Primary navigation stays strictly in the bottom floating Dock (`CommandBar`). An internal vertical category rail is permitted only inside `SettingsPage`.
- **Dock Clearance**: Every scrollable workbench (`conn-deck-scroll`, `nodes`, `rules`, `subscriptions`, `settings`) MUST reserve bottom clearance (`padding-bottom: 84px+`) so the floating Dock never occludes the final list row or pagination bar.
- **Geometry Scale**:
  - `--radius-xs: 6px` (micro tags)
  - `--radius-sm: 8px` (icon buttons, compact inputs)
  - `--radius-control: 9px` (process marks, standard fields)
  - `--radius-md: 11px` / `--radius: 12px` (sub-panels, popovers)
  - `--radius-lg / --radius-panel: 16px` (spatial drill-down sheets)
  - `--radius-pill: 999px` (Dock, segmented switches, status pills)
- **Motion Timing**: `--motion-micro: 110ms`, `--motion-fast: 150ms`, `--motion-base: 210ms`, `--motion-sheet: 300ms`; deceleration curve `--ease-out: cubic-bezier(0.23, 1, 0.32, 1)`; drawer curve `--ease-drawer: cubic-bezier(0.32, 0.72, 0, 1)`.

---

## 6. Depth & Elevation

- **Content Layer (`elev-0`)**: `--shadow-card: none`. List rows, sub-panels, and rule/node groups never cast drop shadows.
- **Floating Chrome (`elev-2`)**: `--chrome-shadow` (`0 22px 54px -14px rgba(0,0,0,0.78)` dark / `0 18px 44px -12px rgba(24,22,18,0.14)` light) + `inset 0 1px 0` top rim highlight, strictly reserved for the Dock, `RegionPanel`, `AnchoredPopover`, `SpotlightPalette`, and `Toast`.
- **Spatial Drill-Down Backdrops (`elev-3`)**: `.spatial-drilldown-stage` (used for Subscription Import/Refresh Preview, Rule Details, and Confirmations) uses high-opacity frosted scrims (`90%` `--bg` in Dark, `95%` `--bg` in Light, `blur(18px)`) so high-contrast buttons underneath never bleed through as muddy patches.

---

## 7. Do's and Don'ts

### Do
- Keep Overview telemetry completely borderless over the map canvas.
- Use `tabular-nums` monospace for every IP, latency, port, speed, and byte counter.
- Keep `RegionPanel` morphing smoothly upward from the Dock rather than spawning a detached centered modal.
- Cluster state-carrying row icon buttons (`Link2`, `ArrowRightCircle`, `Pin`) on the right edge next to latency, leaving hover-only utilities (`Zap`, `QrCode`, `Pencil`, `RefreshCw`) to their left.
- Test every UI change in both Dark and Light themes at `1000×680` and verify all selectors in `scripts/verify-audit-fixes.mjs`.

### Don't
- Don't replace the bottom Dock with an app-wide left sidebar or marketing top navbar.
- Don't wrap list rows in shadowed SaaS cards or add glowing neon gradients.
- Don't hardcode hex colors, `rgba()` literals, or arbitrary `z-index` values when a token in `tokens.css` exists.
- Don't put duplicate unlabeled icon buttons next to each other in toolbars—visually group scoped actions or add concise labels.
- Don't change test-referenced class names (`.hz4-dock-nav-btn`, `.conn-pass`, `.node-pass`, etc.) or `aria-label` attributes without updating `scripts/verify-audit-fixes.mjs`.

---

## 8. Responsive & Accessibility Behavior

- **Minimum Viewport**: `1000×680` desktop window. Toolbars use clean `flex-wrap` and `min-width: 0` truncation (`text-overflow: ellipsis`) so long node names, domains, or IPs never push row controls off-screen.
- **System Preferences**:
  - `MotionConfig reducedMotion="user"` and CSS `@media (prefers-reduced-motion: reduce)` disable continuous pulse/flow animations.
  - `@media (prefers-reduced-transparency: reduce)` strips `backdrop-filter` and switches `--chrome-bg` / `--chrome-bg-strong` to solid `#141820` / `#ffffff`.
  - `@media (prefers-contrast: more)` boosts `--hairline`, `--chrome-border`, and `--text-muted` contrast.
- **Keyboard First**: `⌘K` opens Spotlight, `⌘J` toggles the Dock RegionPanel, `⌘1–6` switches pages, `Escape` closes only the topmost active popover/drawer/tray.

---

## 9. Agent Prompt Guide

### Quick Token Cheat-Sheet
- Canvas: `--bg` (`#0a0c10` dark / `#f6f5f1` light) · Raised: `--bg-raised` · Divider: `--hairline` / `--hairline-subtle`
- Text: `--text`, `--text-soft`, `--text-muted` · Brand Gold: `--accent` · Live Green: `--ok` · Warn: `--warn` · Danger: `--danger`
- Floating Chrome: `--chrome-bg` + `--chrome-border` + `--chrome-shadow`

### Prompt Template for New UI Work
> "Follow `DESIGN.md` and `src/styles/tokens.css` (Vela Pure v2). Build `<feature>` using Architectural Zero-Card Materiality (`1px solid var(--hairline-subtle)` separators, `--shadow-card: none`), native system sans + `tabular-nums` monospace for metrics/IPs, `--ok` strictly for live connection/low-latency states, and `--accent` strictly for brand/pinned emphasis. Preserve bottom Dock clearance (`>= 84px`), support both Dark (`#0a0c10`) and Warm Alabaster Light (`#f6f5f1`) themes, and ensure no existing `aria-label` or `scripts/verify-audit-fixes.mjs` selector is broken."
