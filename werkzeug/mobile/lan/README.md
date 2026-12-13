# 在 Windows 上连接四个 Android 应用

首次在手机上打开对应仓库的 GitHub Releases，下载标题带有 Android 的正式版 APK。手机端和桌面端分别发布。配对成功后可以在应用内检查 Android 更新。

## 电脑准备

1. 使用 Windows 上的 Node.js 22 或更新版本、PowerShell、Ubuntu-22.04 和 WSL 的 localhost 转发。四个已构建的仓库默认位于 WSL 的 `~/project`。启动器会调用 Orchester 仓库的 `werkzeug/mobile/lan/hosts.sh`。
2. 在 Windows 本地目录中放置同目录的 `Open.cmd`、`Android-LAN.ps1`、`firewall.ps1` 和 `gateway.mjs`。双击 `Open.cmd` 后，电脑列出可用的 IPv4 地址和配对信息。只在本机交互终端查看配对码，避免录屏或转发。
3. 首次使用时按 5，确认 Windows 管理员提示。两条规则限定当前 Node 程序、四个 TCP 端口、一个 UDP 端口、当前直连局域网子网和 Tailscale 地址段。网络发生变化时先按 6 停服，再打开启动器并按 5 更新范围。按 7 可删除本工具创建的两条规则。
4. 按 1 查看状态和配对信息。Orchester、Entwurf、Selbstlauf 分别按 2、3、4 获取新码。Entwurf 换码会重启手机服务并断开旧连接。Sandkasten 使用单独的访问令牌，重启该服务后会更换。按 0 关闭窗口并保持服务运行，按 6 停止全部手机服务。重启电脑后再次运行启动器。

| 应用 | 手机 TCP 端口 | WSL 回环端口 | 手机可访问的服务 |
| --- | --- | --- | --- |
| Orchester | 7337 | 27337 | 允许目录中的项目、Agent 与终端 |
| Entwurf | 48124 | 48125 | `artifacts/mobile-projects` 下的项目和任务 |
| Sandkasten | 18082 | 28082 | 隔离的 Python 运行与任务查询 |
| Selbstlauf | 48921 | 48922 | 独立的看门狗、会话与智能体 |

WSL 要有 Python 3.9+、Node.js、bubblewrap、已构建的 Orchester 和 Entwurf 调试二进制、Selbstlauf CLI 构建产物和 Sandkasten 桌面运行器。缺失时在对应仓库先完成构建。需要逐项排查时，在 Orchester 根目录运行 `bash werkzeug/mobile/lan/hosts.sh status`。用 `node --test werkzeug/mobile/lan/gateway.test.mjs` 检查发现协议和访问限制。

## 手机连接

- 同一 Wi-Fi 下打开连接电脑页，手机发出 UDP 48777 发现请求。列表仅显示运行相应服务且通过健康检查的电脑。确认名称和 IP 后点选。新设备需要配对，发现请求不会发送令牌或配对码。
- 使用 Tailscale 子网路由时，在地址框填写路由覆盖的电脑局域网 IPv4，再点「刷新设备」或「发现电脑」。跨网段时不能依赖广播。允许 UDP 48777 进行定向发现，允许相应 TCP 端口进行实际控制。发现不可用时直接填入完整的 `http://电脑IP:端口` 也可配对。
- 配对后，应用下次启动会尝试恢复有效连接。Entwurf 的会话有效期为一小时，重启该服务后需重新配对。其余应用可在电脑设备页切换。服务端更换令牌或撤销授权后需重新连接。
- 本地手机接口使用 HTTP。仅在受信任的网络使用，保护子网路由器到电脑这一段链路。Orchester 终端具有当前 WSL 用户权限。严禁在路由器上将这些端口转发到公网。模型提供商密钥、桌面管理和生成接口不作为手机 API 发布。

## 更新

在「电脑设备」或设置中点「检查更新」。Entwurf 的入口在右上角。应用读取自身仓库的正式 `android-vX.Y.Z` 发布，检查版本号、文件大小、SHA-256、包名和签名。首次安装更新时 Android 可能要求允许来自该应用的安装，返回后点系统的「更新」。相同签名的覆盖安装保留数据，不能跨签名覆盖早期调试包。发布者需要保留对应应用的私钥，并同时上传 `应用名-Android.apk` 和同名 `.apk.sha256`。
