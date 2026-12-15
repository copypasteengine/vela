# Vela DESIGN.md

> **Vela Pure v2** · Architectural Zero-Card Materiality · Obsidian Graphite Dark & Warm Alabaster Light  
> Grounded in [src/styles/tokens.css](src/styles/tokens.css) and [design-system/vela/MASTER.md](design-system/vela/MASTER.md).

---

## 1. Visual Theme & Atmosphere

Vela is a cross-platform desktop proxy client (Tauri 2 + React 19 + Mihomo) built around real exit verification, region-first routing, and low-friction daily control in a minimum `1000×680` window.

- **Architectural Zero-Card Materiality**: Data-dense workbenches (`连接`, `节点`, `规则`, `订阅`, `设置`) reject nested, shadowed card boxes. Structure comes from whitespace, alignment, and crisp `1px` architectural hairlines (`--hairline`, `--hairline-subtle`).
- **Dual-Stage Contrast**:
  - **Overview (`概览`)**: Full-bleed vector world map stage with graticule lines, highlighted exit region, animated route arc, and frameless dual-horizon foreground (verified exit on the left, borderless live traffic telemetry on the right). Telemetry stacks four quiet rows: rates + curve/spectrum toggle, live attribution ticker (`process · host → exit`), bare chart, inline totals. The attribution line gets its own full-width row so the exit route is never truncated at `1000–1220px`. In Warm Alabaster Light the map is drawn as **warm-paper cartography** (`HorizonMapCanvas.tsx`: alabaster-stone land gradient, sepia graticule/coast strokes, warm charcoal labels and hub dots) so it belongs to the same sheet as the rest of the UI; Obsidian Graphite Dark keeps its original blue-slate palette. Emerald/gold route, beacon and preview semantics are identical in both themes.
  - **Workbenches (`连接 / 节点 / 规则 / 订阅 / 设置`)**: Quiet, high-contrast surfaces where tabular numbers, rule priorities, and diagnostic details remain legible without visual noise competing behind text.
- **Brand Identity**: Minimalist mirrored V sails on an Obsidian graphite squircle. The confirmed **Warm Gold / Champagne Sail** icon (2026-12-16) keeps the geometry and tile (`#22262F → #14171E → #0B0D12`, 896×896 body, 212 radius, transparent 64px safe margin) and warms only the metal: sails `#FFF7E4 → #F3D9A8 → #D8AA66` at 0% / 55% / 100%, rim `#FFEAC6` at 22% → 5%. Master source `assets/vela-icon.svg`; standalone `assets/vela-mark.svg` uses the same sail gradient; in-app `BrandMark` inherits `currentColor` (`--accent`); `assets/vela-tray.svg` stays a monochrome template. Review record lives in `design-system/vela/proposals/2026-12-16-warm-gold-app-icon/`.

---

## 2. Color Palette & Roles

All colors MUST be consumed via CSS tokens from [src/styles/tokens.css](src/styles/tokens.css). Never hardcode hex values or `rgba()` in page stylesheets.

### 2.1 Semantic Color Discipline

