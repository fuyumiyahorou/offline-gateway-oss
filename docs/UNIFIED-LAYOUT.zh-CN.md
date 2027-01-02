# 统一目录快速上手

## 玩家只需做三步

1. 新建一个运行目录。把程序放进 `gateway`，把自己有权使用的配套数据放进 `data`。程序发布包不含数据、证书或存档。
2. 双击 `gateway/lsg-server.exe`。有本地 `data/base` 时可以省略配置文件，默认中文、超懒狗。已在使用长配置的玩家仍按原方式指定配置文件启动。
3. 更新前先退出游戏、停止网关并备份整个 `saves`。只替换需要更新的程序或模块。别把新包直接覆盖到旧模块上，整目录移出后再放入新目录，防止旧资源混进来。

```text
运行根目录/
├── gateway/        程序、启动脚本、可选安装包
├── data/
│   ├── base/       一份只读底座
│   ├── patches/    每个补丁一个子目录
│   ├── mods/       每个 Mod 一个子目录
│   ├── mods_order.json  网页面板保存的开关和顺序
│   ├── dlc/        每个扩展一个子目录
│   └── keys/       个人密钥和证书
├── saves/          玩家自己的持久数据
└── config.toml     可选，UTF-8 文本
```

切换规则时使用 [短配置](../config.unified.example.toml)，例如只写一行 `economy = "懒狗"`。旧式 [长配置](../config.example.toml) 继续使用原有路径，别把两种写法拼在一起。

| 显示名称 | 旧标识 | 读取的底座档 |
|---|---|---|
| 原版 | canonical | canonical |
| 懒狗 | offline_boosted | offline_boosted |
| 超懒狗 | private_boosted | offline_boosted |

超懒狗在增强底座上运行。常规限定池从者五星、四星、三星分别占 10%、30%、20%，对应推荐占总概率 8%、21%、2%（有对应推荐分组时）。礼装分别占 12%、24%、4%。跨池共享 110 抽保底。强化大成功、极大成功、普通分别占 50%、40%、10%。适用章节的主线与自由任务石头奖励为 30、60。再临、技能、追加技能升级和灵衣的固定正数素材改为 1，QP 和硬币解锁按原值。

## 检查和排错

在运行根目录打开 PowerShell，运行以下只读检查。它不会监听端口或创建玩家进度。

```powershell
./gateway/lsg-server.exe --root . --check-layout
./gateway/lsg-server.exe --root . --check-byo
```

第一条显示规则、已配对槽数、补丁顺序、扩展指纹、目录、阅读关数量及附属池。第二条检查数据和标签。若提示存档依赖原扩展，请装回同一标识、同一组编号的完整扩展。不要清空槽位。换语言或底座后，若出现指纹不匹配，请向制作方索取配套版本。旧槽位的热库、审计库分别在 `saves/saves/slot-N.sqlite`、`saves/audit/slot-N.sqlite`，保留完成标记和其余伴随文件。

## 开发者和数据制作方

开发目录可只保留本地密钥、增量、扩展和测试副本。用 `data_base` 指向包含 assets 和 runtime 的共享只读底座，路径相对于配置文件，也可使用绝对路径。不要指向正在写入的数据库。存档始终位于本运行根目录的 saves 下。多实例应分配不同的本机端口。

```toml
economy = "超懒狗"
data_base = "../shared/base"
language = "zh_CN"
[network]
game_port = 36471
companion_port = 36472
```

