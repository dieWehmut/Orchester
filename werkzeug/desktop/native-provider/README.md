# 在 Windows ChatGPT 的 Codex 对话内选用 Orchester 模型

安装入口适用于 Windows 的 OpenAI.Codex 桌面包、本地 Codex 对话、Node.js 22+ 和已启用 Responses 网关的 Orchester 桌面端。当前配套测试使用 Codex 0.179.0-alpha.5.1。此集成依赖桌面客户端启动选项和实验性 app-server 协议，应用升级后应复测。

## 使用

1. 在 Orchester 桌面端授权要显示在选择器里的 Responses 模型，并保持桌面端运行。
2. 首次从源码安装时，在此目录用 PowerShell 运行 `./install.ps1`。它使用 Windows 自带编译器，在当前用户目录安装适配器，并创建桌面和开始菜单快捷方式。
3. 完全退出正在运行的 ChatGPT，包括托盘进程，然后从「ChatGPT (Orchester)」启动。打开已有的本机 Codex 对话，点输入框里的原生模型菜单，选模型后照常发送。切回官方模型仍在同一菜单中操作。
4. 若要恢复普通启动方式，退出客户端后使用原来的 ChatGPT 图标。不要在新的 ChatGPT 进程运行期间覆盖适配器。安装适配器后旧的悬浮选择器自动退出。

运行中的客户端已建立本地管道，首次接入需要重新启动。之后每次请求模型列表都会读取当前授权，选择模型无需重启。若显示的仍是只有 GPT 的菜单，请确认旧进程已退出、启动入口正确、网关在线、授权有效。普通 MCP 工具不负责原生下拉框。此功能不适用于网页、云会话或手机。

## 数据与权限

- 入口程序仅为这一启动的应用设置 CODEX_CLI_PATH，保留 Windows 应用包文件、全局环境和 Codex 的提供商设置。适配器运行在客户端与原装 app-server 的标准输入输出之间，因此能够读取本机协议消息。请只运行可信构建。它不开监听端口，不记录原始请求或密钥。
- 官方推理由原装 app-server 直接处理。选择第三方模型后，本次纯文字消息及同一会话最近最多 12 条已完成的对话文字（历史消息各最多 4000 个 UTF-16 代码单元）通过本机 Orchester 转给相应提供商。历史对话中已有的敏感文字也会随之发送。不会附加原始工具输出、系统提示、隐藏推理或客户端请求头。第三方模式不执行 Codex 工具，不处理图片和附件，也不会在出错后改用 GPT。
- 适配器用 thread/inject_items 让原线程获得成功的第三方问答。切回官方模型后，官方请求可读到这些问答。在 CODEX_HOME/orchester-inline 下仅保存以线程 ID 命名的空标记文件，重载时从原线程记录还原已完成的问答。直接用普通入口打开时，原生历史列表可能略过这些问答。
- 建议使用已有的本地 Codex 对话。仅包含第三方问答的新会话可以通过原 ID 恢复，但本次测试的原生 thread/list 不列出这种会话。适配器不改写 Codex 历史数据库，也不绕开原生账户筛选。
- 多模型切换不会修改当前线程绑定的底层提供商。直接切换只在该启动方式内生效。重新打开后，发送前请核对当前模型。

## 复测

单元测试只使用内存夹具和回环 HTTP 服务器。桌面协议集成测试需要已安装的 Windows 客户端，使用独立临时主目录和两条本地测试路由，不启动图形界面，不使用真实聊天内容。

```powershell
node --test tests/*.test.mjs
$destination = Join-Path $env:TEMP 'OrchesterProviderTest'
./build.ps1 -OutDir $destination
$stock = Join-Path (Get-AppxPackage OpenAI.Codex).InstallLocation 'app\resources\codex.exe'
node tests/desktop.integration.mjs $stock "$destination\Orchester.Cli.exe"
```
