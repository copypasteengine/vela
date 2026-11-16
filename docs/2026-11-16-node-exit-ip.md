# 节点列表展示出口 IP

按用户要求，在节点的地区信息下直接显示最近一次成功核验的出口 IP，并将归属地列标题调整为“真实归属地 / 出口 IP”。支持按出口 IP 搜索，IPv6 地址换行、允许选择文本，不以省略号隐藏地址。

数据来自现有 `node.geo.ip`，通过节点自身线路核验。没有添加持续轮询或额外探测。IP 提示展示成功核验时间，并说明点击核验可更新；重新核验中或存在最近核验错误时，已有结果标为“上次出口 IP”。未核验、核验中或未获取 IP 各自显示对应状态。原有错误与成功时间仍保留。

验证：`npm run build`、`git diff --check` 均通过。构建独立标识 `app.vela.node-ip.20261116` 的 Mac 原生 `.app`，通过真实 WKWebView、macOS Accessibility 和键盘操作，完成 IPv4、完整 IPv6、历史结果、未核验、IP 搜索、大小写不敏感 IPv6 搜索、1000×680 换行布局、深浅主题及路由不变共 9 项检查。没有使用浏览器模拟。

本轮节点及 IP 是隔离 UI 测试数据，不代表新增实际联网核验；未操作用户代理配置。证据目录 `/tmp/vela-node-ip-20261116/`，精简结果见 [原生验证结果](audit-evidence/2026-11-16-node-exit-ip.json)。Windows 原生排版待验。发布版本与工作流结果以 GitHub Releases 为准。

## 发布结果

已提交并推送 `c03103472f0a4106f47a0b6cc3b5c62f1d49927c`，自动发布 [v0.1.87](https://github.com/copypasteengine/vela/releases/tag/v0.1.87)。[工作流 43865347415](https://github.com/copypasteengine/vela/actions/runs/43865347415) 的三平台构建、Windows/Linux 原生交互与发布任务均成功，包含 Windows 助手安装重装卸载及 macOS 安装重装门禁。

已核对版本标签、三平台构建身份及校验值，Windows 安装包实际下载后的 SHA-256 与独立校验文件、汇总清单一致。发布后已恢复仓库为 PRIVATE。精简记录见 [发布核验](audit-evidence/2026-11-16-node-exit-ip-release.json)。Windows 桌面上的节点 IP 排版仍待实机验证。