- **Luminous Emerald (`--ok`)** is strictly reserved for **live network state and verified positives**: connected indicator, active exit arc, low latency (`< 120 ms`), live-connection exit pills, healthy diagnostics, and success confirmations. It is **not** used for static route targets, closed-history records, quota meters, source identity icons, or configuration switches.
- **Champagne Gold (`--accent`)** carries **brand, deliberate selection and enabled configuration**: Vela mark, pinned/selected region accents, active region filter chips, enabled switches, traffic ranking bars, healthy subscription quota meters, and static emphasis tags (`最新` / `受保护`).
- **Neutral ink tiers** carry static information. Rule route targets are configuration, not health: proxy targets use a crisp ink pill (`--bg-active` + `--hairline-strong` + `--text`), direct targets a quieter outline (`--text-muted`), and only `reject` / `broken` use `--danger`. Closed connection history stays neutral too.
- **Quota meters** are usage data, not connectivity: normal fill uses the gold ramp, switching to `--warn` at high usage and `--danger` at critical usage (already computed by `source-traffic` tones). Warning and danger surfaces always consume `--warn*` / `--danger*` tokens, never hand-mixed amber or red literals.
- **RGB channel triplets** exist for alpha compositing only: `--accent-rgb` is Champagne Gold and `--ok-rgb` is Emerald. Do not reintroduce legacy aliases (`--acid*`, `--accent-primary*`, `--blue*`, `--orange`, `--red*`).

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
| Brand / Gold | `--accent` | `#e5c89b` | `#7a5214` | Brand mark, pinned/selected accents, enabled switches, ranking & quota bars, active region filters, static emphasis tags |
| Live / Success | `--ok` | `#5cd9a6` | `#0f6d4f` | Connected state, active exit arc, live exit pills, low latency (`< 120 ms`), healthy diagnostics, verified confirmations |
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
| Body / Row Title | `--fs-body` (`13.5px`) | `500–600` | `--track-body` (`0em`) | `--lead-body` (`1.48`) | Node names, connection hosts, setting labels |
| Compact Label | `--fs-sm` (`12.5px`) | `500` | `0em` | `1.35` | Segmented controls, toolbar buttons, badges |
| Metadata / Caption | `--fs-meta` (`11.5px`) | `400–500` | `--track-meta` (`0.015em`) | `1.35` | Secondary IP/ASN lines, timestamps, shortcut hints |

- **Four weights only**: `400` Regular, `500` Medium, `600` Semibold, `700` Bold. Never author intermediate optical weights such as `520`, `560`, `580` or `650` in CSS, canvas fonts or inline styles; non-Apple fallback fonts snap to discrete weights and flatten the hierarchy.
- **Five UI sizes via tokens**: `--fs-meta` (`11.5px`), `--fs-sm` (`12.5px`), `--fs-body` (`13.5px`), `--fs-sub` (`14.5px`) and `--fs-title` (`21px`). Consume them with `var(--fs-*)` instead of literal px values in UI rules. Only display-scale headlines/numerals (`16px+`, hero `clamp()`) may declare explicit sizes.
- **Canvas parity**: `HorizonMapCanvas.tsx` uses the same four weights and `11.5px` for every place/region label (`500` idle, `600` active/preview). The 30° graticule coordinates are the sole decorative canvas exception at `10.5px` low-opacity mono.

*Hard floor*: Necessary body/status copy must remain `>= 11.5px` (`--fs-meta`). No `10px` / `10.5px` / `11px` UI text — IP addresses, line names, rule runtime, byte totals, timestamps, Chinese type badges and region codes are functional copy, not fine print. Opacity dimming must never be applied to text that carries meaning (`opacity < 1` on whole rows/badges is forbidden for information); disabled states mute ink tiers and decorative affordances instead.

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
  - **Rules**: Priority-ordered `#01`, `#02` hairline rows with neutral type badge, pattern, neutral route-target pill, runtime caption and gold elastic switch. Paused rows (`.rule-pass.off`) never fade the whole row: pattern ink drops one tier to `--text-muted`, the state renders as a readable neutral `已停用` pill, drag/arrow affordances quiet down, while rule text and targets remain AA-legible.
