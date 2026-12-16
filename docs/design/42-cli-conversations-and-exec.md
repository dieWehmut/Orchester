# Orchester CLI

在终端运行 `orchester` 进入原生会话。输入 `/model` 选择模型、推理档位与供应商，按 `?` 查看快捷键。原生会话使用 Orchester 自己的供应商、权限策略和本地历史，启动与恢复都不会改写 Codex 的用户配置。

## 交互与恢复

```powershell
orchester -C . "先概述目录结构"
orchester --no-alt-screen
orchester agents
orchester resume
orchester resume --last
orchester resume "<session-id>" "继续检查边界情况"
orchester fork --last "换一种思路试试"
orchester sessions --json
```

- 直接带提示词启动会话会自动提交第一轮，完成后可以继续提问。使用 `--no-alt-screen` 可以保留主终端的滚动记录。
- `resume` 在终端中打开当前工作区的会话选择器。可以传入会话 ID 或完整标题。标题重复时请使用 ID。退出会话时会显示可复制的恢复命令。
- `fork` 选定来源后，发送第一条消息才会生成新会话 ID。输入 `/fork` 可以从当前会话分支，后续提问不会改动原会话。`sessions` 同时列出当前工作区的原生会话和已记录的适配器会话。
- 原生会话复用桌面端的历史数据库。后续请求读取最近的对话和已配对的工具记录，沿用运行时的 64 条记录上限。未完成任务仍由 `/resume` 的运行恢复入口处理。
- 在无交互终端中，直接传入提示词会执行一轮。无参数的管道仍支持原有逐行交互命令。

| 操作 | 快捷键或命令 |
| --- | --- |
| 提交、换行、运行时排队 | Enter、Ctrl+J 或 Alt+Enter、Tab |
| 查看历史与恢复草稿 | ↑ / ↓、Ctrl+P / Ctrl+N |
| 搜索历史、继续向前查找、载入草稿 | Ctrl+R，输入关键词，再按 Ctrl+R，Enter |
| 编辑最后一条消息 | 空输入框连续按两次 Esc |
| 跳到行首或行尾 | Ctrl+A / Ctrl+E |
| 跳过单词、剪切上一个词 | Ctrl+← / Ctrl+→、Ctrl+W |
| 从开头剪切到光标、剪切到行尾、粘回剪切内容 | Ctrl+U、Ctrl+K、Ctrl+Y |
| 插入 Git 工作区文件路径 | 输入 `@路径片段` 后按 Tab，或使用 `/mention` |
| 查看会话、清屏并保留上下文 | Ctrl+T 或 `/transcript`、Ctrl+L 或 `/clear` |
| 新建会话、查看 Git 变更、复制最后一条回复 | `/new`、`/diff`、`/copy` |
| 查看命令、模型、权限与状态 | `/`、`/model`、`/permissions`、`/status` |
| 中断当前轮次并留在会话 | 运行中按 Esc 或 Ctrl+C |
| 退出 | `/quit` 或空输入框按 Ctrl+D |

路径补全只插入文件名，不会自动附加文件内容。`/copy` 使用平台剪贴板工具。Linux 需要 `wl-copy` 或 `xclip`。

## 脚本

```powershell
orchester exec "说明当前代码结构"
"对照下面的日志定位原因" | orchester e -
git diff | orchester exec "总结这些改动" --json -o answer.txt
orchester exec resume --last "有哪些测试缺失？" --json
orchester exec fork --last "只考虑另一种解法" --json
orchester exec resume "<session-id>" "继续" --json
orchester exec --ephemeral --skip-git-repo-check -s read-only "给出建议"
orchester exec -p fast "使用命名模型配置"
orchester exec -m my-model -c model_reasoning_effort=high "检查错误处理"
```

- `exec` 和 `e` 默认检查 Git 工作区。在工作区外执行时使用 `--skip-git-repo-check`。省略提示词或传入 `-` 时读取标准输入。已有提示词时，管道内容追加在 `<stdin>` 块内。
- 纯文本模式将最终答复写入标准输出，进度写入标准错误。`--color auto|always|never` 控制进度着色。成功后 `-o` 或 `--output-last-message` 将最终答复写入指定文件。
- `--json` 每行输出一个事件。成功时包含 `thread.started`、`turn.started`、类型为 `agent_message` 的 `item.completed` 和 `turn.completed`。读取 `thread_id` 即可在同一工作区恢复会话。失败时检查退出码、`error` 与 `turn.failed`。工具事件使用 Orchester 的工具名和状态。
- `--ephemeral` 使用临时目录运行，正常退出后清理该轮本地记录。供应商自身的数据保留策略另行生效。
- `-s read-only` 和 `-s workspace-write` 调整本次原生工具的权限策略，保留更严格的只读设置。它们不提供操作系统级隔离。待审批的动作会停止非交互执行。请在交互界面检查审批状态。
- `-p` 选择已有模型配置，`-m` 指定模型。交互模式只接受已配置的模型。`-c` 可重复传入 `model`、`model_provider` 和 `model_reasoning_effort`，作用范围限于本次调用。

## 代码审查、补全和更新

```powershell
orchester review --uncommitted
orchester review --uncommitted --title "兼容性检查"
orchester review --base main "重点检查兼容性"
orchester exec review --commit HEAD --title "提交审查" --json -o review.txt
orchester completion powershell
orchester update --check
```

审查命令向已配置的模型提交 Git 补丁，在只读权限下运行。默认包括已跟踪文件的暂存和未暂存修改以及未跟踪的路径列表。`--title` 设置审查输出的首行标题，省略时使用默认标题。单轮输入上限为 32 KiB。命令补全支持 bash、elvish、fish、powershell 和 zsh。补全命令仅输出脚本，不修改 shell 配置。

## 原有代理与兼容性

`-a` 仍是 `--agent` 的缩写。`orchester run --agent codex --json "任务"` 保留原有 Orchester 事件格式。使用 `orchester exec --agent <name>` 可通过新输出格式调用适配器。外部代理管理自己的存储和权限，不能使用原生 `--ephemeral` 与 `--sandbox`。

这些命令覆盖常用的本地对话和自动化操作。Codex 云端、账户、后台服务和专属协议没有接入 Orchester。
