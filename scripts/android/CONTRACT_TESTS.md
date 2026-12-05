# Android bridge regression checks

These checks compile or execute the production bridge code without starting a VPN, modifying OS proxy settings, or loading a real proxy kernel. Run from the repository root.

## Rust JNI type checking

The small Cargo package compiles the real `src-tauri/src/vpn.rs`; it avoids desktop Tauri resources. A host test run checks Kotlin JNI declarations, generation guards and the desktop inactive adapter. The Android target checks the real JNI 0.21 code and application ClassLoader helper, including Rust lifetimes.

```sh
cargo test --manifest-path scripts/android/Cargo.toml --target-dir src-tauri/target/android-contracts
rustup target add aarch64-linux-android
cargo check --manifest-path scripts/android/Cargo.toml --target aarch64-linux-android --target-dir src-tauri/target/android-contracts
```

Add `--offline` when the dependencies and Rust target are already cached. OPS edits can preserve source timestamps; clean only this package before repeating a check after such an edit so Cargo cannot reuse stale results.

## Execute Kotlin lifecycle logic in a JVM

Requires JDK 17 and the Kotlin command-line tools (kotlinc and kotlin). The Java files in this directory are test-only implementations of the Android/native APIs; the application patcher copies Kotlin application sources, not these Java fixtures. The harness compiles the actual `OttoVpn.kt` and `OttoOtter.kt` against the fixtures and invokes them. Do not include `OttoVpnService.kt` or `otter/OtterProxy.kt` in this mock run.

```sh
javac -d src-tauri/target/android-jvm-check scripts/android/Activity.java scripts/android/Context.java scripts/android/Handler.java scripts/android/Intent.java scripts/android/Log.java scripts/android/Looper.java scripts/android/VpnService.java scripts/android/ParcelFileDescriptor.java scripts/android/OttoVpnService.java scripts/android/JSONObject.java scripts/android/OtterProxy.java
kotlinc scripts/android/OttoVpn.kt scripts/android/OttoOtter.kt -jvm-target 1.8 -classpath src-tauri/target/android-jvm-check -d src-tauri/target/android-jvm-check
javac -classpath src-tauri/target/android-jvm-check -d src-tauri/target/android-jvm-check scripts/android/AndroidContracts.java
kotlin -classpath src-tauri/target/android-jvm-check AndroidContracts
```

The expected result is `Android Kotlin lifecycle contracts passed: 55 assertions (mock Android/native only)`. The test takes about 12 seconds because it exercises the production timeout. It checks ownership of the requested port, rejection of a second start, cleanup after invalid ports, preservation of ownership when native stop fails, idempotent fd close, revoke, stale generation callbacks, cancellation, service failure, timeout and VPN permission paths. A descriptor in the fixture is a logical token: it never closes a process/OS descriptor.

## Android API compilation and JNI descriptors

Also compile all four real Kotlin files against an installed Android platform `android.jar`, then inspect the resulting jar with `javap -s`. JVM mocks do not prove Android API compatibility. The required static descriptors are:

| Class | Method | Descriptor |
| --- | --- | --- |
| OttoOtter | start | (Ljava/lang/String;I)I |
| OttoOtter | stop | ()V |
| OttoOtter | isActive | (I)Z |
| OttoVpn | requestStart | (Landroid/content/Context;)I |
| OttoVpn | stop | (Landroid/content/Context;)V |
| OttoVpn | isActive | ()Z |

These checks do not validate an APK on a device, native Otter behavior, two independent exits, kernel fd inheritance at runtime, macOS resources in a built application, IPv6 routing, or actual system revoke delivery. Android deliberately rejects multiple Otter nodes until native multi-handle support has passed two-exit acceptance testing.
