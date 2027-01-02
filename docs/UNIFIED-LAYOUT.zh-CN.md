# 五层目录与网页 Mod 管理器

第一次运行请看[三步启动](../BYO-SETUP.zh-CN.md)。配套客户端支持 2.139.3 / 501、2.142.1 / 508。把 gateway、data 和 saves 放在同一级。可选的 config.toml 也放这里。

| data 中的目录 | 放什么 | 如何处理 |
|---|---|---|
| base | 配套底座 | 只读，别直接改原文件 |
| patches | 官方增量 | 按提供者的顺序和版本安装 |
| mods | 汉化、数值、界面修改 | 管理页开关和排序 |
| dlc | 新剧情、角色、玩法 | 启动时自动发现 |
| keys | 全局凭据与证书 | 只留在本机 |

网关依次读取 base → patches → mods → dlc。keys 单独提供凭据，不参与覆盖。需要专用媒体密钥的扩展可自带 keys 子目录，保留其相对位置。

## 我想修改数值

1. 检查路径形如 `data/mods/example/mod.json`，文件夹名应与清单 id 一致。重启网关，新发现的有效 Mod 默认启用，已手动关闭的保持关闭。
2. 进入本机网页控制面板，打开「Mod 管理器」。勾选后用上移、下移排序。同一行的同一字段发生冲突时，靠下的修改生效。不同字段可以同时保留。共享图集的重名冲突需要制作方授权，不能靠排序解决。
3. 查看高亮提示并保存。重启游戏加载新主表。开关和顺序保存在根目录 `config.toml` 的 `[mods]` 下，无需手改。取消勾选可以撤回修改，已结算的消费与奖励仍然保留。

旧版没有 `[mods]` 时会读取 `data/mods_order.json`。首次在网页保存成功后，网关把顺序写入 `config.toml`，旧文件保留作为备份，后续只以 TOML 为准。新安装无需创建 JSON。若手动编辑了配置，请刷新网页再保存，避免覆盖修改。

例如，下面的写法表示先启用 `example-a`，再加载 `example-b`（目前关闭）。同一字段以最后启用的修改为准。

```toml
[mods]
order = [
    { id = "example-a", enabled = true },
    { id = "example-b", enabled = false },
]
```

## 我想增加玩法

公开版默认加载已安装的万华镜和无记名回廊，跳过 `data/dlc/fsn`。要启用 FSN，请先停服备份 `saves`，装齐扩展和匹配的组合，在根目录 `config.toml` 的 `[dlc]` 下设置 `fsn = true`，再重启网关和游戏。关闭时改为 `false`。已经依赖扩展的存档需要恢复匹配的扩展才能加载。

例如中文懒狗与超懒狗共用 `data/dlc/kaleidoscope-gate/combined/zh_CN/offline_boosted/` 下的组合。只开回廊时需要 `nameless-corridor/native/overlay.json`，同时启用 FSN 时需要 `fsn+nameless-corridor/native/overlay.json`。两种组合可并存。请保留清单引用的配套文件，不要直接改名复用另一套组合。

每个扩展一个文件夹。入口模块放在 `data/dlc/kaleidoscope-gate`，无记名回廊放在 `data/dlc/nameless-corridor`。外置剧情和从者扩展与它们平级。需要多个包的组合请一次装齐。切换扩展前停服备份 saves。存档依赖的扩展不要随意移除。

## 经济档怎么选

| 档位 | 常规推荐保底 | 经验强化大成功 / 极大成功 |
|---|---|---|
| 原版 | 330 抽分组 | 主表原值 |
| 懒狗 | 110 抽跨池 | 两项各为主表原值的 5 倍 |
| 超懒狗 | 110 抽跨池 | 50% / 40% |

默认超懒狗，常规限定池 SSR 从者合计 10%，适用主线与自由关卡首通分别 30 石、60 石。正数固定再临、技能、追加技能升级和灵衣素材每种 1 个，QP 和硬币保留原值。数值 Mod 可能改变上述效果。

## 制作方附注



启用新版目录时，将入口放在 data/dlc/kaleidoscope-gate，各故事扩展与它平级。只使用入口时读取 standalone/<语言>/<经济档>/overlay.json。组合包读取 combined/<语言>/<经济档>/<按目录名排序后以 + 相连的模块>/native/overlay.json。两个路径都相对于入口目录。每个组合只提供一份最终 native。保留各模块的 dlc.json、故事目录与可选 keys。不要再把 reader 或入口挂到 base，也不要让旧 native 同时生效。缺少对应组合时，启动检查会提示语言、经济档和模块。更改装载组合前先准备相应制品，再执行 lsg-server config.toml --check-layout。

制作方可用 scripts/layered_atlas.py 的 compile_routes 装配两条共享路由。每层提供 layer、唯一 id 与 routes。每个路由下声明有序的 [Sprite 名, SHA-256] 对。按 base、patches、mods、dlc 合并，同层依照输入顺序。替换授权单独列出 [路由, 名称, 原所有者, 新所有者]，重复、未授权、未使用授权均拒绝。提供器负责 render 和 names，缓存按计划摘要和产物摘要双重绑定。编译器重读最终名称，拒绝缺失、多余或重复项。示例见 scripts/test_layered_atlas.py。索引和媒体清单须以最终文件重新计算。不要从网页 Mod 直接替换已挂载的共享图集。

## 自动加载和手动关闭

只安装可信来源的扩展。把文件夹直接放到 `data/mods/` 或 `data/dlc/` 后重启。除公开版 FSN 外，新发现且通过校验的内容默认开启。手动关闭优先。Mod 按已保存的顺序加载，新项目按目录名追加。要关闭某个 DLC，用文件夹名作为开关，已有 `[dlc]` 时直接修改其中的行。

```toml
[dlc]
kaleidoscope-gate = true
nameless-corridor = true
fsn = false
```

组合资源不匹配时，网关优先选用能通过校验且包含更多已启用扩展的组合。关闭万华镜也会停用依赖它的入口。可用 `--check-layout` 查看 `dlc`、`skipped_dlc`、`mods` 和 `skipped_mods`。坏包不会自动删除。若存档依赖某个扩展，请恢复对应版本后再进入游戏。
