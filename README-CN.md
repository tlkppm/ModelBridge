## PrismGate

[English](./README.md)

PrismGate（原 ModelBridge）是面向 Grok Build（Cursor）的桌面模型网关。它在本机运行代理与管理服务，将 Grok Build IDE 与 Agents Window（Molten）连接到自定义模型 API 及本地多账号网关，提供原生代理循环适配、协议转换、多网关配额池聚合、官方模型定价核算与请求诊断能力。

本仓库是基于 [leookun/cursor-byok](https://github.com/leookun/cursor-byok) 独立维护的分支。原始实现及其贡献者的归属保留在上游项目。PrismGate 是本分支桌面应用的名称，不代表上游代码由本分支原创。

- 项目仓库：[tlkppm/ModelBridge](https://github.com/tlkppm/ModelBridge)
- 发行产物：[Releases](https://github.com/tlkppm/ModelBridge/releases)
- 构建执行记录：[GitHub Actions](https://github.com/tlkppm/ModelBridge/actions)
- 中国大陆交流频道：QQ 群 **Plus/Pro 分享群**，群号 `554549065`。
- 源码许可证：[MIT](./LICENSE)

## 本分支的范围

- 全面更名为 **PrismGate**，采用 Fabric Kit 重写桌面控制台界面，独立持久化模型配置文件，并独立维护版本与发行节奏。
- 同时适配 Grok Build IDE 与 Grok Build Agents Window（Molten），通过可逆本地 UI 补丁同步 Enterprise 套餐展示、独立窗口配额条、模型官方定价用量、关于页信息与检查更新联动（启用接管时自动备份原文件，关闭接管时一键还原）。
- 桌面导航聚焦数据概览（含实时供应商配额池与本月模型官方定价明细）、调用详细、Grok Build 模型与供应商连接管理、系统设置以及独立关于页面。
- 从桌面界面移除内置使用教学和插件管理页面，后端运行机制保持独立兼容。
- 自动更新使用本仓库发行地址与专属公钥完成签名验证。
- 保留上游的协议适配、模型服务接入和本地对话处理基础。

本分支与上游独立维护。发行版本、变更和反馈应以本仓库为准，不应将上游发行页面视为本分支的产物来源。PrismGate 与 Cursor、xAI 及其开发者没有关联，也未获得其认可。

## 核心能力

- 原生支持 Grok Build 代理循环（`RunInference`）与传统对话（`StreamUnifiedChat`）接管，适配 HTTP/1.1 + SSE 传输，完整保留用户的 Rules、Plugins、MCP 服务、Skills、Subagents、Commands 与 Hooks 配置。
- 支持可复用的供应商连接与自定义模型配置，兼容 OpenAI Responses API、OpenAI Chat Completions API 与 Anthropic Messages API，支持自定义请求头、模型备注与连通性测试。
- 自动识别并接入本机运行的 **Magpie** 与 **CPAMC（CLIProxyAPI）** 网关，内置主流供应商原生品牌 Logo，并支持通过本地缓存代理从线上（Lobe Icons / `models.dev`）自动补全缺失的供应商图标。
- 跨网关配额池自动合并同一供应商下的账号并去重，同时将 `5h`、`7d` 与 `Credits` 拆分为独立配额条精准核算，并在 PrismGate 控制台、Grok Build IDE、Glass 与 Agents Window 全端同步展示。
- 全动态同步上游官方模型定价目录（优先 `models.dev`，失败回退 LiteLLM，支持自定义兜底单价），自动核算每次调用与月度模型费用并同步至 Grok Build 的「套餐与用量」页面。
- 接管 Grok Build IDE、Glass 与 Agents Window 的「关于 Grok Build」弹窗与「检查更新」菜单，在关于页及复制信息中附带 PrismGate 版本、运行模式与网关信息，并在检查更新时联动检测 PrismGate 新版本。
- 支持 Git 提交信息生成、独立生图与识图、本地 TTS 语音、调用记录压缩、Token/缓存/延迟统计以及带签名校验的桌面端自动更新。

实际兼容性取决于 Grok Build / Cursor 版本、模型服务商、模型能力和请求协议。支持某种协议不代表所有服务商都会一致实现该协议的全部能力。

## 桌面发行

发行工作流配置了以下目标：

- Windows x86_64。
- Linux x86_64。
- macOS Apple Silicon，使用 aarch64 架构。
- macOS Intel，使用 x86_64 架构。

请以本仓库 [Releases 中实际存在的附件](https://github.com/tlkppm/ModelBridge/releases) 为准，确认哪些安装包或程序已经构建并发布。源码压缩包、版本标签或工作流文件本身都不等于已经生成可执行程序。

发行流水线先将各平台产物上传到草稿发行版，全部平台任务成功后才正式发布。构建进度和失败原因应查看 [Actions 执行记录](https://github.com/tlkppm/ModelBridge/actions)，不能仅凭标签存在判断构建已经运行。

自动更新签名用于通过本分支配置的公钥验证更新包。它与 Windows 可执行文件签名、Apple Developer 签名及 Apple 公证相互独立；存在更新签名不代表已完成操作系统代码签名或公证。

## 本地数据与外部服务

网关运行在你的设备上。运行时 API 凭据、独立模型配置、应用设置、官方定价缓存、图标缓存、可逆补丁备份和对话记录均保存在本机。

模型请求仍会将必要的对话上下文和工具结果发送给你配置的服务商。官方定价同步、线上图标补全与更新检查等可选能力会访问对应公开端点。使用本地网关不等于让远程模型离线运行。

模型服务的计费和隐私政策由对应服务商决定。开源应用不附带模型 API 额度，也不保证能够使用官方付费服务。不要将凭据、私钥、本地数据库或未脱敏的请求日志提交到公开仓库或反馈内容中。

## 开发说明

桌面前端采用 React、TypeScript、Tailwind CSS v4 和 Tauri 2。本地服务使用 Rust 实现，使用 SQLite 保存观测日志与系统设置，并将模型配置单独持久化在本地配置文件中。

前端与桌面命令定义在 [`apps/desktop/package.json`](./apps/desktop/package.json)。在该目录执行 `npm run check` 会运行前端类型检查、多语言静态校验和前端生产构建；`npm run tauri:build` 则使用当前平台的构建依赖编译原生桌面应用。

Rust 工作区定义在 [`Cargo.toml`](./Cargo.toml)。格式检查、lint 和测试任务见 [CI 工作流](./.github/workflows/ci.yml)。平台依赖、发行目标、签名输入和发布阶段见 [发行工作流](./.github/workflows/release.yml)。

前端构建成功不等于原生应用编译成功，某个平台编译成功也不能替代在该操作系统上的实际运行测试。

## 交流频道与贡献

面向中国大陆用户的社区交流频道为 QQ 群 **Plus/Pro 分享群**。欢迎交流 PrismGate 的模型接入、使用体验和版本反馈。

- 群号：`554549065`。
- 加入方式：在 QQ 中搜索群号，能否加入以群设置和审核结果为准。
- 技术反馈：请提供应用版本、操作系统、服务商协议、复现步骤和已脱敏的错误信息。

该群是社区交流频道，不代表 Cursor、xAI、OpenAI 或上游项目的官方支持。请勿在群消息或日志中公开 API Key、密码、登录验证码、会话凭据及私密对话内容。

代码变更和评审请提交到本分支的 [Pull Requests](https://github.com/tlkppm/ModelBridge/pulls)。

## 来源与许可证

PrismGate 派生自 leookun 及其贡献者开发的 [cursor-byok](https://github.com/leookun/cursor-byok)。原始版权声明与 MIT 许可证保留在 [`LICENSE`](./LICENSE) 中。

与 Semble 派生搜索实现有关的其他来源说明保留在 [`UPSTREAM.md`](./UPSTREAM.md) 中。