- **Connections Toolbar (`.conn-filter-strip`)**: View tabs (`活跃连接 / 最近已结束 / 流量排行`) and the live-exit region ribbon share one horizontal strip; search + protocol filters + sort sit in the compact bar beneath it. At `1000×680` this keeps five complete live rows above the scroll fade (six at `1220×760`).
- **Diagnostics Ledger (`NetworkDiagnosticsCard`)**: Inside Settings, diagnostic results are hairline-separated rows (`--hairline-subtle` top/bottom rules and row separators), not rounded alert cards. Healthy rows keep transparent surfaces with an emerald glyph and `--text-soft` copy; only real `warning` / `error` rows earn a low-alpha tint plus an inset `2px` `--warn` / `--danger` signal bar. The healthy “all clear” row carries the same confirmation glyph as verified results.
- **Metadata Ink Hierarchy**: In live ledgers, operational metadata (`node protocol · line · ASN · IP`, connection `process · protocol · IP`) uses `--text-soft` at `11.5px/400`; resolved-route captions, upload totals, timestamps and disabled-state captions use `--text-muted`; decorative separators, idle hints and drag affordances use `--text-faint`/opacity. Never lift helper copy to `--text` or drop actionable metadata back to `--text-faint`.
- **Elastic Switches**: Pill track (`--switch-track-off` / `--switch-track-on`) with crisp circular thumb and tactile `150ms` motion. Configuration switches use the **Champagne Gold** enabled palette (`--switch-track-on` gold tint + `--switch-thumb-on` warm champagne in Dark; deep bronze track + white thumb in Light); the Dock power control keeps its separate emerald `--power-*` live treatment.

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
  - `--radius-xl: 20px` (large console surfaces)
  - `--radius-pill: 999px` (segmented switches, status pills, chips, 4px meters)
  - Exceptions: true circles use `50%`; tiny signal bars/selection edges may use directional `2–5px` corners; the Dock island's morphing `23px` radius is animated from `CommandBar.tsx`. Every other corner consumes `var(--radius-*)`.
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
- **Pointer Targets**: Visual chrome may stay compact, but every pointer target must offer at least `24×24px` of hit area. `.switch` keeps a `34×20px` track while its invisible `::before` slop yields `44×32px`; `.hz0-terminal-caret` is visually `18×28px` with a `24×32px` pseudo target; segmented buttons have `min-height: 24px`; `.node-pass-ip-btn` is an `~25px`-tall target via `::before` while `.node-pass-telemetry` stays unclipped (`overflow: visible`; children own their ellipsis). Do not add ancestor `overflow: hidden` that would clip these hit regions. Inline IP copy remains an optional inline-target exception if a future layout clips it again.

---

## 9. Agent Prompt Guide

### Quick Token Cheat-Sheet
- Canvas: `--bg` (`#0a0c10` dark / `#f6f5f1` light) · Raised: `--bg-raised` · Divider: `--hairline` / `--hairline-subtle`
- Text: `--text`, `--text-soft`, `--text-muted` · Brand Gold: `--accent` (+ `--accent-rgb`) · Live Emerald: `--ok` (+ `--ok-rgb`) · Warn: `--warn` · Danger: `--danger`. Enabled switches and quota meters are gold; static tags/targets are neutral ink; emerald means live/verified.
- Type: four weights `400 / 500 / 600 / 700`; UI sizes `--fs-meta 11.5` / `--fs-sm 12.5` / `--fs-body 13.5` / `--fs-sub 14.5` / `--fs-title 21`. No sub-11.5px functional text; never fade meaningful copy with opacity.
- Radius: `--radius-xs/sm/control/md/radius/lg/xl/pill`; only circles, micro bar geometry and Dock morph radius are literal.
- Floating Chrome: `--chrome-bg` + `--chrome-border` + `--chrome-shadow`

### Prompt Template for New UI Work
> "Follow `DESIGN.md` and `src/styles/tokens.css` (Vela Pure v2). Build `<feature>` using Architectural Zero-Card Materiality (`1px solid var(--hairline-subtle)` separators, `--shadow-card: none`), native system sans + `tabular-nums` monospace for metrics/IPs, `--ok` strictly for live network health and verified positives, `--accent` for brand, selection and enabled configuration (switches, quota/ranking meters, active filters), and neutral ink for static tags/route targets. Use only weights `400/500/600/700` and `var(--fs-*)` tokens for all `10–15.5px` text (hard floor `11.5px`), never opacity-fade informative text, and consume `var(--radius-*)` for corners. Preserve bottom Dock clearance (`>= 84px`), support both Dark (`#0a0c10`) and Warm Alabaster Light (`#f6f5f1`) themes, and ensure no existing `aria-label` or `scripts/verify-audit-fixes.mjs` selector is broken."
