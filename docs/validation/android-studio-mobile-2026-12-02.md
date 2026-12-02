# Android Studio 与手机端验证（2026-12-02）

## 结论

Windows 侧 Android Studio 与 API 37 模拟器可用，最终设备测试通过。Linux 侧 API 30/TCG 模拟器仍不稳定，不能替代本次 Windows 设备结果。

| 检查项 | 结果 | 证据 |
| --- | --- | --- |
| Android Studio 安装 | 通过 | `C:\Users\han\software\Androidstudio\AndroidS\bin\studio64.exe` |
| Debug APK | 通过 | `:app:assembleDebug` 成功 |
| Instrumentation APK | 通过 | 测试 APK 完成编译与安装 |
| 设备端 instrumentation | **4/4 通过** | Windows `Sandkasten_Windows_API37(AVD) - 17` |
| 手机 Web 测试 | 通过 | 12 个文件、159 项 |
| Linux API 30 模拟器 | 未通过 | TCG 冷启动不稳定，用户服务出现 `Broken pipe` |

设备端执行的四个用例分别覆盖：

- 子页面系统返回、快速标签切换及页面序列化。
- 主题在全部界面生效，并在 Activity 重建后保持。
- 凭据在重建后保持，且落盘内容经过原生加密。
- 原生 HTTP 可携带 Bearer 凭据访问允许的明文服务器，且无需 CORS。

## 工程与环境

- 分支：`main`
- 提交：`20683095deaa8a1bbed88aca0c5b4f96376be55e`
- Android Gradle Plugin：`8.13.0`
- Gradle Wrapper：`8.14.3`
- 最终构建 JDK：Eclipse Temurin `21.0.13.1+2`（x64 Windows）
- SDK：`C:\Users\han\AppData\Local\Android\Sdk`
- 模拟器：`Sandkasten_Windows_API37(AVD) - 17`
- 产品包名：`dev.orchester.mobile`
- `minSdkVersion 24`、`compileSdkVersion 36`、`targetSdkVersion 36`

Android Studio 自带的 JBR 是 Java 25。Gradle 8.14.3 在配置阶段拒绝 Java 25 的 class file major version 69，因此设备测试使用临时下载的 Windows Temurin 21。Linux 项目先复制到 `C:\Users\han\AppData\Local\Temp\orchester-android-build`，避免 Gradle 在 UNC 工作目录与网络文件锁上的限制。

## 执行结果

Windows 模拟器先通过以下健康检查：

```text
adb devices -l
emulator-5554 device product:sdk_gphone64_x86_64 model:sdk_gphone64_x86_64 device:emu64xa

sys.boot_completed = 1
ro.build.version.sdk = 37
```

最终命令：

```powershell
.\gradlew.bat --no-daemon --max-workers=1 --no-parallel --console=plain `
  :app:assembleDebug :app:connectedDebugAndroidTest
```

Gradle 输出：

```text
Starting 4 tests on Sandkasten_Windows_API37(AVD) - 17
Tests 4/4 completed. (0 skipped) (0 failed)
Finished 4 tests on Sandkasten_Windows_API37(AVD) - 17

BUILD SUCCESSFUL in 16m 40s
100 actionable tasks: 100 executed
```

生成的 Debug APK：

```text
app/build/outputs/apk/debug/app-debug.apk
SHA-256 c3096f532d7bd1dc2a0d2babeab8b6e5cdb4240d911262c9a05717d3e378c6a4
```

## 环境说明与限制

Windows C 盘原先已满。为完成构建，删除了 `C:\Users\han\.gradle\caches`、`daemon` 和 `.tmp` 这些可重新生成的 Gradle 缓存，释放约 1 GB；工程、SDK 和用户数据未删除。

Linux 侧 API 30 AVD 第一次冷启动记录为 448 秒，第二次运行约 16 分钟仍未完成用户初始化，`cmd user ...` 返回 `Broken pipe (32)`。该 Linux 结果保留为已知环境限制，但 Windows API 37 上的四个 instrumentation 用例已经真实通过。

设备测试结束后，Android 测试任务按自身流程移除了产品包；随后尝试手工截图时 WSL Windows 互操作暂时返回 `UtilAcceptVsock ... accept4 failed 110`。因此本记录不把手工启动截图列为证据，设备端行为以 Gradle instrumentation 结果为准。
