# 在 Windows ChatGPT 窗口上选择 Orchester 模型

安装 Orchester 桌面版并在模型共享设置中授权具体模型。在此目录运行 `powershell.exe -NoProfile -File .\build.ps1`，再启动 Orchester 0.1.13 或直接运行同一目录下的 `%LOCALAPPDATA%\Orchester\Orchester.ModelDock.exe`。该工具由 Windows 的 .NET Framework 编译器构建。仅安装在当前用户目录。

在官方 ChatGPT Windows 客户端前台打开带有模型按钮的 Codex 页面。伴随窗口会跟随按钮显示「我的模型」。检测到原菜单时，授权模型列表也会在旁边展开。授权目录大约每五秒刷新，主窗口失去焦点后入口会隐藏。若界面布局、客户端进程名称或辅助功能标签改变，工具可能找不到目标按钮。

选择模型会请求 Orchester 的本地工作进程新建独立的只读 Codex 对话。不会发送消息、复制原对话上下文或更改当前线程的模型。官方 GPT 保持原有连接。伴随窗口使用 Windows UI Automation 定位按钮，官方客户端的程序文件和内置模型目录保持原样。

退出可用任务管理器结束 Orchester.ModelDock.exe。需要停用时，在它退出后移除同名程序即可。

新版使用 WPF 透明伴随窗口，读取官方模型按钮的物理尺寸，跟随窗口移动和网页缩放。默认行高 40、菜单宽 358 个设计单位。提供商和完整模型名保留在悬停提示里。按钮和菜单使用相同字号，菜单支持方向键、Enter、Esc 和滚动。可用空间不足时自动收起。

在 Windows PowerShell 本地目录运行 `.\build.ps1 -BuildOnly` 可生成自测程序。用 `--inspect metrics.txt` 读取实际按钮位置，用 `--test checks.txt` 检查不同缩放下的原生窗口、目录更新、按钮和菜单边界，用 `--preview light.png` 或 `--preview dark.png dark hover` 输出主题预览。这些模式不创建对话或发送消息。
