# Orchester 桌面插件

在 ChatGPT 桌面端的插件管理页选择「添加插件市场」，来源填 `dieWehmut/Orchester`，Git 引用填 `main`。建议只取下面两条稀疏路径，每行一条。

```
.agents/plugins
plugins/orchester
```

在「Orchester 本地插件」市场安装 Orchester。已添加同名本地来源的设备保留原来源即可。命令行方式适合尚未添加该市场的机器。

```sh
codex plugin marketplace add dieWehmut/Orchester --ref main --sparse .agents/plugins --sparse plugins/orchester
codex plugin add orchester@orchester-local
```

也可以从 [GitHub Releases](https://github.com/dieWehmut/Orchester/releases/tag/plugin-v0.3.0) 下载并解压 marketplace 压缩包，指定包含 `.agents` 和 `plugins` 的目录作为本地插件市场。单插件 ZIP 供读取桌面插件清单的工具使用。

## 运行与数据范围

- 需要 Node.js，已用 Node 24 验证。使用模型选择器还需要本机运行 Orchester 桌面端，并在桌面端选择可用模型。官方模型继续由官方客户端处理。
- 试用时可以先说「打开 Orchester 模型选择器」。新建会话需要确认。操作会打开空白对话，不会自动带入当前聊天记录。
- 委派会把确认的材料发给所选供应商，可能使用其额度。只用演示协作者即可离线测试委派。密钥由本机管理，勿放入分发包。
- 这里提供 GitHub 自托管市场。OpenAI 官方目录另有本地 MCP [提交条件](https://developers.openai.com/plugins/deploy/desktop-only)。

## 打包与测试

从仓库根目录执行。脚本从当前提交按清单打包，未提交的文件不会进入压缩包。

```sh
python3 werkzeug/plugins/package-desktop.py /tmp/orchester-plugins
node --test plugins/orchester/test/*.test.mjs werkzeug/plugins/codex-smoke.mjs
```
