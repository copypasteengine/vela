# PinRoute 深度复审（2026-11-02）

修复状态：下述 A01–A11 已在后续修复中处理。最新测试结果、真实集成验证及平台边界见 [修复与验证报告](2026-11-02-audit-fixes-validation.md)。本文件保留审查时的缺陷说明和失败证据。

审查基线：`b64204c67b7386f9d9c50fb167dce6e26d0adee1`。本轮发现 **11 项问题：6 项有隔离测试复现，5 项有明确的代码路径证据但尚未完成端到端复现**。原有测试全部通过并不能排除这些问题。

审查阶段仅增加报告和证据文件，当时未修改业务代码。P1 表示应优先处理的数据恢复、系统网络或路由正确性问题；P2 表示特定条件下的功能、并发或发布错误。未发现足以认定为 P0 的问题。

## 验证和覆盖范围

- `npm run build`：通过，含 TypeScript 检查和 Vite 构建。
- `cargo test -q --workspace --locked --offline -- --include-ignored`：**126 项通过**（应用 117、助手 5、runtime 4），包括需要已准备 Mihomo 的测试。见 [原有测试日志](audit-evidence/2026-11-02-baseline.txt)。
- 在 `/private/tmp/pinroute-audit-kulpjcxz` 的源码副本中，仅追加测试模块，运行 `audit_additional`：**6 项均触发预期缺陷**。见 [复现补丁](audit-evidence/2026-11-02-regressions.patch) 和 [复现日志](audit-evidence/2026-11-02-regressions.txt)。这些失败测试未加入正常测试集。
- 覆盖 Rust 应用、特权助手、IPC/runtime、React 页面和 hooks、协议字段定义、配置持久化/备份/同步、订阅和规则转换、节点核验、内核生命周期、三平台网络接管代码，以及构建和发布脚本。静态样式、地图数据和资源配置按集成与引用关系检查。
- 实际执行环境为 macOS ARM64。Linux 回滚复现调用生产代码中的纯恢复规划函数，未操作真实 GNOME 设置；Windows/Linux 安装包、真实 TUN、登录自启、云端账户和浏览器交互未进行端到端验证。本报告也不包含依赖漏洞库扫描或地图数据逐点校对。
- 首次测试受沙箱限制，部分本地套接字和 macOS 文件协调用例失败；在允许这些测试能力的环境重跑后全部通过，不将环境限制计为产品缺陷。

| 编号 | 优先级 | 问题 | 证据 |
| --- | --- | --- | --- |
| A01 | P1 | 合法的大配置可导出，但无法恢复 | 隔离测试 |
| A02 | P1 | Linux 代理部分写入后，回滚漏恢复并可能删除备份 | 恢复规划函数测试 |
| A03 | P1 | 订阅重排令外部链式代理引用悄悄换绑 | 隔离测试 |
| A04 | P2 | 云端下载期间的本地修改可能漏报冲突 | 并发路径分析 |
| A05 | P2 | 完整恢复错误地校验即将丢弃的旧节点 | 调用链分析 |
| A06 | P2 | VLESS XHTTP 链接被静默解析为 TCP | 隔离测试 |
| A07 | P2 | Hysteria2 userpass 认证被截断 | 隔离测试 |
| A08 | P2 | 内核版本探测无超时，可阻塞启动和配置锁 | 隔离测试＋调用链分析 |
| A09 | P2 | 页面外规则变更后，已打开的规则列表不刷新 | React 依赖分析 |
| A10 | P2 | AppImage 自启项写入临时挂载路径 | 平台代码分析 |
| A11 | P2 | 发布标签可能与安装包构建提交不一致 | 工作流＋CLI 文档核对 |

## A01：导出和恢复的数量限制不一致

位置：[backup.rs](../src-tauri/src/backup.rs) 第 128、202、269 行；[app.rs](../src-tauri/src/app.rs) 第 816、859 行。

订阅导入只限制**每个订阅**不超过 2000 个节点；导出 `archive → encrypt` 只限制包体积，不限制节点总数。恢复 `decrypt → validate_archive` 却要求全部节点合计不超过 2000。两个分别包含 1000 和 1001 个节点的合法来源就能触发。

