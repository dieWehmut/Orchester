# 在 Windows ChatGPT 的 Codex 中使用 Orchester

适用版本为 Orchester 桌面版 0.1.12、插件 0.3.0。已在 Windows ChatGPT 自带的 Codex 0.177.4 上验证。只需在这台电脑安装并注册一次。以后在 Orchester 里管理共享模型，已有系统凭据可以直接复用。

## 选择已经配置的模型

打开 **Orchester → 设置 → 提供商 → ChatGPT 协作**。也可以从对话的「模型设置」进入。

1. 从「已配置的模型」中选一项，点「添加协作者」。核对模型、协议、服务商和目标地址。可以修改调用别名、角色、输出上限和超时。
2. 根据用途决定是否勾选 **同时在 Codex 的 Orchester 提供商中列为主模型**。勾选只会增加一个可选项，安装和保存都不会切换当前模型。保存授权。
3. **用所选模型新建对话**。保持 Orchester 运行，回到对话输入栏，点击模型旁的 **ChatGPT**。在「我的模型」和「官方 GPT」中选一项，点「在 ChatGPT 中新建对话」。列表打开时每两秒重新读取一次授权。修改、移除、重新添加后无需重启。
4. 如需保留 GPT 主会话，直接点名插件并说「请 Orchester 列出协作者、目标地址和密钥配置状态，暂时不发送材料」。不用切换提供商。模型列表中 `source: orchester` 表示来自桌面应用。系统凭据存在时 `keyConfigured` 为真，额度和访问权限在请求时由服务商决定。

### 从 ChatGPT 打开选择器

> 请用 Orchester 的 model_picker 显示我的模型和官方 GPT，等我自己选择。

支持 MCP Apps 的客户端可以显示选择卡片。卡片可见时每三秒刷新，可手动刷新。新建动作仅供界面点击，需按宿主提示确认。只显示文字时可在 Orchester 输入栏操作。首次安装或更新插件后，现有聊天如果仍使用旧工具集，请新建 Codex 对话加载新版插件。

桌面和卡片都使用同一个启动流程。打开时读取当前 Windows 账号的授权及 Codex 缓存中的可见 GPT 名称。确认后用系统安装的 Codex App Server 按提供商重新核对模型，创建全新的本机只读对话，工作目录为 Orchester 的 `workspaces/default`。一条固定的本地提示用于保存模型选择。不会自动发送消息或带入之前的对话。客户端通过 `codex://threads/<id>` 打开会话。首次发送前请核对显示的提供商与模型。若桌面未跳转，先查看最近对话中是否已有以 Orchester 开头的记录，避免重复创建。

