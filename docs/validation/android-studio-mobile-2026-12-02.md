# Android Studio 与手机端设备验证（2026-12-02）

## 范围与结论

本次在 `apps/mobile/android` 验证 Android 工程的构建、现有手机端单元测试、Android instrumentation 测试编译，并检查 API 30 模拟器是否可用于设备端测试。未修改应用代码或测试代码，未提交、未推送。

| 检查项 | 结果 | 说明 |
| --- | --- | --- |
| Debug APK 构建 | 通过 | `:app:assembleDebug` 成功，任务为 `UP-TO-DATE` |
| Android JVM 单元测试 | 无测试源 | `:app:testDebugUnitTest` 为 `NO-SOURCE`，不能计为测试通过 |
| 手机端 Vitest | 通过 | 12 个测试文件、159 个测试全部通过 |
| Android instrumentation 编译 | 通过 | `:app:compileDebugAndroidTestSources` 成功，Java 编译任务为 `UP-TO-DATE` |
| API 30 模拟器启动 | 不稳定 | 两次冷启动均需 TCG；第二次在 16 分钟后仍未完成用户初始化 |
| 设备端 instrumentation 执行 | 阻塞，未运行 | 没有物理设备，API 30 模拟器未达到健康门槛 |
| Android Studio GUI 验证 | 阻塞，未运行 | 当前环境未找到可执行的 Android Studio |
| APK 安装与启动 | 未执行 | 没有健康设备 |

因此本次只能确认 CLI 构建、手机端 Web 单元测试和 instrumentation 源码编译通过；不能声称 APK 已在 Android Studio/模拟器中安装，也不能声称设备端 instrumentation 通过。

## 代码与环境

在记录本文件时：

- 分支：`fix/mobile-connection-recovery`
- HEAD：`2213cd3ea2c84ce639b1025f4b45da360e1db367`
- Android Gradle Plugin：`8.13.0`
- Gradle Wrapper：`8.14.3`
- Java：Temurin OpenJDK `21.0.13+9`
- 工程配置：`minSdkVersion 24`、`compileSdkVersion 36`、`targetSdkVersion 36`
- SDK：`/home/han/Android/Sdk`；已安装 platforms `android-36`、build-tools `35.0.0`/`36.0.0`
- 设备测试类：`apps/mobile/android/app/src/androidTest/java/dev/orchester/mobile/NativeBridgeTest.java`，现有 4 个 `@Test` 用例
- AVD：`orchester-api30`，Android API 30 Google APIs x86_64，参考 RAM 1.5 GiB，数据分区 6 GiB

执行所有 Gradle 命令前设置：

```sh
export ANDROID_HOME=/home/han/Android/Sdk
export ANDROID_SDK_ROOT=/home/han/Android/Sdk
export JAVA_HOME=/home/han/.local/share/codex-dev-tools/java/temurin-21.0.13+9
```

## 构建、单元测试与 instrumentation 编译

第一次调用沿用了常用任务名 `compileDebugAndroidTest`：

```sh
./gradlew --no-daemon --max-workers=1 --no-parallel --console=plain --stacktrace \
  :app:assembleDebug \
  :app:testDebugUnitTest \
  :app:compileDebugAndroidTest
```

该命令在任务选择阶段以 exit code 1 退出，尚未执行构建或测试。AGP 8.13 报告该名称有歧义，候选为：

- `compileDebugAndroidTestJavaWithJavac`
- `compileDebugAndroidTestNavigationResources`
- `compileDebugAndroidTestShaders`
- `compileDebugAndroidTestSources`

随后改用精确任务：

```sh
./gradlew --no-daemon --max-workers=1 --no-parallel --console=plain --stacktrace \
  :app:assembleDebug \
  :app:testDebugUnitTest \
  :app:compileDebugAndroidTestSources
```

结果为 exit code 0：

```text
> Task :app:assembleDebug UP-TO-DATE
> Task :app:compileDebugUnitTestJavaWithJavac NO-SOURCE
> Task :app:testDebugUnitTest NO-SOURCE
> Task :app:compileDebugAndroidTestJavaWithJavac UP-TO-DATE
> Task :app:compileDebugAndroidTestSources UP-TO-DATE
BUILD SUCCESSFUL in 3m 52s
85 actionable tasks: 6 executed, 79 up-to-date
```

构建还输出两项非阻断警告：`flatDir` 不支持 metadata；SDK XML 版本为 4，而当前工具只理解到版本 3。这两项均未导致本次构建失败。

现有 Android 工程没有 `src/test` JVM 测试源，所以 `:app:testDebugUnitTest` 的 `NO-SOURCE` 是准确结果。实际手机端逻辑测试位于 `apps/mobile/test`，以单 worker 执行：

```sh
pnpm --filter @orchester/mobile exec vitest run \
  --maxWorkers=1 \
  --no-file-parallelism
```

结果：exit code 0，`12 passed` 个测试文件、`159 passed` 个测试，耗时 `8.42s`。

## 构建产物

当前 Debug APK：

