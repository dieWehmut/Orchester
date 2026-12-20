# Windows 模型续聊（旧版悬浮入口）

要在官方模型菜单内切换并使用原生发送按钮，请使用[原生模型适配器](../native-provider/README.md)。安装适配器后此悬浮入口自动停用。以下说明仅适用于单独部署的旧版。

点击菜单中的模型，选择本地 Codex 对话或粘贴 ID，点「载入对话」。核对接收方后可删改上下文，按 Ctrl + Enter 通过 Orchester 桌面网关直接发送给已授权的 Responses 模型。窗口内可随时换模型继续。官方输入框仍由官方模型处理。菜单的对勾和按钮别名表示协作偏好，Shift + 点击可设置，清除协作不影响直发。

载入时只从本地 rollout 提取最近 12 条符合条件的用户和助手文字，每条最多 4000 字符，跳过超长记录、工具、开发者消息、附件及中间进度。每次发送包含整个可编辑上下文和新输入，切换提供商会把保留的文字发给新提供商。关窗只隐藏，退出进程会丢失未同步消息。

需要切回官方模型时，先让原对话停止运行，再点「同步到原对话」。确认后通过本机 Codex 实验性 thread/inject_items 追加本窗口新增的原始问答，不同步对导入文字的编辑。重新加载原对话后下一轮可使用这些内容，消息可能不会显示在原生列表。同步失败时先检查记录，避免重复提交。

## 使用与刷新

- 先在 Orchester 桌面程序中授权协作者，并配置可用凭据。缺少凭据的行显示为灰色。悬停可查看别名、供应商、模型和角色。授权名称相同时用别名区分。
- 菜单打开时立即读取授权，随后每 3 秒刷新。方向键或 Tab 移动，Enter 或空格确认，Esc 收起。主窗口失焦时伴随窗口会隐藏。空间不足时保留官方菜单的显示区域。
- 官方客户端在前台时，伴随窗口每 3 秒在后台回读 `~/.orchester/collaborator.json`。菜单关闭时无需启动工作进程。由插件选择的独立配置会显示别名，不会把同名的桌面授权标成已选。
- 伴随窗口仅向工作进程发送 `list`、`set_collaborator` 和 `clear_collaborator` 请求。选择时核对桌面来源、别名和完整模型标识。保存后再次读取结果。
- 该组件使用 Windows UI Automation 定位官方按钮。若应用布局、进程名称或辅助功能标签发生变化，入口可能暂时无法显示。它不会修改官方客户端文件或内置模型目录。

## 编译和离线验证

安装版本需配合同版本的 Orchester 桌面工作进程。运行 `build.ps1` 的默认安装流程会替换当前用户的伴随程序，请在准备更新时再执行。

仅验证时，在单独的本地目录运行以下命令。加 `-BuildOnly` 会使用系统自带的 .NET Framework 编译器，在当前目录生成测试程序和模拟工作进程。它不会替换已安装的程序。

```powershell
$exe = & '路径\build.ps1' -BuildOnly
Start-Process -FilePath $exe -ArgumentList '--test checks.txt' -WindowStyle Hidden -Wait
Get-Content -LiteralPath checks.txt
Start-Process -FilePath $exe -ArgumentList '--preview light.png hover' -WindowStyle Hidden -Wait
Start-Process -FilePath $exe -ArgumentList '--preview dark.png dark' -WindowStyle Hidden -Wait
```

`--test` 验证窗口在不同缩放下的位置、后台轮询、键盘操作、模拟工作进程通信、拒绝结果和外部偏好变更。测试数据保存在本地临时子目录中。`--preview` 使用示例数据离屏渲染，可附加 `standalone`、`clear` 或 `empty`。这两个模式都不读取或改写正式用户偏好。

`--inspect metrics.txt` 用于部署后的真实窗口定位检查。它会读取官方模型按钮的位置和本机授权数量。