**官方输入框右下角的原生菜单**仍由当前提供商提供。需要在那里使用自定义模型时，到 ChatGPT 设置中的「模型提供商」切换到 Orchester。该入口可能缓存旧目录。混合列表和热更新在 Orchester 输入栏及插件卡片中提供，不替换客户端的原生菜单。参见 [Codex 模型目录](https://github.com/openai/codex/blob/main/codex-rs/app-server/README.md#model-catalog-provider-requirements)和 [ChatGPT 插件界面](https://developers.openai.com/plugins/build/chatgpt-ui)。

| 用途 | 能选的模型 | 第三方服务会收到的内容 |
| --- | --- | --- |
| 插件协作者 | 桌面端已保存到系统凭据库的 Responses、Anthropic Messages 模型，也支持另行配置的 Chat Completions | 委派的任务、选定材料及模型请求参数。工具本身只返回文本和用量，不执行模型返回的命令 |
| Codex 主模型 | 单独勾选、支持 Responses 流式回复及 Codex 工具调用的模型 | 当前轮次发送的对话上下文、工作区内容、工具定义及工具结果。模型可按会话权限使用工具。建议先开一个只读的新会话 |

调用由对应服务商单独计费。主模型目录与官方 GPT 按提供商分开。此版本不修改 OpenAI 的服务地址，不读取或转发 ChatGPT 登录令牌。Orchester 通过独立的本机服务读取授权，按模型调用已有凭据，要求 `store: false`，服务商对数据的处理仍以其自身规则为准。主模型网关仅在桌面应用运行时工作。关闭主窗口会保留托盘进程，通过托盘退出后主模型服务停止。委派工具可以按需单独启动本机工作进程。

### 更新、撤销与排查

- 取消主模型勾选并保存，即可保留只读委派。点垃圾桶移除并保存可撤销该协作者两种权限。撤销后立即拒绝新的请求，已经发出的请求仍可能计费。更换模型、地址、协议或凭据引用后，须移除失效项再重新添加。
- **新模型没出现或已撤销的名字还在**　确认 Orchester 显示「本机模型目录已启动」。在 Orchester 的 ChatGPT 菜单或插件卡片中等待一次刷新。只在使用官方原生菜单且仍显示旧目录时，才需要重新打开 ChatGPT。请求时会重新核验授权。
- **列表为空**　确认在 Windows 端保存了模型和系统凭据。环境变量或直接写入的密钥不会出现在桌面授权列表。主模型还要单独勾选。手工配置只影响协作者。
- **找不到提供商入口**　先检查是在本机 Codex 模式，并确认应用版本和组织策略支持自定义提供商。安装版的提供商发现、模型列表、模型选择和对话通过 Codex App Server 验证。没有对所有账号的图形菜单、普通 Chat 或 Work 入口做出保证。可以先用协作者工具。
- **配置冲突**　两个窗口同时保存时请重开授权窗口核对。桌面和手工配置的同名别名会触发 `duplicate_alias`。遇到 `list_required` 或 `stale_selection` 时先重新列出协作者，再确认实际接收方。不会自动改投其他模型。
- **无法连接**　查看 Orchester 是否仍在托盘，系统代理是否允许 localhost 直连。协作者报 `desktop_unavailable` 时，检查当前用户安装路径下的 `Orchester\orchester-desktop.exe` 是否为 0.1.12 或更新版本。不要把本机目录暴露到公网。

## 首次安装或换电脑

先安装当前用户版 Orchester 桌面应用和 Node.js 24。打开 Windows ChatGPT 并进入本机 Codex 模式。在插件包的解压根目录或 Orchester 仓库根目录运行下方 PowerShell 命令。保留此目录，宿主会从这里加载[本地插件市场](https://developers.openai.com/plugins/build/plugins)。插件自身无需安装 npm 依赖。

```powershell
$env:CODEX_BIN = (Get-Process -Name Codex | Where-Object { $_.Path -match 'WindowsApps.+resources\\codex.exe' } | Select-Object -First 1).Path
if (!$env:CODEX_BIN) { throw '请先打开 ChatGPT 桌面应用的本机 Codex 对话。' }
& $env:CODEX_BIN plugin marketplace add .
& $env:CODEX_BIN plugin add orchester@orchester-local
node .\werkzeug\plugins\connect-codex.mjs
```

只需委派时可以省略最后一行。注册脚本通过 Codex 的配置接口添加 `model_providers.orchester`，不会改变默认提供商。重启 Orchester 和 ChatGPT 后再授权。升级时使用当前用户安装包覆盖安装，保留模型配置和系统凭据。无需复制密钥或在插件中填写服务商令牌。

`%USERPROFILE%\.orchester\chatgpt-models.json` 保存授权与版本号，`codex-gateway.json` 和 Codex 本地配置包含仅供本机配对使用的令牌，请勿分享。插件与桌面应用应在同一 Windows 用户下使用。独立 WSL 实例的模型和密钥不自动导入。

## 试用只读协作

两个配置文件 `chatgpt-models.json` 和 `providers.json` 都不存在时可以使用本地演示。保存过空授权后，插件会保留空列表。模拟角色只做本机演示，不向外部服务发送请求。

> 用 Orchester 列出协作者。若都是本地模拟，请把「计划写 3 章，目前只列了 2 章」交给 mock-author 做摘录，同时交给 mock-reviewer 检查数字。分别展示来源、任务号和结果。

使用真实模型时，将下面的别名换成保存的别名。

> 用 Orchester 请 reviewer 检查「这份报告一共 3 章，目录列了 4 章」的逻辑。只发送这句，版本为 draft-1。先列出目标、任务、选段和用量上限，等我确认后再提交。

插件为 `delegate` 请求工具审批，实际弹窗受宿主的权限设置影响。直接调用服务会立即按配置发送。输入版本和任务号留在本机。每个插件进程最多同时处理 4 个请求，保留最近 64 条任务，重启后任务号失效。失败后可以只指定一项重试。请将外部模型的答复视为待审材料。

## 可选的手工协作者配置

通过桌面应用授权时无需这一步。可把 `plugins\orchester\providers.example.json` 中需要的条目合并到 `%USERPROFILE%\.orchester\providers.json`。用 `ORCHESTER_CONFIG` 可以改用其他本机绝对路径。配置文件只保存环境变量名。修改后完全退出并重新打开 ChatGPT。

下面的例子使用 [OpenAI Responses 协议](https://developers.openai.com/api/reference/resources/responses/methods/create)。请替换示例地址和模型。手工委派使用非流式文本请求。

```json
{
  "collaborators": {
    "reviewer": {
      "role": "审阅",
      "provider": "My Provider",
      "model": "my-model",
      "protocol": "responses",
      "endpoint": "https://api.example.com/v1/responses",
      "apiKeyEnv": "ORCHESTER_SLOT1_KEY",
      "maxTokens": 2048,
      "timeoutMs": 60000
    }
  }
}
```

- 协议支持 `responses`、`openai` 和 `anthropic`，分别对应 Responses、Chat Completions 和 Anthropic Messages。填写完整 HTTPS 接口地址。本机测试可用指定端口的 HTTP 回环地址。手工配置拒绝重定向、内网解析和 URL 查询参数。
- 使用独立的用户环境变量。支持 `ORCHESTER_DEEPSEEK_KEY`、`ORCHESTER_ANTHROPIC_KEY`、`ORCHESTER_GEMINI_KEY`、`ORCHESTER_KIMI_KEY`、`ORCHESTER_OPENAI_KEY`、`ORCHESTER_SLOT1_KEY` 至 `ORCHESTER_SLOT4_KEY`。同一变量不可跨来源使用。不要在聊天、命令历史或仓库中填写密钥。
- 每种配置最多 32 个别名。每次调用默认上限为 2048 个输出令牌、60 秒，可设为 1–8192 个令牌、100–120000 毫秒。费用由服务商计算。
- `missing_or_invalid_key` 表示没有可用的凭据。`provider_http_401` 等代码来自服务商。`unsafe_address` 表示目标地址未通过验证。

## 断开与卸载

先切回 OpenAI，按需在 Orchester 里撤销授权。使用与安装时相同的 `CODEX_BIN`，在解压根目录执行所需操作。第一行断开主模型，后两行移除协作者插件及其本地市场。最后重启两款应用。

```powershell
node .\werkzeug\plugins\connect-codex.mjs --remove
& $env:CODEX_BIN plugin remove orchester@orchester-local
& $env:CODEX_BIN plugin marketplace remove orchester-local
```
