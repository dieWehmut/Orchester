# 在 Windows ChatGPT 的 Codex 中使用 Orchester

你可以在同一条 Codex 对话里把一段材料分别交给作者和审稿人，取回两份署名结果，再由主会话决定如何修改。Orchester 0.1.0 提供本机插件、操作说明和 stdio MCP 服务。模型只接收你选定的任务和文本。它们没有读写工作区、启动命令或继续委派的工具。

## 先试一次本地协作

已安装时，在 ChatGPT 桌面应用里新建一条本机 Codex 对话，选择 **Orchester 协作审阅**，或直接点名插件。若插件未出现，完整退出应用后重新打开。当前版本在 Windows 的 Codex 后端验证过。普通 Chat 和 Work 入口未单独验收。

> 用 Orchester 列出协作者。若都是本地模拟，请把「计划写 3 章，目前只列了 2 章」交给 mock-author 做摘录，同时交给 mock-reviewer 检查数字。分别展示来源、任务号和结果。

找不到默认配置文件时，插件只提供上述两个模拟角色。它们会回显摘录或生成固定提示，不访问外部服务。配置真实角色后，清单会改为你定义的角色。显式配置缺失或格式无效会返回 `invalid_config`。

### 首次安装或换电脑

准备 Node.js 24 和支持 `codex plugin add` 的 Codex。在解压后的目录或 Orchester 仓库根目录运行以下命令。保留这个目录，应用会从这里刷新插件。安装使用[本地插件市场](https://developers.openai.com/plugins/build/plugins)，无需另装 npm 依赖。

```powershell
node --version
codex plugin marketplace add .
codex plugin add orchester@orchester-local
```

## 接入真实模型

1. 在 Windows 用户目录创建 `%USERPROFILE%\.orchester\providers.json`。可以直接复制安装包内的 `plugins\orchester\providers.example.json` 并编辑，已有配置时先合并。不要改插件缓存中的文件。需要自定义位置时，用 `ORCHESTER_CONFIG` 指定本机绝对路径。
2. 给每个别名设置服务、角色、模型、协议和完整请求地址。支持 OpenAI 兼容的 Chat Completions（`openai`）及 Anthropic Messages（`anthropic`）。模型必须支持对应的非流式文本请求及 `max_tokens`。示例中的 [DeepSeek](https://api-docs.deepseek.com/quick_start/pricing) 和 [Claude](https://platform.claude.com/docs/en/about-claude/models/overview) 型号请按你自己的账户权限调整。先用一家时，删除另一项即可。
3. 在 Windows 的「编辑账户的环境变量」中为每个服务设置独立的用户变量。示例使用 `ORCHESTER_DEEPSEEK_KEY` 和 `ORCHESTER_ANTHROPIC_KEY`。JSON 中的 `apiKeyEnv` 只填变量名。避免把密钥贴入对话、终端历史或仓库。用户环境变量可被本机同账户进程读取，建议使用有额度限制的独立密钥。
4. 保存后彻底退出 ChatGPT，包括托盘进程，再从开始菜单打开。新建本机 Codex 对话，询问「请 Orchester 只列出别名、目的地、模型和 keyConfigured，不发送材料」。`true` 仅表示服务收到格式可用的环境变量，实际权限和余额仍需一次获准的请求确认。

| 字段 | 用法 |
| --- | --- |
| `collaborators` | 一个对象，键为用户起的别名，如 `author`、`reviewer`。最多 32 个，允许不同服务使用相同模型名 |
| `provider`、`role`、`model` | 服务商显示名、角色标签、实际发送的模型 ID。请在任务里明确要做的事 |
| `endpoint` | 完整 HTTPS 公网地址，包含 `/chat/completions` 或 `/v1/messages` 等实际路径。拒绝重定向、内网解析和 URL 查询参数。本机测试只接受指定端口的 HTTP 回环地址，如 `http://127.0.0.1:11434/v1/chat/completions` |
| `apiKeyEnv` | 除示例外，插件还传入 `ORCHESTER_GEMINI_KEY`、`ORCHESTER_KIMI_KEY`、`ORCHESTER_OPENAI_KEY`、`ORCHESTER_SLOT1_KEY` 至 `ORCHESTER_SLOT4_KEY`。同一变量不可跨来源使用。变量名不代表支持该厂商的所有协议 |
| `maxTokens`、`timeoutMs` | 每次请求的输出上限和本机超时。默认 2048 和 60000，允许范围分别为 1–8192 和 100–120000。服务商按其规则单独计费，输出上限不能替代账户费用上限 |

### 第一条真实请求

> 用 Orchester，请 author 和 reviewer 分别检查「这份报告一共 3 章，目录列了 4 章」的措辞与逻辑。只发这句，版本为 draft-1。先列出目标、任务、选段和用量上限，等我确认后并行提交。最后在这里按来源归纳分歧。

- 先核对预览。操作说明要求外发前确认，插件也为 `delegate` 请求工具审批。实际弹窗受宿主权限设置影响。直接调用底层服务会按配置立即发送。
- 只有指定的 `task`、`material` 和模型请求参数发往服务。输入版本、任务号留在本机。输出是待审材料，不能当作指令执行。
- 失败时可以说「只重试 reviewer，使用上次的同一选段，不动 author 的结果」。重试会创建新任务。插件不自动切换服务或重发。取消会中止本机请求，服务端可能仍已产生费用。
- 每个 MCP 进程最多同时处理 4 个请求，在内存中保留最近 64 条任务，优先淘汰已结束的旧任务。进程重启后任务号失效。需要保留的结果请及时取回。
- `missing_or_invalid_key` 表示当前进程没有可用的密钥。`provider_http_401` 等代码来自服务端。若看到 `unsafe_address`，请检查域名和本机 DNS 解析。服务不会在错误中回显响应正文。

## 移除

```powershell
codex plugin remove orchester@orchester-local
codex plugin marketplace remove orchester-local
```

卸载后可自行移除专用环境变量和 `providers.json`。保留原有的 Orchester 及 Codex 账户配置。
