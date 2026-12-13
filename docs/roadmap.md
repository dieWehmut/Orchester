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
