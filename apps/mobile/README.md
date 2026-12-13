# Orchester 手机端

## Android 1.0.3 配对

在电脑上启动 [Windows 手机服务](https://github.com/dieWehmut/Orchester/tree/main/werkzeug/mobile/lan)，打开 Orchester 的「设置 → 手机配对」或[电脑本机的配对页](http://127.0.0.1:7337/pairing)。选择手机可访问的电脑地址，点击显示二维码。在手机上进入「设置 → 电脑配对 → 扫码配对」，核对地址后确认连接。也可输入地址并点击眼睛图标核对配对码。手机浏览器访问电脑局域网地址的根路径只能查看服务状态。请只在可信网络上使用。

从 [GitHub Releases](https://github.com/dieWehmut/Orchester/releases) 下载 Android 正式版。参照[电脑端配置与配对说明](../../werkzeug/mobile/lan/README.md)启动服务。进入「电脑配对」可发现并选择局域网电脑，通过 Tailscale 子网路由时先填电脑内网 IP 再点「刷新设备」。首次配对后启动时会尝试自动重连。在「检查更新」中下载同签名新版并由系统确认安装。

Vue + Capacitor 客户端。手机输入电脑 IP（省略端口时默认 7337）与电脑显示的配对码，即可连接多台电脑，选择电脑上的真实项目目录，在独立工作栏中管理 Agent 与任务。电脑需先启动远程服务；部署参见 [远程控制设计](../../docs/design/26-remote-control.md)，协议见 [OpenAPI](../../docs/remote.openapi.yaml)。

## 使用

1. 在电脑启动远程服务，让手机能通过局域网或 VPN 访问监听地址。
2. 手机输入 IP、手机名称和配对码。配对码一次性有效，有效期 10 分钟；每次配对新手机需在电脑生成新码。
3. 在“项目”页选择设备和项目，或浏览电脑目录后点击“使用此文件夹”添加项目；再选择可用 Agent，打开工作栏。目录必须已经存在并位于电脑服务允许浏览的根目录内；服务的 `--allow-root` 可重复指定额外根目录。
4. 在“任务”页输入任务并查看该栏回复。默认双栏，可在任务页或设置页切换单栏；每栏固定对应一个设备、项目和 Agent，草稿、附件、续接和输出独立，最多打开 12 栏。
5. 点击工作栏的“文件”或“选文件”，浏览这台电脑上的文件并附加到任务。提交时将文件路径列入 prompt，由电脑上的 Agent 使用；手机不上传文件内容。
6. 已结束任务若具有会话 ID、项目匹配且 Agent 可用并声明 `supports_resume`，可点击“继续会话”。运行中任务可停止，终态任务可删除。关闭工作栏只停止手机上的轮询，电脑上的任务继续执行；断网时输出轮询会重试。
7. 可以保存多台电脑并同时连接；启动时尝试重连已保存设备，恢复可用的项目与 Agent 工作栏。访问令牌有效期 30 天，过期或被撤销后需重新配对。
8. 在项目页点“新建终端”，直接在该项目目录启动一个新的电脑 shell。“进入终端”可重新连接已有会话并补读输出。返回项目页会断开手机连接，电脑进程仍会保留一段时间。点“关闭进程”并确认后才主动结束该进程。
9. 等终端显示“已连接”，在单行命令栏编辑后点“发送”，例如在 Linux 上发送 `pwd` 查看电脑上的当前目录。命令与回车一起发送到当前前台程序，输入法选词不会触发发送。整行含回车最多 8 KiB，命令栏拒绝多行粘贴。切换会话会清空草稿，断线后不会自动重发。逐键交互、方向键和 Ctrl+C 仍可直接在终端中使用。

底部导航为“控制台 / 任务 / 项目 / 设置”：控制台按设备显示连接状态、项目数、运行中数量和任务数；任务页同时展示工作栏与按设备分组的任务记录；项目页浏览与选择真实目录；设置页管理设备、单栏/双栏和主题。六套暗色主题为珊瑚、玫瑰、海盐、森林、靛蓝和琥珀，选择后立即应用并保存偏好。

界面复用桌面设计包的字体：默认中英文使用随安装包附带的霞鹜文楷，代码与终端使用同一等宽字体栈。字体偏好和常规/中等字重沿用桌面的 `orchester:ui-font`、`orchester:content-font`、`orchester:ui-font-weight`、`orchester:content-font-weight`；偏好分别保存在当前客户端。终端在字体加载完成后初始化网格，加载失败仍可使用系统回退字体。等宽栈中的系统字体由各平台提供，因此不同系统的终端字形可能不同。

Android 凭据插件通过 Android Keystore 密钥加密保存令牌；iOS 工程包含 Keychain 实现。浏览器预览仅在页面会话内存中保存令牌，刷新页面后需重新配对。设备地址和名称存于 `orchester.devices`；工作栏仅保存 `{hostAddress, projectId, agent}` 到 `orchester.panels`，单栏/双栏保存到 `orchester.panel-columns`，主题保存到 `orchester.theme`。这些偏好不保存令牌、任务草稿、附件列表、会话 ID 或输出；恢复工作栏时重新读取电脑项目和任务。“忘记”删除该设备本机凭据及工作栏偏好；服务端令牌撤销由电脑设备管理或 `DELETE /remote/v1/device` 完成。

HTTP 用于可信局域网或 VPN。不要直接把 HTTP 服务暴露到公网。手机只控制电脑，模型登录与 CLI 安装在电脑完成。

## 本地开发与安装工程

在仓库根目录运行：

```sh
pnpm install
pnpm --filter @orchester/mobile dev
pnpm --filter @orchester/mobile test
pnpm --filter @orchester/mobile typecheck
pnpm --filter @orchester/mobile build
pnpm --filter @orchester/mobile sync
pnpm --filter @orchester/mobile android
# macOS + Xcode:
pnpm --filter @orchester/mobile ios
```

Android 工程需要 Android SDK/JDK；iOS 工程需要 macOS/Xcode 与相应签名配置。上述命令构建 Web 资源并打开原生工程，不能等同于已经生成、签名或真机验证安装包。

## 请求与恢复

已保存电脑在冷启动离线、但凭据仍有效时，会在后续 5 秒刷新中继续尝试连接；首次打开失败的工作栏也可恢复，未发送的任务草稿保留。过期或撤销的凭据仍需手动重新配对。关闭工作栏后，即使旧请求稍后返回或后台正在恢复，也不会重新打开该栏。

目录“加载更多”始终继续当前显示目录的分页，不使用尚未点击“前往”的路径草稿。切换连接后，旧目录、项目或 Agent 请求结果会被拒绝；过期凭据会明确进入重新配对状态。重新配对时若工作栏对应的项目已删除，该栏不能向默认项目发送任务，需要重新选择项目。详细回归、真实后端浏览器检查及新 APK 构建范围见[手机连接恢复迭代](../../docs/design/41-mobile-connection-recovery.md)。

输出通过游标分页，每页最多 200 条。即使状态已终止，也必须继续请求直到返回空页。当前页面保留游标，短暂断网重试从上次已收到的位置恢复；重新打开任务从头读取。

客户端为发送请求附加幂等键；请求失败后，同一连接、同一内容再次提交会复用该键。更改任务或重启页面会生成新键，因此响应丢失后应先查看任务记录。后端在任务记录保留期间记住幂等键，相同键及内容返回已有任务，不同内容返回 409。删除终态任务同时结束其幂等保留窗口。

字体对齐版 `6278e3b` 的源码、原生资源和交付门禁见[桌面与手机交付记录](../../docs/design/38-desktop-mobile-final-delivery.md)。手机测试覆盖地址校验、认证请求、幂等重试、分页尾页、断线游标、过期重配、多设备/多项目/多 Agent 工作栏隔离、附件与续接、晚到响应、Android 输入、子页返回、终端关闭回放和字体加载。HTTP/凭据 fixture 与 mock xterm 的通过结果只证明对应客户端逻辑；原生桥接、真实 PTY 和安装另有独立证据。

Android 16 旧参考版的真实模型首轮、续接和强退重连见[安装版验收记录](../../docs/design/27-remote-acceptance.md)。API 37 四导航版本的双设备、目录/附件、任务操作与六主题验收见[历史原生记录](../../docs/design/31-mobile-native-branding.md)；后续真实终端输出补读、明确关闭、六主题和 Android 返回验收见[终端及返回记录](../../docs/design/36-mobile-native-back-acceptance.md)。共享字体 APK 的安装哈希、实际 WebView 字体加载和原生桥接结果见[新版交付记录](../../docs/design/38-desktop-mobile-final-delivery.md)。界面说明见[手机端参考 UI](../../docs/design/29-mobile-reference-ui.md)。iOS 工程尚未在 macOS/Xcode 编译或安装，物理 Android 手机网络与安装验收也未完成。

## Android 终端联调记录

2026-12-13 使用 Windows Android SDK 的 API 37 模拟器、WSL 中的 Rust 远控服务和 `adb reverse` 联调。安装 debug APK 与测试 APK 后，`NativeBridgeTest` 的 4 项测试通过，`RemoteTerminalTest` 的 1 项测试通过。手机在所选项目新建 Bash PTY，写入带随机后缀的标记文件，读回结果并关闭终端。电脑端在同一测试目录中复核了文件。此轮没有使用付费模型或物理手机。

复现远控测试时，使用无已配对设备的专用模拟器、独立的 `ORCHESTER_HOME` 和位于 `/tmp` 的临时工作目录。在 WSL 运行 `target/debug/orchester remote --workspace "$WORKSPACE" --bind 127.0.0.1 --port 18081`。将该服务的短码及工作目录传给测试。请勿在共享日志中保留短码。

```powershell
adb -s $Serial reverse tcp:18081 tcp:18081
try {
  adb -s $Serial shell am instrument -w -e class dev.orchester.mobile.RemoteTerminalTest -e gateway http://127.0.0.1:18081 -e code $Code -e workspace $Workspace dev.orchester.mobile.test/androidx.test.runner.AndroidJUnitRunner
} finally {
  adb -s $Serial reverse --remove tcp:18081
}
```

测试端口 18081 与日常连接默认端口 7337 分开使用。结束后在电脑服务终端输入 `quit`。