复现中，2001 个唯一节点成功生成加密备份，同一密码立即解密却返回“配置数量超过限制”。云同步使用相同归档路径；自动快照恢复也经过 `validate_archive`，因此同样受到总数上限影响。用户可能直到换机或恢复时才发现备份不可用。

建议统一所有入口的容量政策，并保证合法当前状态可以往返恢复。仅在导出端补拒绝校验能减少误导，但无法解决已经存在的大配置和历史备份。回归应覆盖多订阅累计节点数、规则数和订阅数边界。

## A02：Linux 部分写入无法按实际变更回滚

位置：[system_proxy/linux.rs](../src-tauri/src/system_proxy/linux.rs) 第 56、114、165、211 行。

`enable_proxy` 依次修改模式、HTTP 开关、主机和端口。假设原设置为 PAC/auto、`old.proxy:8080`，写入 `mode=manual`、HTTP 开关和 `host=127.0.0.1` 成功，下一次端口写入失败。当前恢复逻辑要求主机和端口**同时**等于 PinRoute 才算本程序持有；此时端点既不算本程序持有，也不等于原值。

结果是 HTTP 主机不恢复，全局模式和开关也被跳过。`restore_owned_values` 只验证选中的恢复项，仍可能返回成功，随后 `apply` 删除备份。复现调用真实 `restore_plan`，确认回滚后模式仍为 `manual`，不是原来的 `auto`。这可能导致连接失败后整个桌面仍指向不可用代理。恢复过程自身中途失败后重试也有相同风险。

建议记录各键的成功写入及恢复进度，并在能够确认归属的前提下恢复部分端点；不能将混合状态当作恢复完成。逐个注入写入/恢复故障，检查再次启动仍能恢复，同时保留已有的“外部程序接管时不覆盖”测试。

## A03：订阅名称重新分配改变链式代理目标

位置：[nodes.rs](../src-tauri/src/nodes.rs) 第 96、103、153 行；[app.rs](../src-tauri/src/app.rs) 第 979 行。

同一订阅有两个原始名称均为 `Gateway` 的节点，服务器分别为 A、B。首次顺序为 A、B，本地名称变成 `Gateway`、`Gateway (2)`；手动节点的 `dialer-proxy: Gateway` 因而指向 A。订阅仅将顺序改为 B、A 后，名称重新分配，`Gateway` 变成 B。

稳定 ID 仍对应正确服务器，但只用于复用核验缓存，没有用于保留名称或迁移订阅外部引用。复现确认依赖校验仍然通过，而相同 `dialer-proxy` 字符串指向了另一个节点 ID。这会在后续核验/连接时使用不同的前置代理。连接中的更新还受运行配置校验约束，不能据此断言所有在线会话都会即时换路。

建议基于稳定 ID 保留已分配名称，或在同一事务中按旧 ID 到新名称映射重写所有外部依赖。单纯重新校验“名称存在”无法发现这种换绑。还应覆盖冲突名称消失导致后缀变化的情况。

## A04：同步的冲突判断使用下载前的本地哈希

位置：[sync.rs](../src-tauri/src/sync.rs) 第 836、882、897 行；[backup.rs](../src-tauri/src/backup.rs) 第 459、491、512 行。

可触发的执行顺序：

1. 本地与上次同步基线相同，云端已有另一台设备的新版本。
2. `sync_inner` 记录旧 `current_hash`，随后等待云端读取、密钥读取及解密。
3. 等待期间用户修改本地规则，或其它配置操作提交成功。
4. 同步继续用旧哈希判定“本地未变”，进入远端恢复预览。
5. `stage_restore_with_context` 此时才获取配置锁，并把**修改后的**本地状态设为预览基线。

因此用户应用预览时，`apply_restore` 的基线校验也会通过，本应被识别为分支冲突的修改被覆盖。这里**仍需要用户确认恢复**，不是后台自动覆盖；旧配置通常还可从快照找回。问题是并发修改没有进入冲突处理和双方版本保留流程。

