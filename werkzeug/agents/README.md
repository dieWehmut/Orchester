# Fleet 并行任务使用说明

`werkzeug/agents/fleet.mjs` 用于在 WSL 中通过一次启动批量调度一批具名 Codex 任务。下文以 `fleet` 代指仓库根目录下的 `./werkzeug/agents/fleet.mjs`，可在交互式 Bash 中执行 `alias fleet="$PWD/werkzeug/agents/fleet.mjs"`。

WSL 环境需要 `node`、`codex`（位于 `PATH`）和 `/usr/bin/flock`。运行状态保存在 `${XDG_STATE_HOME:-$HOME/.local/state}/orchester-fleet/<run>`，其中 `orchester-fleet` 目录必须属于当前用户且仅本人可访问（`0700`）。

## 任务 JSON

任务以 UTF-8 JSON 数组表示。将文件名传给 `start` 或 `run`，也可以用 `-` 或标准输入传入。示例中的 `/home/you/projects/orders` 需替换为实际 WSL 路径。

```json
[
  {
    "name": "audit-auth",
    "prompt": "只读审查 src/auth 的会话校验逻辑，列出问题与验证依据。"
  },
  {
    "name": "docs-fix",
    "prompt": "更新 README.md 的 WSL 安装说明，并验证命令示例。",
    "write": true,
    "files": ["README.md"]
  },
  {
    "name": "orders-tests",
    "prompt": "为订单接口补充参数校验测试，只修改测试文件。",
    "cwd": "/home/you/projects/orders",
    "write": true,
    "files": ["tests/orders.test.ts"]
  }
]
```

- `name` 必填且批内唯一，格式为 `[A-Za-z0-9][A-Za-z0-9._-]{0,79}`。
- `prompt` 必填，非空字符串。
- `cwd` 可选，任务工作目录。省略时使用执行 `fleet` 时的当前目录，相对路径也基于该目录解析，目录必须存在并解析为真实路径。
- `write` 可选，仅 `true` 启用工作区写入沙箱。开启时必须提供非空 `files`。
- `files` 可选，写入任务的相对路径数组。路径不能是绝对路径，必须位于 `cwd` 内，不检查文件是否已存在。
- `fork` 可选，36 位十六进制或连字符组成的 Codex 线程 UUID，仅在该任务尚无会话时用于首次 fork。

## 创建、查看与等待

记下 `start` 输出中的 `run` 值，下文用环境变量 `RUN` 表示。

```bash
fleet start tasks.json --jobs 2 --lean
fleet list

fleet status "$RUN"
fleet status "$RUN" docs-fix

fleet wait "$RUN"
fleet wait "$RUN" --watch --timeout 600
fleet run tasks.json --jobs 2 --watch
```

- `start` 创建 run、启动后台 worker 并立即返回，输出包含 `run`。`run` 的创建行为相同，但会在当前终端等待结束，并支持 `--watch` 和 `--timeout SECONDS`。
- `list` 列出各 run 的创建时间、任务总数、待处理数和峰值并发。
- `status` 不带 `NAME` 时输出整批 JSON 快照，带 `NAME` 时只输出该任务。快照包含 `run`、`jobs`、`paused`、`peak` 和 `agents`。任务状态为 `queued`、`running`、`stopping`、`completed`、`failed`、`cancelled`。`pending` 为待执行队列长度，包含尚未启动的初始提示，`turn` 为已启动轮次，`session` 为 Codex 线程 ID，`tools` 为本轮命令执行项计数，`reason` 记录失败原因。
- `wait` 等待收件箱处理完且没有 pending 任务。`--watch` 在快照变化时输出 JSON，`--timeout` 为正整数秒。全部任务为 `completed` 时退出码为 `0`，结束时存在 `failed` 或 `cancelled` 任务时为 `1`，超时为 `124`。超时只停止等待，不终止后台任务，可稍后再次执行 `wait`。

## 消息与后续指令

```bash
fleet messages "$RUN" docs-fix --limit 20
fleet messages "$RUN" docs-fix --offset 20 --limit 20

fleet send "$RUN" docs-fix "补充检查 WSL 路径示例。"
printf '%s\n' '再运行一次 wc -l README.md。' | fleet send "$RUN" docs-fix -
```

