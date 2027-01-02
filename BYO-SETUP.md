# Run Local State Gateway v1.0.0

[中文指南](BYO-SETUP.zh-CN.md)

1. Extract the Windows package into a folder called `gateway`. Place your compatible, lawfully supplied `data` folder beside it. The ZIP and companion do not include a game client, private data, keys or saves. Supported client builds are 2.139.3 / 501 and 2.142.1 / 508.
2. Keep `data/base` read-only. Add official updates under `patches`, modifications under `mods` and complete expansions under `dlc`, all within `data`. Global credentials belong in `data/keys`. Expansion-local media keys can live in the expansion’s own `keys` folder. Install the matching shared atlas for the selected language, rules and expansion set.
3. Run `gateway/Start-BYO.cmd`. Open the local panel and use Mod 管理器 to enable, reorder and review conflicts. Later mods win when editing the same field. Save and restart the client. Saving writes the order and switches to `[mods]` in the root `config.toml`. Without that section, the gateway reads the legacy `data/mods_order.json`. The old file is kept for rollback.
4. The optional root `config.toml` defaults to `economy = "超懒狗"`. Other choices are `原版` and `懒狗`. To inspect data run `gateway/lsg-server.exe --root . --check-byo` and `gateway/lsg-server.exe --root . --check-layout`. Keep the entire `saves` tree together and back it up with the server stopped.

The five-layer layout discovers the installed gate and corridor by default. The optional `fsn` module is off unless `fsn = true` is set under `[dlc]` in the root `config.toml`. Stop the gateway and back up saves before switching. Install the exact combined assets for the enabled set. A save that references this expansion requires it to be enabled again. Restart the gateway and client after changes.

## Source builds

Use `cargo build --locked --release` from the checkout. The release packaging script is `scripts/package_clean_release.ps1`. See [story tools](docs/STORY-DLC-SPEC.md) and [corridor tools](docs/CORRIDOR.md).

## Build the Android companion APK

Use the source checkout on Windows with PowerShell 7, a current stable MSVC Rust toolchain, Visual Studio C++ build tools and Windows SDK, JDK 21 on PATH, Android SDK Platform 36, Build-Tools 36.0.0 and NDK 28.2.13676358. The target is ARM64 Android 9 or later. The host starts and stops the local Rust server and imports one private profile. It has an independent package ID and no client or third-party assets.

Run from the workspace root. Set the SDK path to the actual SDK Manager location. For a fresh Cargo cache on a network-enabled build machine, first run `cargo --config net.offline=false fetch --locked`. Otherwise supply the matching cache. Use the installed platform directory name in place of android-36.1 if needed.

```powershell
$env:ANDROID_HOME = "$env:LOCALAPPDATA\Android\Sdk"
$env:ANDROID_NDK_HOME = "$env:ANDROID_HOME\ndk\28.2.13676358"
Get-ChildItem "$env:ANDROID_HOME\platforms" -Name
rustup target add aarch64-linux-android
pwsh -NoProfile -File .\android\Build.ps1 -Platform android-36.1 -Offline -Demo
pwsh -NoProfile -File .\android\Build.ps1 -Platform android-36.1 -Offline
```

The script builds the Rust executable, compiles Java, packages, aligns and verifies a locally signed APK. Install `dist/local-state-gateway-arm64-demo.apk` on your device or emulator. Tap **Test native gateway** and expect **Native test passed**. The regular build is `dist/local-state-gateway-arm64.apk` with ID `org.example.localstategateway`. The demo adds `.demo`. Each has its own storage. Stop one before using the other.

For an end-to-end demo, use Python 3.11+ and OpenSSL 3. Omit the final option if OpenSSL is on PATH.

```powershell
cargo build --locked --offline --release --bin lsg-server
python .\android\demo.py .\dist\demo.zip --openssl openssl
```

Copy the ZIP to Downloads. In **Local State Gateway Demo**, choose **Import trusted profile ZIP**, select it, wait for **Profile ready**, then use **Start** and **Stop**. The private demo contains generated credentials and a seven-day self-signed certificate. Never share it. Use a new output name for each run.

Only import trusted self-prepared mobile profiles. Import is one-time, with a limit of 65,536 entries and 8 GiB expanded. Keep config.toml, private-tls.json and all referenced files at their relative paths from the ZIP root. Omit admin.key, which the app generates. Bind to 127.0.0.1, use game_port 8893 and companion_port 8894, omit tls_port for HTTPS on 8893, enable business with a runtime_pack and set assets.micro to true. Supply compiled SQLite routes, an encoded index and an overlay directory. Restrict TLS address and peers to 127.0.0.1 and omit the companion TLS listener. See android/demo.py for a working example. Desktop data requires separate preparation.

The default test key in `$HOME\.android\lsg-local.p12` uses a public password. For persistent use, create your own key once and specify it from the first install. Back it up outside Git. Reuse it for upgrades. The script reads the server version from Cargo. It maps 0.2.2 to versionCode 19 and 0.2.3 to 20. Rebuilds keep the same code. Omit -VersionCode for public builds. If a custom build used a higher code, keep specifying a value above the installed code until the automatic value catches up. A signature mismatch requires the original signing key to preserve data.

```powershell
keytool -genkeypair -keystore "$HOME\lsg-private.p12" -storetype PKCS12 -alias gateway -keyalg RSA -keysize 3072 -validity 10000 -dname "CN=Local Gateway"
pwsh -NoProfile -File .\android\Build.ps1 -Platform android-36.1 -Offline -KeyStore "$HOME\lsg-private.p12"
```

## Incremental Android asset sync

Use a trusted kit for the installed package and signing key. The generic host backs up the profile's state directory. Keep the client closed and the gateway stopped. Connect one authorized USB device and keep it unlocked. Install PowerShell 7 and Android SDK Platform-Tools. Extract the complete kit and run `Sync-Assets.cmd`. Use `Sync-Assets.ps1 -DryRun` for a local file check or specify `-Serial` and `-Adb` for a particular device and tool.

The script updates the APK in place if needed, exports the state tree to `$HOME\LocalGatewayBackups`, verifies every SHA-256 digest, pushes only pending assets and checks state again. Keep backups private. Repeating the operation still backs up state. Do not uninstall, clear data or change profiles. On an unexpected baseline, obtain the matching kit. Files are replaced individually, so after interruption leave the service stopped and rerun the same kit before starting it.

For kit builders, add `-AssetManifest path\to\asset-sync.tsv` to the Android build command, bump the Cargo release version and reuse the installed signing key. Each UTF-8 row has three tab-separated fields in order, old lowercase SHA-256 (or a dash for an absent file), new lowercase SHA-256 and relative path. Use only bin, txt and sqlite files under assets/ or input/assets/. Package the resulting signed APK as companion.apk beside Sync-Assets.ps1, Sync-Assets.cmd and the matching relative asset tree. The APK pins the manifest. For the demo, pass `-Package org.example.localstategateway.demo` to the PowerShell script. See the [worked demo](BYO-SETUP.zh-CN.md#手机资源一键增量同步). Never commit private kits.

New valid subfolders under `data/mods` and `data/dlc` load automatically on restart, except for FSN. Explicit switches take priority. Under `[dlc]`, use the folder name as a boolean key. Invalid modules and unavailable combinations are skipped. Review `--check-layout` for skipped entries. Always back up saves before changing dependencies.