建议在配置锁内重新核对最初参与决策的本地版本，并原子地创建对应预览；发现版本变化就重新判定或显示冲突。只在下载后重新算一次哈希、再无锁调用 staging，仍有更短的竞态窗口。需要通过可控的云端响应屏障进行端到端回归，本轮未连接真实云端复现。

## A05：完整恢复混入旧配置，旧故障阻止恢复

位置：[backup.rs](../src-tauri/src/backup.rs) 第 545 行；[app.rs](../src-tauri/src/app.rs) 第 183 行；[config.rs](../src-tauri/src/config.rs) 第 291 行。

恢复准备的是完整替换状态 `next`，但调用的 `validate_imported_nodes` 为“追加/更新节点”设计，会把当前状态里未匹配新 ID、名称或来源的节点一起加入校验。

例如当前多了一个 `Broken` 节点，引用的客户端证书后来被删除；待恢复备份只包含另一个有效节点 `Good`，根本没有 `Broken`。恢复仍把二者拼在一起，生成探测配置时读取 `Broken` 的缺失文件并失败，用户无法通过有效旧备份清除这项故障。即使来源已停用，该校验集合仍可能包含它。

建议将“验证完整候选状态”与“导入时合并当前节点”分开，让恢复只校验 `next`。回归应使用“当前存在无效额外节点、备份完全有效”的场景。本条由完整调用链确认，未运行 Tauri 恢复 UI。

## A06：未支持的传输参数被静默忽略

位置：[subscription.rs](../src-tauri/src/subscription.rs) 第 850、857、1114、1189 行。

输入：

```text
vless://bb584f40-c0fb-4f5f-ae37-785d8e180a6c@example.com:443?security=tls&type=xhttp&host=cdn.example&path=%2Fgateway&mode=packet-up#XHTTP
```

`apply_network` 没有 XHTTP 分支，兜底分支无操作，解析却成功；输出没有 `network`，也没有 `xhttp-opts`，从而按默认 TCP 连接。这类节点可能通过配置语法校验，但始终无法按原链接连接，容易被误判为远端线路故障。

复现明确断言：解析器可以拒绝不支持的传输，或完整保留传输含义，但不能成功返回 TCP。当前触发后者。建议完整映射 XHTTP 的必需字段，并对未知传输显式报错；同一路径还应补测 `headerType=http`，当前 URL 解析调用直接传入空 `header_type`。

## A07：Hysteria2 的 userpass 认证只保留用户名

位置：[subscription.rs](../src-tauri/src/subscription.rs) 第 866、877 行。

`hysteria2://alice:secret@example.com:443#HY2` 的完整认证应为 `alice:secret`。解析器仅读取 `url.username()`，忽略 `url.password()`，最终输出 `password: alice`。隔离测试确认这一差异，节点配置看似有效，但服务器认证必然与原链接不一致。

建议按 Hysteria2 URI 的完整认证语义组合并正确解码 userinfo；测试普通密码、`user:pass`、百分号编码冒号和特殊字符，避免二次解码或丢失分隔符。

## A08：版本探测无截止时间

位置：[core_manager.rs](../src-tauri/src/core_manager.rs) 第 113 行；[state.rs](../src-tauri/src/state.rs) 第 96 行；[app.rs](../src-tauri/src/app.rs) 第 689 行；[helper/src/main.rs](../helper/src/main.rs) 第 411 行。

版本探测使用同步 `Command::output()`，没有超时或输出体积上限。自定义内核/包装脚本若在 `-v` 时等待或挂住，启动阶段 `AppState::new` 无法完成；“重新检测”则持有 `config_apply` 等待，同样阻塞需要该锁的断开和配置操作。助手安装也有相同模式。

隔离测试使用只执行 `sleep 6` 的有限脚本，真实 `inspect_core` 调用阻塞了约 **6.26 秒**，没有提前终止；测试以 5 秒作为示例期望上界。该测试没有启动完整 UI，也没有留下无限等待子进程。无限等待影响来自生产代码无超时的调用链。

