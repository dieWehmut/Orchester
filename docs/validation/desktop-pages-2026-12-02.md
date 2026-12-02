# Desktop、Web GUI 与 GitHub Pages 验证（2026-12-02）

## 结果

| 表面 | 结果 | 证据 |
| --- | --- | --- |
| 本地 Web GUI | 通过 | 136 个测试文件、957 项通过；桌面与 390 px 浏览器实测 |
| 生产 Web 构建 | 通过 | Vue typecheck 与 Vite 生产构建成功 |
| GitHub Pages | 通过并上线 | `main@2068309` 的 build 和 deploy 两项工作流成功 |
| 线上回读 | 通过 | 首页、架构页、404 回退页均可加载，390 px 无横向溢出，控制台无错误 |
| 桌面配置/安全测试 | 通过 | Tauri 安全配置 1 项、桌面 Node/config 检查及工具链 26 项 |
| 原生 Tauri 桌面 App | 阻塞 | Linux 缺少 `pkg-config`、DBus 与 WebKitGTK 开发库；`sudo` 需要密码 |

## Web GUI 与页面交互

在完整 Web 测试中：

- 136 个测试文件全部通过，共 957 项。
- 提供商编辑、获取可用模型、选择模型、单模型设置、取消、搜索、全选、过期请求和删除确认均有覆盖。
- 智能体分组默认折叠，首批显示 5 项，每次只增加 5 项；选择跨页和快照刷新保留。

真实 Chromium 页面检查使用 1109×857 和 390×844 两种 viewport：

- 两个弹窗可以连续打开和关闭，点击单个模型没有切换页面。
- 选择模型后确认前不修改提供商目录。
- 桌面与手机宽度均无横向溢出。
- 控制台无 JavaScript 错误，关键 API 请求均返回成功 fixture。

生产 Web 构建成功生成 `apps/web/dist`。Tests、typecheck 和 production bundle 均通过。

## GitHub Pages

锁文件中的 CLI 平台依赖已改为当前实际可安装的 `^0.1.2` 范围，`pnpm install --frozen-lockfile --offline` 通过。合并后推送：

```text
main 5feccb1..2068309
```

工作流 [46813914883](https://github.com/dieWehmut/Orchester/actions/runs/46813914883) 的 `Build website` 和 `Deploy website` 均成功，head SHA 为 `20683095deaa8a1bbed88aca0c5b4f96376be55e`。

线上 `https://dieWehmut.github.io/Orchester/` 已回读当前部署资源。HTML 和资源的 `Last-Modified` 为部署时间，首页实际加载：

```text
/Orchester/assets/index-DAeEEPNO.js
/Orchester/assets/HomeView-DHO7X9z1.js
/Orchester/assets/SiteShell.vue_vue_type_script_setup_true_lang-DinBSUHA.js
```

首页、`/Orchester/architecture` 和 `/Orchester/not-a-route` 在 390 px 下均无横向溢出；404 页面正确显示 fallback。线上控制台无错误。

## Tauri 桌面 App

验证命令：

```text
pnpm doctor:desktop
pnpm --filter @orchester/desktop test:security
pnpm test:tooling
pnpm --filter @orchester/desktop exec tauri build --debug --no-bundle
```

前三项通过。Tauri 在编译 `libdbus-sys` 时失败：

```text
The pkg-config command could not be found.
```

当前账户执行 `sudo -n true` 返回 `sudo: a password is required`。因此没有安装系统开发包，也没有可启动的 Linux Tauri/GUI 产物。此项保留为环境阻塞，不能由 Web GUI 或前端生产构建替代。
