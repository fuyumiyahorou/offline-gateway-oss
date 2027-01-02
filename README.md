# Local State Gateway v1.0.0

[中文安装指南](BYO-SETUP.zh-CN.md) · [English setup](BYO-SETUP.md) · [五层目录和 Mod](docs/UNIFIED-LAYOUT.zh-CN.md) · [授权边界](COMPATIBILITY-AND-NON-AFFILIATION.md)

这是独立开发的开源离线网关。BYO 表示自备有权使用的客户端、兼容数据和密钥。公开 ZIP 提供程序、工具和说明，Android 附件是伴侣。两者都不含游戏客户端、游戏数据、存档或私人扩展。

## 第一次使用

公开版默认加载已安装的万华镜和无记名回廊，跳过 `data/dlc/fsn`。要启用 FSN，请先停服备份 `saves`，装齐扩展和匹配的组合，在根目录 `config.toml` 的 `[dlc]` 下设置 `fsn = true`，再重启网关和游戏。关闭时改为 `false`。已经依赖扩展的存档需要恢复匹配的扩展才能加载。

1. 新建一个运行目录，在里面建 `gateway`，把 Windows ZIP 解压进去。确认能直接看到 `gateway/Start-BYO.cmd` 和 `gateway/lsg-server.exe`。
2. 将配套的 `data` 放在 `gateway` 旁边。当中应有底座 `base` 和凭据 `keys`。官方热更放 `patches`，修改放 `mods`，扩展放 `dlc`。存档由网关在同级的 `saves` 管理。
3. 双击 `Start-BYO.cmd`，等待服务就绪，再打开配套客户端。支持 2.139.3 / 501 与 2.142.1 / 508。默认超懒狗，无需填写路径。想切换规则，参见[一行配置](config.unified.example.toml)。

要改数值，打开本机管理页的「Mod 管理器」，勾选、排序、看冲突、保存，再重启游戏。想加玩法，把完整扩展文件夹放到 `data/dlc`，重启网关。扩展可以自带 `keys`。万华镜之门集中提供主线重玩、历史活动、纯剧情阅读、无记名回廊和外置剧情入口，各项以安装内容为准。

升级前停服并备份整个运行目录。不要用别人的存档或空白目录覆盖自己的 `saves`。

## Development

Build from source with `cargo build --locked --release`. See [story extensions](docs/STORY-DLC-SPEC.md) and [corridor development](docs/CORRIDOR.md).