建议设置明确超时、输出大小上限并负责终止和回收子进程，将同步探测移出 UI/异步执行线程。仅包装 `spawn_blocking` 不能解决底层子进程永不退出。

## A09：规则列表缺少外部变化失效机制

位置：[RulesPage.tsx](../src/components/RulesPage.tsx) 第 145、175、184 行；[CommandBar.tsx](../src/components/CommandBar.tsx) 的页面导航按钮。

规则内容保存在独立的 `rulePage` 状态中。加载 effect 只依赖筛选条件；新的 `snapshot`、规则数量或来源更新不会触发重新加载。规则页内的编辑操作会手动刷新，但页面外完成的操作不会。

例如订阅刷新在网络等待期间，用户导航到规则页并加载旧规则；刷新随后完成，新快照更新规则计数，但列表仍保留旧条件、目标和暂停原因。只要不重新进入页面或改变筛选，陈旧内容就持续显示。相同数量的规则内容变更也会发生，所以仅监听 `ruleCount` 不够。

建议提供专门的规则配置版本/变更事件，使当前分页结果失效；避免使用每次快照都会增加的通用 `snapshot.revision` 导致高频全量请求。补充“延迟订阅响应＋导航＋返回相同数量新规则”的 UI 回归。本条未在真实 WebView 自动化执行。

## A10：AppImage 登录自启指向临时挂载目录

位置：[launch.rs](../src-tauri/src/launch.rs) 第 38、187、200 行；[release.yml](../.github/workflows/release.yml) 的 AppImage 打包步骤。

Linux 自启直接把 `std::env::current_exe()` 写入 `.desktop` 的 `Exec`。AppImage 运行时该路径位于临时挂载的 `/tmp/.mount_...` 下，进程退出后不再是稳定入口；下次登录无法从这个路径启动。启动时刷新自启路径仍然写入新的临时路径，不能解决问题。

建议对 AppImage 使用经过验证的 `APPIMAGE` 持久文件路径，普通安装使用当前可执行文件；用实际 AppImage 验证退出后 `Exec` 目标仍存在、能够重新启动。本轮基于平台行为与源码判断，未在 Linux 桌面实测。

## A11：发布标签未锁定构建提交

位置：[release.yml](../.github/workflows/release.yml) 第 219 行。

构建检出触发工作流的提交 A，发布时执行 `gh release create "$TAG"`，未传 `--target`。本机 `gh release create --help` 明确说明：不存在的标签默认创建于默认分支的最新状态。

如果构建期间 main 已前进到 B，则安装包来自 A，标签和自动生成的源码归档却指向 B。`cancel-in-progress: false` 只影响工作流执行，不阻止远端分支前进。手动从其它分支触发也可能发生类似不一致。

建议创建发布时显式传入 `--target "$GITHUB_SHA"`；已有标签的重跑应校验标签提交后再覆盖附件。本轮没有创建任何远端标签或发布。

## 复现证据使用方法

补丁只追加 `#[cfg(test)]` 测试模块。请应用到审查基线的隔离副本，准备项目要求的内核资源和前端 dist，然后运行：

```sh
cargo test --workspace --locked --offline audit_additional -- --nocapture
```

本轮使用已有资源和构建缓存：

```text
源码副本：/private/tmp/pinroute-audit-kulpjcxz
src-tauri/resources/bin -> /Users/xyl/proxy/target/debug/bin
dist -> /Users/xyl/proxy/dist
--target-dir /Users/xyl/proxy/target
```

当前基线的预期结果是 6 项失败，分别对应 A01、A02、A03、A06、A07、A08。失败说明正确行为断言被违反，不是业务代码已被修复。修复后应将相应测试完善并纳入正常测试集；其余 5 项还需补充对应的并发、UI 或平台集成回归。

## 修复顺序建议

先处理 A01–A03，避免备份不可恢复、网络设置残留和链式代理换绑；随后处理 A04–A05 的同步及恢复一致性，再完成协议导入、进程超时、页面刷新和发布/自启问题。前次审查文档中已经修复的问题未重复计入；例如带逗号的正则规则本轮用实际 Mihomo 验证可接受，未将其列为缺陷。
