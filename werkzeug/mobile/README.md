# Mobile toolchain

Run from the repository root after `pnpm install --frozen-lockfile`:

```sh
bash werkzeug/mobile/build-android.sh
```

The script builds the current mobile UI, syncs it to Capacitor, and builds a debug-signed APK:
`apps/mobile/android/app/build/outputs/apk/debug/app-debug.apk`.
Install with `adb install -r apps/mobile/android/app/build/outputs/apk/debug/app-debug.apk`.
Launch with `adb shell am start -n dev.orchester.mobile/.MainActivity`.

To run the Android bridge tests on a running emulator or connected test device:

```sh
source werkzeug/mobile/android-env.sh
adb devices -l
cd apps/mobile/android
ANDROID_SERIAL=emulator-5554 ./gradlew --no-daemon :app:connectedDebugAndroidTest
```

Replace the serial with the device listed by `adb`. Use the `:app:` task prefix:
the generated Cordova dependency's own test project is not the application's test
suite. Reports are written to `app/build/reports/androidTests/connected/debug`.
`NativeBridgeTest` launches the packaged WebView, checks the actual Credentials
plugin through JavaScript, recreates the Activity, verifies encrypted storage and
device-key binding, and sends an authenticated HTTP request through Capacitor's
native networking stack to a test server without CORS headers. It does not call a
model provider or prove that a physical phone can reach a computer over Wi-Fi.

### Live Android terminal test

`RemoteTerminalTest` runs the installed WebView against the Rust remote service.
It skips a normal test run without live arguments. Use a disposable test profile
with no saved computers and a separate Linux service with its own test state.
Set `WORKSPACE` to the canonical absolute path of a new empty directory below
`/tmp` (letters, digits, dots, underscores and hyphens in path components).
Use this exact path for the service's `--workspace`. Keep the service on loopback
and use an existing device-to-host tunnel to port 18081.

After installing the matching debug app and test APKs, set `CODE` to the fresh
one-use test code. Supply the gateway as a device-reachable HTTP origin on port
18081 using localhost, 127.0.0.1 or a private IPv4 address.

```sh
adb shell am instrument -w -r \
  -e class dev.orchester.mobile.RemoteTerminalTest \
  -e gateway http://127.0.0.1:18081 -e code "$CODE" -e workspace "$WORKSPACE" \
  dev.orchester.mobile.test/androidx.test.runner.AndroidJUnitRunner
```

Require `OK (1 test)` and verify the new file on the computer. The WebView pairs
through the form, selects the exact project path and opens a new PTY. The first
line checks `pwd -P`, writes with noclobber and prints a receipt. The second
reads the file with `cat`. The test checks both lines in xterm, confirms process
closure and waits for the exit event. No Agent run is submitted. The marker and
the test pairing remain available for inspection.

```bash
(
  set -eu
  shopt -s nullglob
  files=("$WORKSPACE"/orchester-mobile-*.txt)
  [[ ${#files[@]} == 1 ]]
  [[ ${files[0]##*/} =~ ^orchester-mobile-([a-f0-9]{12})\.txt$ ]]
  printf 'MOBILE%s\n' "${BASH_REMATCH[1]}" | cmp - "${files[0]}"
)
```

For emulator troubleshooting, use
`"$ANDROID_HOME/emulator/emulator" -accel-check`. A successful APK build does not
require an emulator. Linux acceleration requires usable KVM permissions;
Android Studio's Windows SDK and the WSL/Linux SDK are separate installations.

Launcher icons, the native launch screen and the short animated launch overlay
share `apps/desktop/src-tauri/icons/icon.png`. The generated PNGs are checked in;
normal app builds do not need an image library. After changing the desktop icon,
regenerate them with Python and Pillow:

```sh
python3 werkzeug/mobile/generate-brand-assets.py
```

The web transition uses the selected theme, releases its overlay after about
1.2 seconds, and respects reduced motion. Resuming an existing WebView does not
replay it. The overlay starts independently of device reconnects.

Requirements: Node 22+, pnpm, JDK 21, Android SDK platform 36 and build-tools 35.0.0/36.0.0.
Gradle is downloaded by the checked-in wrapper. `android-env.sh` uses the isolated
`~/.cache/orchester-android/{jdk,sdk}` toolchain when JAVA_HOME / ANDROID_HOME are unset;
ORCHESTER_ANDROID_ROOT can override this cache location. It does not install software.
With Android command-line tools already present, missing SDK packages can be installed with:

```sh
source werkzeug/mobile/android-env.sh
sdkmanager 'platform-tools' 'platforms;android-36' 'build-tools;35.0.0' 'build-tools;36.0.0'
```

Android credentials use AES-GCM with an Android Keystore key; iOS uses device-only
Keychain entries. Both implement the JS Credentials get/set/remove contract.
The apps allow HTTP traffic to user-selected LAN servers. Use HTTPS for untrusted networks.
Android has INTERNET permission and permits mixed content; iOS declares a local network
usage description and App Transport Security exceptions. Device firewall, LAN reachability,
and iOS local-network permission still apply.

For iOS, use macOS with Xcode and a signing team:

```sh
pnpm --filter @orchester/mobile build
pnpm --filter @orchester/mobile exec cap sync ios
pnpm --filter @orchester/mobile exec cap open ios
```

Linux can inspect and synchronize the iOS project, but cannot compile, sign, or validate
its runtime behavior. No connected Android device is assumed by the build script.