- 路径：`apps/mobile/android/app/build/outputs/apk/debug/app-debug.apk`
- 大小：`13,956,452` bytes
- SHA-256：`ab7c0e02971e7cd8b0a3a32120395490407735200e407536b02ff7ce2fe7c172`
- 文件时间：`2026-12-01 22:25:34 +08:00`
- 本次 `assembleDebug` 为 `UP-TO-DATE`

当前 instrumentation Java 编译产物：

- `NativeBridgeTest.class` SHA-256：`a780881f738357f5c751f72298a067320703356dc4b60f38a470620422c60e77`
- `.class` 位于 `app/build/intermediates/javac/debugAndroidTest/compileDebugAndroidTestJavaWithJavac/classes/dev/orchester/mobile/NativeBridgeTest.class`

目录中另有一个 `app-debug-androidTest.apk`，文件时间为 `2026-11-21 15:46:35 +08:00`。本次只编译了 instrumentation 源，没有重新执行 `assembleDebugAndroidTest`；因此不应把这个旧测试 APK 当作本次新产物。

## 设备与模拟器检查

初始检查：

```text
adb devices -l
List of devices attached
```

即没有已连接设备。宿主为 Linux/WSL2。`/dev/kvm` 存在，但当前用户不在 `kvm` 组且不可读写；模拟器提示：

```text
ProbeKVM: This user doesn't have permissions to use KVM (/dev/kvm).
The KVM line in /etc/group is: [kvm:x:109:]
WARNING | x86_64 emulation may not work without hardware acceleration!
```

直接执行 `emulator -version` 曾报 `libxkbfile.so.1` 缺失。设备启动探测通过临时设置 SDK 模拟器库目录的 `LD_LIBRARY_PATH` 越过该宿主缺库问题，没有改动系统或工程文件。

第一次启动尝试使用独立端口 `5556`、单核、无窗口、冷启动和 `-accel off`。模拟器以 exit code 1 退出：

```text
ERROR | Software CPU emulation (-accel off) is not supported.
A hardware CPU accelerator is required
(or set ANDROID_I_WANT_MY_TCG=yes to force TCG software emulation).
```

随后明确设置 `ANDROID_I_WANT_MY_TCG=yes`，继续使用独立端口 `5556`、单核、无窗口和软件渲染。第一次冷启动约 40 秒后出现 ADB `device`，后续多项 shell 健康检查在 15 秒内超时；停止时模拟器日志报告最终启动耗时：

```text
INFO | Boot completed in 448319 ms
```

这个结果说明设备极慢且健康检查不稳定，但不构成 instrumentation 完成证据。

检查退出后的快照发现 `snapshots/default_boot/snapshot.pb` 仅 12 bytes，`ram.bin`/`textures.bin` 为 0 bytes，不能用快照恢复。之后对同一 API 30 AVD 再做一次冷启动，设备约 40 秒后进入 ADB `device`，但观察 10 分钟后 `sys.boot_completed` 仍为空。最终健康检查（总进程运行约 16 分 14 秒）为：

```text
boot_completed=
bootanim=stopped
package=Service package: found
activity=Service activity: found
user_unlocked=cmd: Failure calling service user: Broken pipe (32)
health_status=224
```

设备虽然暴露 package/activity binder，但用户服务未完成初始化，不满足单设备 instrumentation 的健康前提。因此没有运行 `connectedDebugAndroidTest`，没有安装 APK，也没有启动 app。本任务只停止了自身启动的 `orchester-api30` 进程；结束后 `adb devices -l` 再次为空，未停止其他项目进程或模拟器。

## Android Studio 检查

工程包含可导入的 Gradle 结构和 `apps/mobile/android/.idea/workspace.xml`，但当前环境在 `/opt`、`/usr/local` 和用户目录的常规位置没有找到 Android Studio 可执行文件。没有启动 GUI，也没有把 GUI 配置或运行结果列为已验证。

## 阻塞与解除条件

设备端验收当前有三项明确阻塞：

1. 没有物理 Android 设备连接，`adb devices` 为空。
2. 当前账号没有 KVM 权限，只能使用 TCG；两次 API 30 冷启动极慢，且第二次未完成用户初始化。
3. 当前环境没有可执行的 Android Studio，无法验证 GUI 导入、Run Configuration 或 Device Manager 操作。

解除 KVM 权限问题并重启会话/容器后，应重新确认只有一个健康 API 30 设备，然后执行：

```sh
export ANDROID_HOME=/home/han/Android/Sdk
export ANDROID_SDK_ROOT=/home/han/Android/Sdk
export JAVA_HOME=/home/han/.local/share/codex-dev-tools/java/temurin-21.0.13+9
cd apps/mobile/android
./gradlew --no-daemon --max-workers=1 --no-parallel --console=plain \
  :app:connectedDebugAndroidTest
```

测试前应同时要求：

```text
adb devices -l       # 恰好一个 emulator/device 为 device
adb shell getprop sys.boot_completed   # 1
adb shell cmd user is-user-unlocked 0  # true
```

本次没有提交或推送，只记录验证结果。