- `messages` 按行输出 `<name>.jsonl` 中的 JSON 事件，包含 `started`、`enqueued`、`message`、`turn.completed`、`completed`、`failed`、`cancelled` 等。`--offset` 省略时为 `0`，显式传入时必须是正整数。`--limit` 也必须是正整数，省略时输出剩余全部事件。
- `send` 将后续提示异步加入任务队列，并立即返回 JSON 确认。任务运行中会在当前轮结束后续跑，已有 `session` 时自动 `resume`。已完成、失败或取消的任务也可以再次 `send`。提示文本为 `-` 或省略时从标准输入读取，空内容会被拒绝。

## 追加与中止任务

```bash
fleet add "$RUN" more-tasks.json
printf '%s\n' '[{"name":"extra","prompt":"检查测试覆盖率。"}]' | fleet add "$RUN" -

fleet interrupt "$RUN" docs-fix
fleet interrupt "$RUN" --all
```

- `add` 向现有 run 追加一批任务，JSON 格式与创建时相同。任务名不能与该批或该 run 已有任务重复，包括已完成、失败和已取消的任务。新任务沿用该 run 原有的 `--jobs` 和 `--lean` 设置。
- `interrupt` 通过收件箱异步清空目标任务队列并停止正在运行的进程组。worker 先发送 `SIGINT`，约 1.8 秒后补 `SIGTERM`，约 5 秒后补 `SIGKILL`，被中止任务最终状态为 `cancelled`。`--all` 作用于所有 pending 任务。

## 调度开关与行为边界

- `--jobs N` 设置本次 run 的最大并发数，`N` 为正整数，仅在 `start` 或 `run` 创建 run 时生效。省略时按可用内存自动调度，内存不足会暂停并显示 `paused: "memory"`。遇到 429 或限流时该 run 暂停启动新任务约 10 秒，连续受限时逐步延长至约 120 秒，再逐步恢复，并显示 `paused: "rate limit"`。
- `--lean` 在本次 run 中禁用 Codex `config.toml` 内的所有 `mcp_servers.*`，仅在创建 run 时生效。无论是否使用 `--lean`，若 `model_providers.*` 中 `experimental_bearer_token` 存在重复行，都会通过本次 run 的隔离 `CODEX_HOME` 去重。原配置不会被修改，模型与推理设置仍从用户配置继承。
- 同一批次的两个写任务的 `files` 相同或存在父子路径重叠时，调度器会让它们串行执行。只读任务不参与写冲突判定，可能与写任务同时运行并读到中间状态。按绝对路径比较嵌套工作目录的写入范围。
- `write: true` 使用 Codex 的 `workspace-write` 沙箱。`files` 用于并发冲突判断和提示词范围说明，runner 不会强制只写这些文件。不提交、不推送、不切分支、不再委派、不读取凭据等约束属于提示词约束，runner 不额外拦截。
- `message` 事件文本中的常见 `sk-`、`gh*_`、Bearer/API key 形式会脱敏，Codex CLI 的 stderr 不会写入状态或事件。不要在任务 JSON、提示词或后续消息中写入凭据。

## Windows 与 WSL

调度思路参考 [dsh-better-subagent](https://github.com/asdetycv1zzc/dsh-better-subagent)，通过本地 CLI 和 JSON 事件提供具名任务、分叉、续接、追加、进度查询和中断。没有固定的默认并发上限。不同批次独立调度，同一项目的后续工作可用 `add` 加入同一批次以复用写入冲突检查。

WSL 里可运行 `./werkzeug/agents/fleet start --lean examples.json`，请先把示例任务的目录改为本地目录。非交互式入口会按需加载 nvm 默认版本。在 Windows 上把 `fleet.ps1` 复制到本地工具目录，脚本默认使用 Ubuntu-22.04 下的 `/home/han/project/Orchester/werkzeug/agents/fleet`。其他部署可以修改本地副本的路径和发行版。PowerShell 通过标准输入传任务，`cwd` 使用 WSL 绝对路径。

```powershell
$batch = '[{"name":"test-map","cwd":"/home/han/project/Entwurf","prompt":"列出首页测试入口"}]'
$run = ($batch | .\fleet.ps1 start --lean - | ConvertFrom-Json).run
.\fleet.ps1 wait $run --watch
.\fleet.ps1 messages $run test-map
```
