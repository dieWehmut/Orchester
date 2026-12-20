# Orchester 协作者插件

在当前 Codex 对话中委派只读子任务。选好默认协作者后，仍由你指定要交给它的任务和选段。Codex 主模型、当前对话和官方 GPT 菜单保持不变。

在 Windows 上直接切换当前对话的回答模型，请另见 [ChatGPT 原生模型菜单接入](https://github.com/dieWehmut/Orchester/tree/main/werkzeug/desktop/native-provider)。该入口使用本机 Codex 对话和 Orchester 桌面网关，独立于下方的 MCP 协作者插件。

## 安装

需要 Node.js，已在 Node 24 验证。在 ChatGPT 桌面端的插件管理页选择「添加插件市场」，来源填 `dieWehmut/Orchester`，Git 引用填 `main`。建议只取下面两条稀疏路径，每行一条。

```
.agents/plugins
plugins/orchester
```

在「Orchester 本地插件」市场安装 Orchester。已添加同名本地来源的设备保留原来源即可。命令行方式适合尚未添加该市场的机器。

```sh
codex plugin marketplace add dieWehmut/Orchester --ref main --sparse .agents/plugins --sparse plugins/orchester
codex plugin add orchester@orchester-local
```

也可以从 [GitHub Releases](https://github.com/dieWehmut/Orchester/releases/tag/plugin-v0.4.0) 下载并解压 marketplace 压缩包，指定包含 `.agents` 和 `plugins` 的目录作为本地插件市场。单插件 ZIP 供读取桌面插件清单的工具使用。

## 独立配置

无需安装 Orchester 桌面程序。将包内的 [providers.example.json](./providers.example.json) 复制到用户目录下的 `.orchester/providers.json`，仅保留需要的条目，按供应商提供的信息填写模型名和完整接口地址。也可用环境变量 `ORCHESTER_CONFIG` 指向其他本地绝对路径。显式指定的配置无效时，插件停止派发新任务，修复后可直接刷新。

| 协议 | 端点示例 | 鉴权 |
| --- | --- | --- |
| `responses` | `https://api.openai.com/v1/responses` | Bearer |
| `openai` | `https://api.deepseek.com/chat/completions` | Bearer |
| `anthropic` | `https://api.anthropic.com/v1/messages` | x-api-key |

`apiKeyEnv` 只填环境变量名称。由本机在启动 Codex 前提供相应变量的值。勿把密钥放进配置、聊天、日志或发布包。当前插件清单转交的变量为 `ORCHESTER_OPENAI_KEY`、`ORCHESTER_ANTHROPIC_KEY`、`ORCHESTER_DEEPSEEK_KEY`、`ORCHESTER_GEMINI_KEY`、`ORCHESTER_KIMI_KEY` 和 `ORCHESTER_SLOT1_KEY` 至 `ORCHESTER_SLOT4_KEY`。修改环境变量后须重启宿主。修改 JSON 配置则可直接刷新。

配置可含 1 至 32 个协作者。只接受 HTTPS 公网域名或显式端口的 HTTP 回环地址。每个目标分别设置 `role`、`provider`、`model`、`protocol`、`endpoint` 与 `apiKeyEnv`。可选 `maxTokens` 默认为 2048，`timeoutMs` 默认为 60000。不同站点需分别使用凭据变量。

## 在当前对话中使用

1. 对 Codex 说「打开 Orchester 协作者选择器」。面板可见时每 3 秒刷新。选择可用条目，点击「设为默认协作者」。选择只保存来源、别名、完整模型标识与版本到 `~/.orchester/collaborator.json`，同一用户的后续对话也能使用。用「清除默认」重置。查询、选择和清除都不会向供应商发送任务。
2. 明确指定任务及可发送的内容，例如「请默认协作者检查这段文字是否自洽，仅发送这句『报告分为三章，共四章。』」。插件只发送指定的指令和材料。模型无法自行读取文件、执行命令、回看其他消息或继续委派。调用真实供应商可能计费。
3. Codex 在当前对话中读取进度和结果，可单独取消或重试某一项。更换默认协作者不影响已提交的任务。任务状态保存在插件进程内。

已安装 Orchester 桌面程序时，插件也列出获准的桌面协作者，凭据仍由桌面程序管理。独立配置和桌面授权中的别名必须唯一。桌面程序卸载后遗留的授权不影响独立配置。访问被拒、配置损坏或原模型失效时不会自动改派。请刷新并核对接收方，必要时重新选择。未配置任何真实来源时，可通过 `list_collaborators` 显式使用本地模拟协作者进行演示。

## 工具接口

- `model_picker({})` 列出可选模型，`refresh_model_picker` 仅供面板刷新。`set_collaborator({model})` 需要原样使用条目中的完整 `model` 标识。`clear_collaborator({})` 清除本机偏好。
- `list_collaborators({})` 返回协作者、目标站点与当前选择。`delegate({task, material, alias?, inputVersion?})` 创建只读任务。只有存在有效默认协作者时才能省略别名。
- `get_progress({jobId})`、`get_result({jobId})`、`cancel({jobId})` 分别查询进度、读取结果和取消任务。

## 打包与测试

从仓库根目录执行。脚本按清单从当前提交打包，输出单插件、市场压缩包和 SHA-256 校验文件。验收使用隔离目录与回环接口。运行界面测试需要可用的 Playwright 和 Chromium，运行宿主测试可用 `CODEX_BIN` 指定原生 Codex 程序。

```sh
python3 werkzeug/plugins/package-desktop.py /tmp/orchester-plugins
node --test plugins/orchester/test/*.test.mjs werkzeug/plugins/codex-smoke.mjs
node --test plugins/orchester/test/widget-smoke.mjs
```