- 底座需要 `runtime/<底座档>-<语言>/runtime_master.sqlite`、`assets/<语言>/<底座档>/AssetStorage.txt` 和同目录的 `routes.sqlite`。公共资源使用 `assets/d713`、`assets/overlay`、`assets/banners`。语言可用 zh_CN、ja_JP。配套的 patch.gz、glossary.json、bootstrap-template.private.json、ort-reset-model.private.json 放在 runtime 下。
- layout.toml、labels.json、cache_keys.json、historical_windows.json 放在 base 下。开发目录可在 data 下提供同名文件优先使用。layout.toml 可设 index_route、index_header、script_origin、labels_sha256、historical_events（默认开启）、micro。labels_sha256 应为本地原文件字节的 SHA-256 小写十六进制。请勿提交真实输入。
- data/keys 可放 master.hex、material.hex、admin.key 和 private-tls.json 及其引用的证书、私钥。按协议提供所需的密钥，自动发现不会创建缺失的密钥。移动端仍需使用配套微型数据与 TLS 配置，目录检查不能替代安装验收。
- `data/dlc/fsn` 内放 `fsn-complete-trilogy/dlc.json` 及配套剧情、`native/overlay.json` 及素材、`expansion/fsn-complete-trilogy/manifest.json` 及其增量与媒体。共享图集列出的其他剧情包必须一起提供。一次只加载一套合并原生图集。额外目录不应放在扫描区。制作时用独立批准的 SHA256.json 摘要，运行 `python scripts/stage_verified.py 来源目录 摘要 --output 新目录`，仅输出清单内文件。不要从待检查目录自行取得批准摘要。
- 所有模块均在启动时加载。停止程序后移出整个补丁目录即可撤回投影。投影回退不会撤销已经写入玩家存档的交易。

### 怎样安装和撤回 Mod

网关依次读取只读底座 `base`、官方热更 `patches`、玩家修改 `mods` 和万华镜之门扩展 `dlc`。第五个目录 `keys` 单独提供凭据。使用外部 `data_base` 时，其他目录仍放在本机的 `data` 下，无需再复制底座。

1. 退出游戏。把可信的 Mod 文件夹放到 `data/mods`，检查路径形如 `data/mods/example/mod.json`，文件夹名必须与清单 id 相同。第一次发现的 Mod 默认关闭。
2. 登录网关控制面板，打开「Mod 管理器」。勾选需要的项目，用上移和下移调整顺序。两项改了同一行同一字段时，列表靠下的生效。不同字段各自保留。扩展自己的字段和资源在最后加载。
3. 检查冲突提示后保存，重新启动游戏读取主表。撤回时取消勾选、保存并重启游戏。纯覆写只存在于内存视图，关闭后恢复下层值。已经结算的奖励和消费会保留。移除含新增行的 Mod 前先备份存档并检查依赖。
4. 保存失败时，检查目录名、文件路径、主键和数据版本。若手动改坏清单导致启动失败，停服后将该目录移到扫描区外。更换热更包或 DLC 后重启网关。

扩展可在 `data/dlc/<id>/keys/hca-key.json` 放自己的音频制作密钥，缺少该文件时回退到 `data/keys/hca-key.json`。已打包媒体无需重新编码。独立目录不能替换网关的管理、传输或主表凭据。请勿分享密钥。

### 制作字段补丁

[两个示意清单](examples/mods/)使用虚构表名。请按自己的底座填写真实主键和字段。清单为 UTF-8 JSON，必填 `id`、`name`、`version`、`author`、`description`，下列三项可省略。

- `table_patches` 为数组，单项如 `{"table":"mstDemo","key":{"id":7},"set":{"cost":3}}`。复合主键必须完整且统一，例如 `{"skillId":8,"lv":2}`。每次只能命中一行。数组字段整体替换。新增行需填 `"insert":true`，使用未占用的 1950000000 至 1959999999 整数 id 并补全字段。主表改动无法自动生成新的战斗模型或卡池逻辑。
- `asset_overrides` 如 `{"/AssetStorages/Android/example.bin":"art/example.bin"}`。文件相对当前 Mod，提供客户端能读取的成品字节及配套索引。普通图片不会自动转换成游戏资源包。
- `economy_override` 如 `{"large_success_rate":400}`。大成功和极大成功分别用 `large_success_rate`、`super_success_rate`，单位为千分之一。省略的值沿用当前预设或前一个 Mod，两者总和不能超过 1000。

