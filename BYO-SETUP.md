# Run Local State Gateway

For automatic module discovery, see the [unified layout guide (Chinese)](docs/UNIFIED-LAYOUT.zh-CN.md) and [minimal configuration](config.unified.example.toml). Existing full configurations remain supported.


[Build the Android companion APK](#build-the-android-companion-apk) from a source checkout.

Choose a disposable synthetic profile first. For private use, create a separate directory outside the checkout, copy `config.example.toml` to `config.toml` there, and follow the input checklist. All relative paths in the configuration resolve beside that file. Use UTF-8 without a byte order mark and avoid parent traversal.

## 1. Build and test without external data

Use a Rust 2024 toolchain with rustfmt and Clippy, a native C toolchain, and a Cargo cache populated for the committed lockfile. The workspace selects offline mode. An empty cache needs an independently provisioned dependency mirror or cache before these commands will work. A binary release can skip compilation.

```powershell
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --workspace --release
cargo build --offline --locked --release --bin lsg-server
$server = (Resolve-Path .\target\release\lsg-server.exe).Path
```

From an extracted Windows package set `$server = (Resolve-Path .\lsg-server.exe).Path`. Run the following with a new directory and no LSG environment overrides.

```powershell
& $server --init-synthetic .\sample
& $server .\sample\config.toml --check
if ($LASTEXITCODE -eq 0) { & $server .\sample\config.toml }
```

The initializer refuses to replace an existing directory. It creates random local keys, a tiny source master, a format 3 pack, one resource and a TSV. This profile serves HTTP only. In another terminal run `Invoke-RestMethod http://127.0.0.1:8893/healthz` and check `business_ready`. Stop the process with Ctrl+C before checking or restarting the same profile.

The test suite builds larger synthetic models for signed registration, invalid signatures, a draw at the guarantee boundary, claims, exchange, battle entry, restart, encrypted settlement and snapshot restoration. The starter profile intentionally has no populated campaign or draw pools.

## 2. Prepare private inputs

Keep private files readable only by the instance owner. Reserve a writable `state` tree separate from the read-only `input` tree. The example starts with no accounts. Registration publishes hot and cold SQLite files with a completion marker. Keep those files together and give only one running instance access to the state tree. Existing slots must use matching pairs and their markers.

### Codec

Choose one source per value. Hex text has no leading prefix or internal spaces.

| Value | Bytes | Hex digits | File option | Environment override |
| --- | ---: | ---: | --- | --- |
| `codec_master_key` | 32 | 64 | `key_file` | `LSG_CODEC_MASTER_KEY` |
| `codec_material_hex` | 64 | 128 | `material_file` | `LSG_CODEC_MATERIAL_HEX` |

Uncomment the two file options in `[codec]` and provide the corresponding hex files. Alternatively use the named inline options in the private TOML, or supply environment values. Environment values win. Declaring both the inline and file options for one key is an error. Restart after changing keys or row definitions. Use a fresh cache when changing profiles or keys.

Uncomment `cache_keys` to supply a JSON object mapping each table to its ordered identity fields. A minimal example is `{"userItem":["userId","itemId"]}`. Supply your complete mapping for row deltas. Tables without a usable unique index fall back to replacement. No production keys or complete row registry are bundled.

### Master, profiles and optional projections

* Put a compatible `runtime_master.sqlite` in `input`. Set `business.runtime_pack` to the containing directory. Preserve associated wire files from the same build. The reader expects a format 3 records database with a matching language, economy and history flag. A generic SQLite export cannot stand in for this model.
* Match `language.profile` and `business.economy` to pack metadata. `ja_JP` selects source records. `zh_CN` selects the corresponding text projection. Enable `historical_events` only when the pack has history metadata. The pack must contain the needed battle, story, shop and pool records. Missing models cannot be reconstructed from credentials.
* For a source build, omit `runtime_pack`, supply `assets.master` as a MessagePack table map and set the optional model paths in the example for the features in use. Alternate-language source builds require a gzip JSON patch with schema `lsg-master-text-field-patch-v1`, matching `master_sha256`, `table_key_policy` and keyed `tables`. Run `& $server .\config.toml --build-runtime-pack .\compiled` with a fresh destination. Then set `runtime_pack = "compiled"` in the business section. The synthetic initializer demonstrates this build path.
* The alternate projection requires a glossary JSON file. Use an empty object if no overrides are needed. For example, `{"voice_aliases":{"101":"Sample alias"}}` maps a decimal voice ID to an alias for the three display fields on matching conditional rows. Use **Reload glossary** in the companion after updating the file. Keep placeholder sequences intact.
* Optional `byo.labels` is a startup JSON dictionary, for example `{"Resource run A":"Practice","Login bonus":"Welcome"}`. It also maps neutral model tags when older datasets use different identifiers. Review calls to `byo::label` when importing such models. Set `byo.script_origin` to the origin recorded in narrative metadata when required. This value is used for comparisons. `network.webview_origin` controls local webview URLs. For clients that embed an older origin in a page path, add `webview_aliases = ["https://legacy.invalid:8893"]` under `[network]`, replacing the example with the exact origin. Aliases only match local paths. They never fetch a URL or expand `allowed_hosts`.
* The optional history file contains integer triples such as `[[101,1,42]]`. Each identifier and phase pair must be unique. Missing files yield an empty schedule. A configured labels file must exist. Restart for changes to either file.

The local WebView page at `/webview/userpolicy/index.html` explains offline use and save handling in Simplified Chinese. It does not reproduce third-party terms or record consent. The server accepts only the configured origin for absolute WebView wrappers and never fetches the embedded URL.

For clients that require a named error flag on the transfer information screen, add a `serviceError` entry to the labels dictionary. Its value is the additional field name. The standard fields remain available. This option does not migrate accounts.

### Assets

Put only distributable local payloads under `input/assets`. Use `input/asset_index.tsv` with two tab-separated columns. The following example expects `input/assets/sample.txt`.

```text
route	file
/AssetStorages/Android/sample.txt	sample.txt
```

Routes start with a slash and are unique. File paths are relative to the mount. Overlays are checked in order before the base. Missing TSV payloads and paths escaping the mount are rejected. Keep keys and state outside every asset mount.

With a TSV and no `input/index.wire`, startup generates an encoded index in the cache. For a protocol with its own metadata, supply the matching encoded index and set `codec.index_header` to the exact header prefix including the final comma. The HTTP route map and the encoded index must describe the same assets.

## 3. Configure local TLS and start

The private template uses HTTP on 8893, the loopback companion on 8894 and TLS on 8895. Supply a matching PEM certificate and unencrypted private key with the intended host and IP in the certificate's subject alternative names. For an isolated profile, run the following from its directory using PowerShell and OpenSSL.

```powershell
New-Item -ItemType Directory -Path tls -ErrorAction Stop
openssl req -x509 -newkey rsa:2048 -nodes -days 30 -subj "/CN=localhost" -addext "subjectAltName=IP:127.0.0.1,DNS:localhost" -keyout tls/local.key -out tls/local.pem
```

Save this JSON as `private-tls.json` beside `config.toml`.

```json
{"address":"127.0.0.1","peers":["127.0.0.1"],"certificate":"tls/local.pem","key":"tls/local.key"}
```

For HTTP only, remove the TLS settings file, comment out `tls_port` and set the webview origin to `http://localhost:8893`. Keep the default loopback addresses and host list. To use the companion, create a private `admin.key` with at least 32 random characters beside the configuration, then open `http://127.0.0.1:8894/`. Use a separate secret for every purpose. By default, prepare an account password from an authenticated session before handing off an account. An explicit initial transfer password must have 4 to 12 ASCII letters or digits.

Run this block from the profile directory with the absolute executable path set earlier.

```powershell
& $server .\config.toml --check
if ($LASTEXITCODE -ne 0) { throw "Profile check failed" }
& $server .\config.toml
```

The check opens the runtime, acquires its writer lock, initializes local caches, validates codec configuration and the encoded index, loads routes and the master projection, and temporarily binds configured TLS. It can initialize existing account metadata and flush pending audit entries. Test on a private copy first. It cannot prove that external keys match every record or client.

Verify TLS from a second shell in the profile directory with `curl.exe --cacert tls/local.pem https://127.0.0.1:8895/healthz`. A busy runtime or port requires stopping the other instance or selecting a separate profile and ports. A profile mismatch requires matching pack metadata. A decoding failure calls for checking the input format, key sources and header together.

Optional peer synchronization uses `network.wireless_host`, the TLS port, a matching trust anchor at `tls/CA.pem` and a private shared `sync.key` containing 64 hex digits. Use only a peer and profiles you control. The explicit command is `lsg-server config.toml --wireless SLOT pull` or `push`. Back up both sides first. The synthetic suite requires no peer or mobile device.

## 4. Package a clean checkout

Windows packaging needs Git, PowerShell, Python 3.11 or newer, OpenSSL, the Rust documentation component and the cached archives for the full lockfile. Run `./scripts/package_clean_release.ps1 -Python python` from a clean commit. To include both optional exchange sweeps, set GATE_AUDIT_DB to the absolute path of your compiled runtime_master.sqlite before packaging. The tests open it read-only. The script runs all gates and an isolated HTTP and TLS smoke test before publishing under `dist`. It inventories the locked graph, distinguishes active Cargo artifacts from inactive packages, checks archive digests, and records the source commit, toolchain, gate results and file hashes in `RELEASE-MANIFEST.json`. The archive excludes runtime profiles, logs and test data.

## Optional native story DLC on Windows

Stop the client and gateway. Back up `config.toml` and the entire `state` directory. Keep your configuration, `private`, `input`, `state` and `dlc` across binary upgrades. Releases do not include story or game assets.

If you see `unknown field persistent_flags`, build the gateway from source with persistent flag support. The v0.2.7 binaries lack this feature. Leave the pack intact.

Place your own pack beside the configuration under `dlc/example/story/` (containing `dlc.json` and `story.json`) and its matching overlay under `dlc/example/native/` (containing `overlay.json` and all bundles). Set these keys once in the existing `[business]` section before any `[[business.slots]]`. Native play uses the enabled gateway and matching `runtime_pack`. Web player `story_accounts` are optional here.

```toml
story_mounts = ["dlc/example/story"]
story_assets = "dlc/example/native"
```

Run `.\lsg-server.exe .\config.toml --check-byo` for mappings, then `.\lsg-server.exe .\config.toml --check` for the full mount. Start the gateway and check `/story-dlc/catalog` on its local HTTP game port for the mounted pack ID.

If you see `rebuild stale native overlay`, obtain or rebuild the overlay for the exact base index and all enabled native packs. Recheck after changing language, rules or assets. Never edit digests or overwrite base assets. To detach, exit the story, stop the service and restore the previous settings. Keep the state directory including `story-dlc/progress.sqlite`. Desktop mounts do not propagate to standalone Android companions.

## Story replay menus

Back up saves and assets, update the stopped gateway, then log in and return home. Eligible chapters without a round start automatically. Existing rounds are preserved. Reset clears replay progress for that chapter. Some chapters use lists or require a chapter deck or prerequisites.

Blank banners require a matching local atlas, storage manifest and route index. Restart the gateway and client after updating them. The executable contains no artwork.

Packs with both replay and event history group them under one terminal
entry without a reader or DLC. Import the complete matching pack and restart
both apps. With the optional artwork you will see Kaleidoscope Gate. Older
packs reuse the replay banner. Neither mode adds story chapters.

Pack authors can run `python scripts/story_overlay.py gate-art --gate-only`
with their own local atlas provider and the prepared menu textures. Put the
resulting `gate-art` directory beside the configured `AssetStorage.txt` and
include both in the local import. No player configuration or AVG scripts
are needed. Rebuild for each base index. Explicit `business.story_assets`
takes priority. Keep private overlays out of public releases.

The Windows archive includes 30 original banners under `assets/gate`. With your
own compatible resource provider, Pillow 10.1+ and msgpack, run
`python scripts/story_overlay.py reader --gate-master runtime_master.sqlite`
from the unpacked directory. Use a fresh output directory. Set
`business.story_assets` to that directory and restart the gateway and client.
Use the matching overlay for Android too. The APK alone cannot rebuild a
local atlas. See [the gate guide](docs/STORY-DLC-SPEC.md#kaleidoscope-gate).

Historical pickups close when all quests in the family are cleared. Reset
to replay. Reading a story leaves progress and pickups unchanged.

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
python .\android\demo.py .\dist\demo.zip --openssl "C:\Program Files\Git\usr\bin\openssl.exe"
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

## Check compatibility before importing saves

Run `lsg-server config.toml --check-byo` for a compiled business pack. It reads the pack metadata before opening any save or listener. The same binding checks run on startup. This command does not replace `--check` or gameplay tests.

From v0.1.9, keep your old labels, configuration and saves. No separate compatibility download is needed for supported packs. A configured file must exist and contain a flat UTF-8 JSON string dictionary. An empty object `{}` works too. With no overrides you can omit both `labels` and `labels_sha256`. Never copy [example values](labels.example.json) over working data.

The gateway uses explicit labels first, then reads the selected runtime database and bootstrap template, then uses neutral display text or inherited translations. It looks up items and reward cards by ID and derives support, formation, growth, chapter and drop identifiers from structured metadata. Keep `byo.script_origin` aligned with the original script origin, without a trailing slash. No file is rewritten.

Read the counts for user, inferred, default and missing. A default is allowed. Some templates lack a unique transfer-screen flag or workshop audit tag. Supply `serviceError` or `offline-local-workshop-v1` only if your client or audit requires an exact alias. A missing or conflicting required binding stops startup. Compare the first support override to `meta/battle → runtime → teaching_battles → models → npc_support → policy → offline_rule`, check the data version and restart after corrections.

### Verify a known-good labels file

If your pack provider supplies a trusted SHA-256 digest for the complete labels file, set `labels_sha256` in the same `[byo]` section as `labels`. Enclose the 64 hexadecimal characters in double quotes. Use this option only with a gateway that supports it. Older gateways reject unknown settings.

To inspect your local copy in PowerShell, run `(Get-FileHash -LiteralPath .\input\labels.json -Algorithm SHA256).Hash` from the gateway directory. Compare the result with the independent reference before using it. A digest calculated from an unverified file cannot confirm its contents.

Both startup and `--check-byo` compare the exact file bytes before loading the dictionary. Even formatting changes affect the digest. On mismatch, restore the matching file or obtain the updated file and digest together. Without this optional setting, existing packs keep their metadata checks.

#### Optional overrides for model and client identifiers

- `Expiry marker`
- `c-chapter_scale-user-confirmed-capability-v1`
- `chapter_scaleCapability`
- `offline-catalog-daily-multiple-chests-v1`
- `offline-intro-first-support-formation-v1`
- `offline-intro-first-support-v1`
- `offline-local-workshop-v1`
- `offline-main-chapter_scale-source-`
- `offline-pre-russia-starter-growth-v2`
- `offline-starter-first-native-np-unlock-v1`
- `serviceError`

Optional localized text keys

`Boss`, `Catalog changed`, `Challenge`, `Duplicate reward`, `Gear 3`, `Gear 4`, `Gear 5`, `Local rules`, `Local shop`, `Login bonus`, `New profile`, `No active battle`, `No battle to resume.`, `One use only`, `Resource run A`, `Resource run B`, `Restock token`, `Return to the title to refresh.`, `Series reward`, `Story reward`, `Supplies`, `Total reward`, `Unit 3`, `Unit 4`, `Unit 5`, `Use one token per reset.`.

Additional locale and fixture keys

`Boss alternate`, `Boss localized`, `Challenge alternate`, `Login bonus alternate`, `Series alternate`, `Total alternate`, `Temporary actor field`, `No active battle alternate`, `No battle to resume. alternate`, `Catalog changed alternate`, `Return to the title to refresh. alternate`, `Story reward alternate`, `Item <id>`.

This update uses the existing encounter catalog for seven personal battles and one transformation battle. It reconciles the aggregate item counts against the native enemy roles, without counting alternate forms twice. A separate group of four archived raids is restricted to one clear per account after the corresponding prerequisite. Shared repeat encounters stay closed. No save reset is required.
