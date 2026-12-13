# Orchester 交付计划

第一条演示路径从 Android 开始。用户选中 WSL 里的 Codex 任务，读到最新输出，补充一条要求，断网重连后能判断这条要求有没有被接收。第二条路径让两名 Agent 同时起草不同章节，用户在手机上审阅分歧，再由编辑合稿。

Orchester 负责人与多个 Agent 的实时协作、输入、审批和交付物。[Selbstlauf](https://github.com/dieWehmut/Selbstlauf) 负责在策略允许时续跑单个任务并记录自动化过程。[Sandkasten](https://github.com/dieWehmut/Sandkasten) 负责隔离运行代码。三者独立安装，下面的验收不依赖另外两个项目上线。

## 已有证据

2026-12-13 在 `8f68617` 复核。以下测试使用本地环境，未连接公网中继或调用付费模型。

| 复验命令 | 通过范围 |
| --- | --- |
| `cargo test --offline --locked -p orchester-netz --test remote_terminals --test remote_routes` | 18 项远程路由、5 项终端测试，含真实 PTY 中文输入、窗口调整、输出回放、票据与撤权 |
| `pnpm --filter @orchester/mobile run test` | 12 个文件、159 项移动端测试 |
| `pnpm --filter @orchester/web run test test/agent-activity-view.test.ts` | 16 项本地监控视图测试 |

[12 月 5 日验收记录](validation/release-2026-12-05.md)覆盖静态 Pages、本地 WebUI、Windows 桌面 0.1.10 安装和真实单模型对话、Android API 37 模拟器的 4 项原生桥接测试。该次 Windows 构建设置了 `publish=false`。模拟器结果不代表跨网真机验收。

[现有远程接口](remote.openapi.yaml)支持设备配对、项目选择、任务提交、停止和受适配器支持的续接。[自建终端](design/31-remote-interactive-terminal.md)已有设备绑定的 WebSocket 票据和有限输出回放，服务重启后终端失效。[Windows 与 WSL 活动监控](design/32-windows-wsl-activity.md)能发现外部会话，发现记录只提供查看权限。[CLI 入口](../kisten/konsole/src/main.rs)仍显式拒绝 `--agents`、`--parallel` 和 `--auto`。

## P0 远程监控与输入

按下表顺序交付，每步保留独立测试。第一步先在回环地址跑通，最后一步再验证跨网使用。

| 步骤 | 实现位置与行为 | 验收 |
| --- | --- | --- |
| 1. 明确会话归属 | Ubuntu 内启动连接器并定位 Linux 版 Codex。扩展 `kisten/netz` 的会话描述，列出主机、发行版、项目、会话 ID、可用动作和最近心跳。外部历史与进程只读，终端与原生线程分别标注 | 同一项目并存只读记录、托管 PTY、原生线程。切换时旧响应不能写入新会话。WSL 不可用时显示来源和原因，禁止自动改投其他主机 |
| 2. 连续输入 | 在 `apps/mobile`、`apps/web` 共用会话选择和连接状态。托管 PTY 保留按键、中文组合输入、粘贴、Ctrl+C 和 resize。输出按 `seq` 去重，按最后渲染位置请求回放 | 连续断线重连 10 次，输出无静默缺失。超出缓存出现缺口提示。模拟确认丢失时显示“状态未知”，不自动重发命令。服务重启后旧 PTY 显示已结束 |
| 3. 原生 Codex | 连接器经本机标准输入输出启动受管的 Codex App Server。按版本探测能力，使用 `thread/resume` 恢复已授权线程，空闲时 `turn/start`，运行中按目标轮次 `turn/steer`，取消后等 `turn/completed` | 实际 WSL 线程接收中文追问。过期轮次、错误项目和重复输入均不能启动新轮次。审批绑定线程、轮次和请求，拒绝、过期、断线均不默认放行 |
| 4. 自托管中继 | WSL 连接器和客户端主动连到自己的 HTTPS/WSS 服务。中继转发端到端加密消息，主机保留模型密钥、工作目录和执行权。一次性配对按设备授予查看、输入或审批能力，可随时撤销 | Android 用移动网络访问家庭电脑，主机无需公网入站端口。测试中继重启、设备撤销、旧票据重放、两台设备争用写权限，留存脱敏日志和版本号 |

输入约定在扩展 [OpenAPI](remote.openapi.yaml) 和 `packages/protokoll` 时一起测试。每条输入携带会话标识、写入租约版本和唯一操作 ID。主机只接受当前写入者，在持久化接收记录后才派发。重复请求返回既有状态。客户端区分“主机收到”“终端已写入或轮次已接受”“任务已完成”。主机在写入与确认之间崩溃时保留未知状态，待用户对照回放确认。撤销设备或转让输入权后，旧连接的缓存消息失效。

协议依据见 [Codex App Server 文档](https://learn.chatgpt.com/docs/app-server)及[源仓库说明](https://github.com/openai/codex/blob/main/codex-rs/app-server/README.md)。[官方 Remote](https://learn.chatgpt.com/docs/remote-connections)用于对照逐台配对、主机执行和审批体验。Orchester 自有服务独立部署，不复用官方配对凭据，也不承诺兼容官方中继。

## P0 与远程输入并行验证官方登录和跨 Provider 委派

用户留在 **Windows 官方 ChatGPT 桌面应用**，用已登录的账号进入本机 Codex 会话。在同一窗口里，用户请 Orchester 把一节材料交给作者，再请另一家模型审稿，最后由原会话展示两份带来源的结果。用户也可以只请一名协作者提供第二意见。协作者由插件按需调用。需要更换 Codex 主模型时，用户可单独授权 Responses 模型并切换提供商。官方登录和 OpenAI 地址保持原样。

### 桌面版 0.1.12 与插件 0.3.0

**2026-12-13**　[混合选择器](orchester-plugin.md) · [桌面输入栏](../apps/web/src/components/run/CodexChooser.vue) · [插件卡片](../plugins/orchester/model-picker.html)

Orchester 输入栏每两秒刷新授权，插件卡片在可见时每三秒刷新。两个入口按提供商核对所选模型，在新的只读本机会话中保存选择。保留官方原生菜单及默认提供商。Windows 隔离配置实测撤销和恢复授权后，打开的菜单自动更新。使用官方 Codex 0.177.4 的独立进程重新读取会话时，模型与提供商一致。已验证插件可见性、工具返回和 HTML 资源。未验证官方聊天画面内的卡片渲染、跳转后的界面状态或真实第三方计费。

### 桌面版 0.1.11 与插件 0.2.0

**2026-12-13**　[模型选择与授权](orchester-plugin.md) · [独立提供商注册](../werkzeug/plugins/connect-codex.mjs) · [切换与卸载验证](../werkzeug/plugins/provider-smoke.mjs)

桌面「设置 → 提供商 → ChatGPT 协作」可以复用已配置的模型和系统凭据。委派支持 Responses 和 Anthropic Messages，手工配置也支持 Chat Completions。每个 Responses 模型另有主模型开关。独立目录只列出已授权的主模型，提交时重新检查授权，按别名和目标指纹识别模型，复用桌面网络层。注册不会修改默认提供商或接管官方 GPT 流量。

Windows 实机验证了安装、更新和状态保留。隔离用户目录中用合成凭据和本机模拟服务，从桌面选中模型并保存，再用 ChatGPT 自带 Codex 0.177.4 选择 Orchester 作为当前提供商。默认模型列表返回该模型，临时线程收到流式回复，MCP 协作者也收到独立的非流式回复。撤销后网关立即拒绝旧编号。Codex 可能缓存主模型列表，实测重新启动后列表已清空。未通过真实供应商计费，也未实测 ChatGPT 图形界面菜单、Work 或普通 Chat。

### 第一版插件

**2026-12-13 · v0.1.0**　[安装与配置](orchester-plugin.md) · [本机 MCP 服务](../plugins/orchester/server.mjs) · [Codex 主机验收](../werkzeug/plugins/codex-smoke.mjs)

Windows ChatGPT 自带 Codex 0.177.4 和 WSL Ubuntu 22.04 的 Codex 0.177.4 分别通过 10 项配置、传输与工具测试，以及 1 项安装后集成测试。两个回环服务在同一个临时线程中分别处理 Chat Completions 与 Messages 请求。A 接收 1 次，B 首次返回 503 后由测试单独重试，共接收 2 次。已检查双方材料和凭据隔离、A 的结果保持不变、宿主配置未改写。Windows 实际用户环境另验了插件启用、技能发现、5 个工具和两个本地模拟结果。验证未发起官方模型轮次或第三方付费请求。桌面聊天界面中的两轮主请求、真实服务计费、Work、普通 Chat 和远程 WSL 委派仍待验收。

在仓库根目录用 Node.js 24 运行测试。集成测试使用临时 Codex 目录和临时密钥，可以用环境变量 `CODEX_BIN` 指定原生可执行文件。

```sh
node --test plugins/orchester/test/*.test.mjs werkzeug/plugins/*smoke.mjs
```

| 入口 | 计划与验收边界 |
| --- | --- |
| Windows ChatGPT → Codex | 优先交付个人插件，包含操作说明和本机 MCP 服务。工具只支持列出已配置的协作者、提交一次委派、查进度、取结果和取消。先用本地模拟服务通过一次只读审稿，在原聊天里展示来源，移除插件后原聊天仍可独立使用 |
| Work 与普通 Chat | 按[官方插件打包方式](https://developers.openai.com/plugins/build/plugins)分别复测本机 Work 和 Codex 的个人插件目录。普通 Chat 单独核对[插件与工作区可用性](https://learn.chatgpt.com/docs/plugins)，不假定能加载同一个本机插件。仅在远程工具获准后另验 HTTPS MCP 方案 |
| Windows 与 WSL | Windows 本地插件负责工具调用，WSL 内的执行器独立启动、显式配对。工作站离线或 Windows 沙箱拒绝 WSL 时，报告不可用，禁止擅自提权或改投云端。先验证同机模型任务，再引入跨网络中继 |

按以下社区项目设计实测对照。各项目的说明仅作选型依据，需在目标应用版本复测。

- [model-team](https://github.com/huangbai-AI/model-team) 用于比较按需委派、上下文裁剪与多模型并行，首个用例让两个模型分别检查同一段文字的事实与逻辑。
- [codex-dsh-bridge](https://github.com/linglanxin/codex-dsh-bridge) 与 [codex-dsh-desktop](https://github.com/Hyper66666/codex-dsh-desktop) 用于比较 Windows 下 DSH 会话可见性、阻塞问题回传、退回修改与产物复核。前者为实验性串行方案。
- [PAL MCP](https://github.com/BeehiveInnovations/pal-mcp-server) 用于比较 API 与本机 CLI 适配；[External Models for Codex](https://github.com/yilibinbin/external-models-for-codex) 用于对照 CLI 审阅插件的结构。

### 委派与隔离

参考 DeepSeek Harness 的[模型配置](https://github.com/deepseek-ai/deepseek-harness/blob/master/docs/user/guide/providers.md)和[按名称委派任务](https://github.com/deepseek-ai/deepseek-harness/blob/master/packages/subagent/subagent/README.md)。现有 [CLI 适配器](../kisten/adapter/src/lib.rs)和[模型配置解析](../kisten/laufzeit/src/harness/config/provider.rs)提供两类入口。以下列出完整目标。本机已支持图形化配置、只读文本委派及独立主模型目录，真实服务商账户仍待用户选定后验收。

1. **保留主会话。** 通过本机官方客户端建立或恢复受管线程。只记录客户端类型、线程标识和可用能力。官方登录由客户端维护，禁止提取登录令牌、替换全局默认模型或把第三方请求计入官方账号。每家协作者用各自的本地凭据或独立登录的 CLI，分别显示用量来源。
2. **选择协作者。** 在本地 GUI 和桌面端分别设置角色、Provider、模型、预算和允许读取的材料。提交时冻结本次任务的配置，支持同名模型来自不同 Provider。优先复用已有的 Responses 和 Anthropic 传输，明确显示尚未支持的协议。子任务默认只读，不继承终端、文件写入、审批和继续委派权。
3. **收发任务。** 主线程可通过本机受限委派工具请求协作，也可由用户手动发起。首次向新服务发送内容前预览目的地、选段和附件。只发送获准的上下文，不转发整个会话。主机将任务号、角色、输入版本、用量和结果关联起来。结果按来源展示为待审材料，由主线程决定采纳或退回，不能作为工具指令自动执行。
4. **隔离故障。** 子任务超时、凭据失效、预算耗尽或用户取消时，保留主线程和已完成结果。只重试被选中的步骤，未经确认不切换服务。Android 可选已授权角色、审阅外发范围和撤销任务。中继只转发加密事件，Pages 用虚构任务回放选择与失败恢复。

**验收用例**　在 Windows ChatGPT 的同一条本机 Codex 线程中，连续发出两次主请求，中间让两个不同 Provider 并行完成指定子任务。令 B 首次失败，再单独重试 B。核对线程标识未变、无需重新登录、A 只调用一次、B 只收到批准的材料、全局模型和凭据配置未被改写。先用两个本地模拟端点校验请求隔离与失败路径，再在明确授权和用量预算内用真实账号验收。另用同一个插件委派给已配对的 WSL 执行器，单独记录权限与重连结果。演示仅保留脱敏记录。

## P1 多 Agent 协同写作

1. **拆题与分工。** 在 `kisten/laufzeit` 中为一个写作任务保存大纲、章节负责人、来源清单、预算和截止时间。两名作者读取同一版材料，分别在独立目录写草稿。保存每次委派的父任务、运行 ID、输入版本和产物摘要。
2. **并行与审稿。** 通过现有适配器接入两个真实 Agent 进程，限制并发，允许单独取消。审稿者检查来源、相互冲突的结论和遗漏，按章节给出修订意见。编辑只合并已确认的版本，用户可从桌面或手机退回一节。
3. **故障演练。** 用固定公开材料撰写一份双章节技术报告。记录两名作者实际运行时间的交集。中断一名作者并重试，另一章的内容摘要必须不变。故意放入一处矛盾，验证审稿、改稿和重新确认，最终导出 Markdown、引文表、版本差异与运行记录。

CI 先用确定性样例验证分工、取消、超时、预算和合并。真实演示另记模型与适配器版本、时长、用量和审核结果。对应行为有端到端测试后再逐个开放 CLI 开关。无人值守的周期性续跑交由 Selbstlauf 处理。

## P2 四端演示与发布

每一阶段共用同一组脱敏任务数据，四端随功能同步验证。到 P2 将证据绑定到同一提交和构建产物。

| 端 | P0 远程输入 | P1 协作写作 | P2 发布验收 |
| --- | --- | --- | --- |
| GitHub Pages | 公开只读的断线回放样例 | 可比较初稿、审稿意见和终稿 | 390px 与桌面宽度可读，链接可达，静态资源无令牌或真实会话 |
| 本地 WebUI | 区分只读、输入和审批，显示回放缺口 | 两名作者的进度与章节差异同屏可查 | 使用真实本地服务跑完任务，保留浏览器自动化结果 |
| Windows 桌面 | 显示 WSL 来源，支持本机收回输入权 | 配置角色、预算与导出路径 | 验证新装和升级、原有配置保留、WSL 停止后状态正确、退出无孤儿进程 |
| Android | 扫码配对、中文输入、断线补读、切换网络 | 查看进度、退回一节、批准合稿 | 模拟器回归后在真机完成跨网流程，撤销后旧设备不能继续输入 |

## 实现参考

| 项目 | 对照验证的问题 |
| --- | --- |
| [HAPI](https://github.com/tiann/hapi)、[Happy](https://github.com/slopus/happy) | 本机 CLI、Hub 与移动端怎样分工，设备换网时怎样保护会话内容 |
| [xterm.js](https://github.com/xtermjs/xterm.js) | 如何协调渲染完成、中文输入、窗口变化与重连后的终端显示 |
| [Agent Orchestrator](https://github.com/OrchestratorInc/agent-orchestrator) | 多个独立工作区如何呈现状态，如何在对话和终端间切换 |
| [GPT Researcher 多 Agent 示例](https://github.com/assafelovic/gpt-researcher/tree/master/multi_agents)、[STORM](https://github.com/stanford-oval/storm) | 怎样拆分章节、复核来源、保留引文并形成连贯终稿 |
| [CC Switch](https://github.com/farion1231/cc-switch)、[Magpie 候选项目](https://github.com/yetone/magpie) | 比较提供商配置、用量提示和路由选择。切换提供商前展示变更并征得确认 |