面板向 `/api` 发送已认证的 POST。用 `mods` 获取清单，用 `mods_preview` 预览，用 `mods_save` 保存。后两者携带最新 `revision` 与完整 `order` 数组，每项含 `id`、布尔值 `enabled`。保存另需 `confirm: true`。其他窗口保存后应重新读取清单。

### 补丁协议

每个非隐藏目录放一份 patch.json。按 order 从小到大，同序按 id 升序。以下为示意结构，需换成本地存在的表、正整数行号和真实摘要。

```json
{
  "id": "demo-01",
  "order": 10,
  "base_pin": "<runtime_master.sqlite 的 SHA-256>",
  "master_delta": {"mstExample": [{"id": 7, "priority": 2}]},
  "asset_overlay": {"/AssetStorages/Android/example.bin": {"file": "example.bin", "sha256": "<文件 SHA-256>"}},
  "summon_delta": []
}
```

后三项至少一项非空。主表按唯一 id 合并字段，同字段以后层为准。新增行须完整，复合分组和预生成战斗模型更改需重制底座。卡池按 gacha_id 整项替换，沿用底座 Pool 结构，包含 variant_key、pickup_target_svt_id、category_weights、cards。独立池还需对应主表及开放条件。路由为精确路径，内容按原始字节送出，新增资源的客户端索引由制作方配套。禁止覆盖已挂载扩展的路由和保留编号。只安装可信来源的补丁。

### 自动化复验

`python scripts/verify_unified.py 网关路径 隔离测试根目录 外部主库路径` 只用于停服后的可丢弃副本。测试根目录需有空文件 .disposable-test，子目录 patchcase 放含资源路由的补丁、无 DLC，case 放完整三段式扩展和已有依赖的测试存档。各自用短配置指向同一外部主库所在底座。脚本临时改名并复原测试模块，断言补丁回退、卸载拒绝、复挂成功及主库和存档哈希不变。禁止在玩家目录运行。

### 原生阅读补充包

完整图集可另外提供纯剧情阅读。制作方在 AssetStorage.txt 同级目录下建立 reader/<原生 overlay.json 的 SHA-256>/，放入 reader.json 和重新合成的三个资源文件。清单以 native 绑定原始清单摘要，gate 保存阅读目录，gate_labels 提供 24 个标签，bundles 只允许横幅、脚本 01 和脚本列表，必须逐个提供新摘要。原 DLC 文件无需改动。无扩展时可使用同级 gate-art 下的独立阅读包。更换底座或图集后应重新生成，并用 --check-layout 核对 readers 数量。

## 独立入口及共享图集

启用新版目录时，将入口放在 data/dlc/kaleidoscope-gate，各故事扩展与它平级。只使用入口时读取 standalone/<语言>/<经济档>/overlay.json。组合包读取 combined/<语言>/<经济档>/<按目录名排序后以 + 相连的模块>/native/overlay.json。两个路径都相对于入口目录。每个组合只提供一份最终 native。保留各模块的 dlc.json、故事目录与可选 keys。不要再把 reader 或入口挂到 base，也不要让旧 native 同时生效。缺少对应组合时，启动检查会提示语言、经济档和模块。更改装载组合前先准备相应制品，再执行 lsg-server config.toml --check-layout。

制作方可用 scripts/layered_atlas.py 的 compile_routes 装配两条共享路由。每层提供 layer、唯一 id 与 routes。每个路由下声明有序的 [Sprite 名, SHA-256] 对。按 base、patches、mods、dlc 合并，同层依照输入顺序。替换授权单独列出 [路由, 名称, 原所有者, 新所有者]，重复、未授权、未使用授权均拒绝。提供器负责 render 和 names，缓存按计划摘要和产物摘要双重绑定。编译器重读最终名称，拒绝缺失、多余或重复项。示例见 scripts/test_layered_atlas.py。索引和媒体清单须以最终文件重新计算。不要从网页 Mod 直接替换已挂载的共享图集。
