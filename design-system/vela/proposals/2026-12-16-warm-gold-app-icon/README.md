# Vela App Icon · Warm Gold Proposal

> 状态：**已确认采用（2026-12-16）**。暖金 · 香槟帆已接入正式母版，所有平台图标已通过 `npm run icons:generate` 重新生成并通过 `npm run icons:verify`。本目录保留为设计评审与决策记录；下方对比图中的「提案」即现在的正式图标。

## 设计：Champagne Sail / 香槟帆

保留铂金版被认可的轮廓与体量——镜像双 V 帆、`1024` 画布、`64px` 透明安全边距、`896×896` 主体、`212` 圆角、透明像素镜像渲染。只调整金属的色温，让应用图标与 Vela Pure v2 的香槟金启用态、金色品牌标、金/铜金配额条以及暖色浅色地图形成同一套语言。

| 部件 | 铂金（现行） | 暖金（提案） |
| :--- | :--- | :--- |
| 帆面高光 | `#F7F9FC` → `#DCE3EE` → `#AEB9CA` | `#FFF7E4` → `#F3D9A8` → `#D8AA66` |
| 帆面气质 | 冷银、蓝灰暗部、工程理性 | 象牙高光、香槟中间调、古铜暗部 |
| 圆角描边 | `#FFFFFF` 18% → 4% | `#FFEAC6` 22% → 5% |
| 石墨底渐变 | `#22262F → #14171E → #0B0D12` | 不变 |
| 几何与镜像 | `M240 240L484 784V496Z` 双镜像 | 不变 |

高光值接近 Warm Alabaster Light，中间调贴近界面 `--accent #E5C89B`，暗部比界面金色更深一档，用来维持铂金版原有的「亮帆面 / 深石墨」明度对比。暗部没有继续压到深棕，保证 16–32px 时 V 仍能与石墨底分离。

## 文件

- `compare.png` — 1240×1700 评审板：大图、深色表面小尺寸、浅色表面小尺寸（128 / 64 / 48 / 32 / 24 / 16）。
- `compare@2x.png` — 2480×3400 Retina 版本。
- `index.html` — 自包含评审板源文件，可直接在浏览器打开。
- `vela-icon-warm-gold.svg` — 1024 矢量母版（与 `assets/vela-icon.svg` 仅相差上述渐变）。
- `assets/vela-icon-warm-gold-{1024,512,256,128,64,48,32,24,16}.png` — 用项目 Tauri CLI 管线渲染并做透明像素镜像的候选位图。
- `assets/vela-icon-platinum-*.png` — 用同一管线重新渲染的现行铂金对照件；1024 母版与 `src-tauri/icons/icon.png` 字节级一致。

## 观察记录

- **128px**：两版都清晰。暖金版更暖、更接近界面金色；铂金版更冷、更工具化。
- **64 / 48px**：暖金仍保留象牙→香槟的明暗过渡，没有糊成单色块。
- **32 / 24px**：古铜底部仍有足够轮廓，暖金看起来像一枚金色 V；铂金对比略更锐利。
- **16px**：两者都可辨，暖金略偏奶油色。若最终选用暖金，建议在真实 macOS Dock、Windows 任务栏和安装器图标上再做一次实机确认。

## 采用记录

1. ✅ `vela-icon-warm-gold.svg` 已写入 `assets/vela-icon.svg`；`assets/vela-mark.svg` 同步为同一帆面金色渐变，应用内 `BrandMark` 继续继承 `--accent`。
2. ✅ `npm run icons:generate` 已重新生成 `assets/vela-icon.png`、`assets/vela-icon-32.png` 与 `src-tauri/icons/*` 全部平台位图；`tray-template.png` 保持单色模板未变。
3. ✅ `npm run icons:verify`：`PASS: 70 images, approved master, mirrored pixels, monochrome tray, ICO and ICNS payloads.`
4. ✅ 正式主图与已确认候选 1024 PNG 字节级一致；`README.md`、`DESIGN.md`、`design-system/vela/MASTER.md` 已同步为最终配色与决策记录。
5. 已安装的旧 `.app` / 已发布安装包不会自动更新图标；它们随下一次正常打包发布获得新图标。
