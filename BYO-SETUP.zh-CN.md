# 超懒狗也能看懂的零配置五层目录指南

**只想在电脑玩？** 不需要 Rust。先准备 Windows ZIP、与客户端匹配的完整 BYO 数据包，以及你有权使用的客户端。2.139.3 / 501 和 2.142.1 / 508 都支持。伴侣 APK 不能代替游戏客户端。

## 三步启动

1. 建一个空文件夹作为运行目录。把 Windows ZIP 解压到其中的 `gateway`，把数据包里的 `data` 放到旁边。检查没有多套一层同名文件夹。
2. 找到 `gateway`，双击 `Start-BYO.cmd`。窗口先加载资料，看到网关已监听再进游戏。游玩期间保留这个窗口。
3. 打开已配置为连接这套网关的客户端。首次注册会创建存档。已有存档请先完整备份，确认客户端使用的是正确账号。

```text
运行目录/
├── gateway/        程序、启动器和使用说明
├── data/
│   ├── base/       只读基础数据
│   ├── patches/    官方热更
│   ├── mods/       汉化或数值修改
│   ├── dlc/        扩展玩法、故事、角色
│   └── keys/       本机凭据和证书，切勿分享
├── saves/          自动管理，升级时保留整个文件夹
└── config.toml     可省略
```

默认「超懒狗」。要改档，先关闭游戏和网关，在运行目录创建 UTF-8 文本 `config.toml`，只写下面一行。把引号内的文字换成「原版」「懒狗」或「超懒狗」。文件名末尾不能有 .txt。

```toml
economy = "超懒狗"
```

## 开关 Mod

退出游戏，保留网关运行。用浏览器打开网关的本机 Panel 地址，默认 `http://127.0.0.1:8894/`。需要登录时，只在本机管理页填写自己 `data/keys/admin.key` 的内容。打开「Mod 管理器」，选中要用的项，按上下箭头排序，查看冲突提示。点保存，等待刷新成功，再开游戏。要恢复默认值就取消勾选并保存。新增文件夹后请重启网关。开关和顺序由网页自动写入 `config.toml` 的 `[mods]`。旧 `data/mods_order.json` 在首次保存前继续生效，保存后保留为备份。

## 添加 DLC

公开版默认加载已安装的万华镜和无记名回廊，跳过 `data/dlc/fsn`。要启用 FSN，请先停服备份 `saves`，装齐扩展和匹配的组合，在根目录 `config.toml` 的 `[dlc]` 下设置 `fsn = true`，再重启网关和游戏。关闭时改为 `false`。已经依赖扩展的存档需要恢复匹配的扩展才能加载。

把每个完整扩展文件夹放在 `data/dlc` 下。扩展自带的 `keys` 原样留在扩展内部。重启后从万华镜之门进入。提示缺组合时，向提供者索取对应语言、经济档和扩展组合的共享制品。不要把多个 native 文件夹互相覆盖。

## 启动失败

在运行目录打开 PowerShell，逐条执行。第一条检查数据和标签，第二条查看加载了哪些内容。

```powershell
.\gateway\lsg-server.exe --root . --check-byo
.\gateway\lsg-server.exe --root . --check-layout
```

缺标签或首次助战报错时，请提供者核对完整对照表和摘要。不要直接覆盖成 labels.example.json。缺密钥要补齐本机配套文件。缺扩展请先装回存档依赖的版本。不要靠删档排错。

## 构建 Android 手机伴侣 APK

普通用户直接下载公开伴侣。自行编译才需要源码、PowerShell 7、Rust MSVC、Visual Studio C++ 工具、JDK 21、Android SDK 36、Build Tools 36.0.0 和 NDK 28.2.13676358。在源码根目录运行以下命令。

```powershell
rustup target add aarch64-linux-android
pwsh -File .\android\Build.ps1
```

输出位于 dist。脚本从工作区版本推导版本码。自行签名的包无法直接覆盖其他签名的包。请保留自己的签名材料。

## 手机资源一键增量同步

使用与伴侣匹配的移动端数据包。先用伴侣导出并核验手机备份。确认目标设备与包名，按配套说明使用 android/Sync-Assets.cmd。电脑五层目录不能原样当作手机导入包。不要将电脑存档覆盖到手机。

[目录与排错详解](docs/UNIFIED-LAYOUT.zh-CN.md)

## 自动加载和手动关闭

只安装可信来源的扩展。把文件夹直接放到 `data/mods/` 或 `data/dlc/` 后重启。除公开版 FSN 外，新发现且通过校验的内容默认开启。手动关闭优先。Mod 按已保存的顺序加载，新项目按目录名追加。要关闭某个 DLC，用文件夹名作为开关，已有 `[dlc]` 时直接修改其中的行。

```toml
[dlc]
kaleidoscope-gate = true
nameless-corridor = true
fsn = false
```

组合资源不匹配时，网关优先选用能通过校验且包含更多已启用扩展的组合。关闭万华镜也会停用依赖它的入口。可用 `--check-layout` 查看 `dlc`、`skipped_dlc`、`mods` 和 `skipped_mods`。坏包不会自动删除。若存档依赖某个扩展，请恢复对应版本后再进入游戏。
