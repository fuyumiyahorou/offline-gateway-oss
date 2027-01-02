# Local State Gateway

For automatic module discovery, see the [unified layout guide (Chinese)](docs/UNIFIED-LAYOUT.zh-CN.md) and [minimal configuration](config.unified.example.toml). Existing full configurations remain supported.


[简体中文 · Windows 新手安装与启动](BYO-SETUP.zh-CN.md) | [English · BYO setup](BYO-SETUP.md)

[手机资源增量同步](BYO-SETUP.zh-CN.md#手机资源一键增量同步) · [USB asset sync](BYO-SETUP.md#incremental-android-asset-sync)

[Android companion source](android/) · [构建手机伴侣 APK](BYO-SETUP.zh-CN.md#构建-android-手机伴侣-apk) · [Android build guide](BYO-SETUP.md#build-the-android-companion-apk)

A local Rust workspace for offline protocol research and persistent simulations.
Start with [BYO setup](BYO-SETUP.md) for an isolated synthetic run or your own compatible data.
The [scope statement](COMPATIBILITY-AND-NON-AFFILIATION.md) describes distribution boundaries.

| Crate | Responsibility |
| --- | --- |
| lsg-json | Stable serialization |
| lsg-config | TOML, mount validation and loopback defaults |
| lsg-crypto-codec | Injected keys, framing, streaming, signatures and cache deltas |
| lsg-assets-master | Projected records, glossary, asset routing and index generation |
| lsg-store | SQLite WAL, transactional outbox, snapshots and append-only audit |
| lsg-server | HTTP, TLS, companion, account state, simulation and local synchronization |

The committed workspace uses offline Cargo resolution. With the locked dependencies cached, run

```powershell
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --workspace --release
```

The tests generate their own records and databases. Keep private profiles outside this checkout.
The original code and synthetic fixtures are distributed under the [MIT license](LICENSE).

## Kaleidoscope Gate

The [overlay builder](docs/STORY-DLC-SPEC.md#kaleidoscope-gate) includes
30 original GPT-generated menu and year banners in `assets/gate`.
Use your own base resources and provider to build a matching overlay.
Reading a story leaves historical progress untouched. Finishing a family
retires its pickups independently until it is reset or explicitly reopened.
