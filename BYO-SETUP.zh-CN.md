# BYO 中文上手指南（Windows）

[English guide](BYO-SETUP.md) · 适用于已经编译好的 Windows 64 位版。**不用安装 Rust，也不用读源代码。**

BYO 的意思是“自备数据”。程序包提供服务端，你提供要使用的数据。手上只有程序包也可以先跑一次自带的演示。

## 先看文件夹，选一条路

打开解压后的文件夹，按下面的顺序看。**选中一行就直接跳过去，不用从头做到尾。**

| 我看到了什么 | 接下来做什么 |
| --- | --- |
| 有 `Start-MuMu.cmd` 或 `Start-BYO.cmd`，也有 `config.toml` | [A　使用已经配好的本地版](#a) |
| 有 `lsg-server.exe` 和已经配好的 `config.toml`，没有一键脚本 | 确认数据已经放好，直接看 [C4　检查与启动](#run) |
| 有 `lsg-server.exe` 和 `config.example.toml`，手上还没有自己的数据 | [B　用演示数据试跑](#b) |
| 有 `lsg-server.exe`，另外备好了兼容数据和密钥，想从零开始 | [C　首次配置自己的数据](#c) |
| 只有 `crates`、`Cargo.toml` 等文件，找不到程序 | 这是源码。到项目的 Releases 页面找文件名含 `x86_64-pc-windows-msvc` 的发布压缩包，或向提供方索取编译好的版本。`Source code (zip)` 里没有可直接启动的程序。 |

> **已有进度？先保留原文件夹。** 全新部署和演示都用新文件夹。不要用模板覆盖已有的 `config.toml`，也不要为了排错删除 `state`。

<a id="a"></a>

## A　使用已经配好的本地版

如果同目录里有 `使用说明.md`，先看里面写的模拟器编号和地址。以下操作适用于附带这些脚本的本地版。标准发布包没有这些脚本，找不到时请走 B 或 C。

1. **启动。** 用 MuMu 就双击 `Start-MuMu.cmd`，它会一并启动服务端。只开电脑服务就双击 `Start-BYO.cmd`。两者选一个即可。
2. **确认。** 双击 `Status-BYO.cmd`。看到 `BYO ready` 说明服务已启动。用电脑浏览器打开窗口里 `Health` 后面的地址，看到 `"business_ready":true` 就说明服务已就绪。
3. **使用。** 等脚本显示 `MuMu … ready`，再打开模拟器里已经装好的客户端。电脑重启或模拟器断开后，重新双击 `Start-MuMu.cmd`。
4. **停止。** 先退出客户端，等保存完成，再双击 `Stop-BYO.cmd`。下次直接重复第 1 步。

需要看管理页时，用电脑打开 `Panel` 后面的地址。用记事本打开同目录的 `admin.key`，把内容粘贴到 **Admin key**，点 **Sign in**。不要把密钥截图发给别人。

**到这里就可以了。** 后面 B、C 使用发布包的默认端口。你的本地版可能使用另一组端口，以状态窗口为准。

<a id="b"></a>

## B　手上只有程序包，先试跑一次

这一步能验证程序能否在电脑上启动。它会在 `sample` 里生成少量测试数据，没有完整的剧情和卡池，也不会读取你原来的存档。

### B1　打开命令窗口

1. 右键压缩包，选 **全部解压**。选一个自己能写入的新文件夹，例如 `D:\BYO-Test`。没有 D 盘也可以放在其他盘。
2. 打开解压后的文件夹，直到能直接看到 `lsg-server.exe`。资源管理器里勾选 **查看 → 显示 → 文件扩展名**，方便分清 `.exe`、`.toml` 和 `.txt`。
3. 按 **Ctrl + L** 选中资源管理器上方的地址栏，输入 `powershell`，按回车。以后说“打开 PowerShell”就用这个办法。
4. 在新窗口里复制下面这一行，按回车。看到 `True` 才继续。看到 `False`，请回到第 2 步找对文件夹。

```powershell
Test-Path .\lsg-server.exe
```

### B2　生成演示数据并启动

第一次运行时，复制下面这一行并按回车。**不用提前建 `sample` 文件夹。**

```powershell
.\lsg-server.exe --init-synthetic .\sample
```

出现 `sample\config.toml` 就说明演示数据已创建。下次启动跳过上面这条命令。然后复制下面两行一起运行。

```powershell
.\lsg-server.exe .\sample\config.toml --check
if ($LASTEXITCODE -eq 0) { .\lsg-server.exe .\sample\config.toml }
```

### B3　看结果

- 看到 `OK configuration` 开头的提示后，**让窗口保持打开**。窗口不再出现新的 `PS …>` 提示符，通常表示程序在运行。
- 用电脑浏览器打开 [演示状态页](http://127.0.0.1:8893/healthz)。看到 `"status":"ok"` 和 `"business_ready":true` 就成功了。页面只有几行文字属于正常现象。
- 回到刚才的 PowerShell 窗口，按 **Ctrl + C** 停止演示。要用自己的数据，先停演示，再去 C。

如果程序报错，先看[常见问题](#help)。演示用的随机密钥只适用于这份演示数据。

<a id="c"></a>

## C　首次配置自己的数据

### C1　确认东西齐了

先将发布包解压到另一个新文件夹，例如 `D:\BYO`。如果数据提供方已经给了你整套目录和配好的 `config.toml`，保留原来的相对位置，直接去 [C4](#run)。

| 你需要准备的东西 | 怎么认 |
| --- | --- |
| 程序和模板 | 同一层有 `lsg-server.exe` 和 `config.example.toml` |
| 兼容的主数据包 | 有 `runtime_master.sqlite`，保留随包提供的 `.wire` 等配套文件。程序需要格式 3 的数据包，普通同名数据库不能替代 |
| 资源和索引 | 实际资源文件、资源清单和对应的路由表。下面用 `AssetStorage.txt` 和 `routes.sqlite` 举例 |
| 匹配的私有材料 | 自己有权使用的 `master.hex` 和 `material.hex`。不能用空文件或演示密钥代替 |
| 这套数据的配置说明 | 语言、经济模式、历史活动开关，以及资源请求地址和索引头。中文包还要备好配套的补丁和词汇表 |

**缺少配套数据或不知道它的参数时，先向数据提供方确认。** 只改文件名或填写配置无法生成这些内容。只想检查程序能否启动，可以先走 B。

### C2　放好文件，复制配置模板

下面是一种摆放方法。你可以保留自己的文件夹名称，只要 C3 填写的路径能找到相应文件。**无需手动创建空存档。**

```text
D:\BYO\
├─ lsg-server.exe
├─ config.example.toml
├─ config.toml                    ← 下一步复制出来
├─ input\
│  ├─ assets\                     ← 这里放资源文件
│  ├─ overlay\                    ← 资源覆盖文件夹，没有覆盖文件时建一个空文件夹
│  ├─ AssetStorage.txt            ← 资源清单
│  ├─ routes.sqlite               ← 资源路由表
│  ├─ runtime_master.sqlite       ← 主数据
│  ├─ …配套的 .wire 文件
│  ├─ patch.gz                    ← 中文包配套文件
│  └─ glossary.json               ← 词汇表
└─ private\
   ├─ master.hex
   └─ material.hex
```

1. 打开 `lsg-server.exe` 所在的文件夹，选中 `config.example.toml`，按 **Ctrl + C**，再按 **Ctrl + V**。
2. 选中新复制的文件，按 **F2**，改名为 `config.toml`。确认结尾没有多出 `.txt`。
3. 右键 `config.toml`，选择 **打开方式 → 记事本**。只改这份副本，保留模板以便对照。

### C3　照着改配置

用 **Ctrl + F** 找到对应的方括号标题。修改标题下面已有的那一行，不要把同一个设置写两遍。行首的 `#` 表示这一行不生效。用英文双引号，路径用正斜杠 `/`。保存时选 **UTF-8**。

#### 第一步　先让电脑本机能启动

如果只在电脑上测试，先用 HTTP。在 `[network]` 下把这两行改成下面这样，其他行保留。此时新文件夹里不放 `private-tls.json`。已有 HTTPS 部署继续使用原设置。

```toml
webview_origin = "http://localhost:8893"
# 通常不需要下面这行。如果旧客户端把旧地址拼进页面路径，请去掉下一行的 #，填入实际旧地址，不带末尾斜杠。
# webview_aliases = ["https://legacy.invalid:8893"]
# 服务只在本机匹配这些路径，不会访问旧地址，也不会放宽 allowed_hosts。
# tls_port = 8895
```

这个设置只供本机测试。需要 HTTPS 的客户端还要完成下方的 [HTTPS 设置](#https)。

#### 第二步　告诉程序去哪里找密钥

在 `[codec]` 下找到 `# key_file` 和 `# material_file`，去掉开头的 `#`，并改成下面的路径。

```toml
key_file = "private/master.hex"
material_file = "private/material.hex"
```

两个文件分别是 64 位和 128 位十六进制文本，不带 `0x` 前缀或中间空格。只填写路径，别把实际密钥贴到教程、聊天或问题截图里。若数据包还附带 `cache_keys.json`，把它放入 `input`，再将模板里的 `# cache_keys` 行改为 `cache_keys = "input/cache_keys.json"`。

#### 第三步　核对资源和主数据的位置

下面的例子对应 C2 的摆放方式。点开电脑上的文件夹，逐项核对。

| 在哪里找 | 填什么 | 怎么检查 |
| --- | --- | --- |
| `[assets]` 的 `root` | `"input/assets"` | 打开它能看到被索引的资源。不要把整个部署目录设成资源目录 |
| `[assets]` 的 `overlays` | `["input/overlay"]` | 用 `routes.sqlite` 时必须有这个文件夹。即使里面是空的，也要把模板里的 `[]` 改成左边的值 |
| `[assets]` 的 `index` | `"input/AssetStorage.txt"` | 指向配套的已编码清单 |
| `[assets]` 的 `route_map` | `"input/routes.sqlite"` | 指向与清单配套的路由表 |
| `[business]` 的 `runtime_pack` | `"input"` | 填**装有** `runtime_master.sqlite` **的文件夹**，不用写文件名 |
| `[language]` 的 `profile` | `"ja_JP"` 或 `"zh_CN"` | 按主数据包的语言选一个 |
| `[business]` 的 `economy` | `"canonical"` 或 `"offline_boosted"` | 按数据包选普通版或增强版 |
| `[business]` 的 `historical_events` | `true` 或 `false` | 按数据包的历史活动开关填写，不加引号 |

例如，文件实际在 `input\runtime\offline_boosted-zh_CN\runtime_master.sqlite`，就把 `runtime_pack` 改成 `"input/runtime/offline_boosted-zh_CN"`。路径从 `config.toml` 所在的文件夹算起。

- 中文包要核对 `[language]` 的 `patch` 和 `glossary`。如果数据包附带初始化模板、标签或历史活动时间表，也要按配套说明填写 `bootstrap`、`labels` 或 `historical_windows`。
- `[assets]` 的 `index_route` 是客户端请求的地址路径，`[codec]` 的 `index_header` 是清单开头的标记。按数据说明核对，保留标记末尾的逗号。不要把电脑文件路径填在这两项里。
- 已经有编好的主数据包时，模板里的 `master` 可以保留原值，不用自行制作 `master.msgpack`。其他暂时不用的模板字段也先保留。

- 如果能登录，但教学战斗一开始就提示“参数无效”，请核对数据包说明中的剧情链接来源。数据包要求时，在 `[byo]` 下面填写 `script_origin`，只填协议和主机名，不带末尾斜杠。服务只用它比对本地剧情记录，不会访问这个地址。
- 客户端打开“使用条款”时，`/webview/userpolicy/index.html` 会显示本项目的离线说明。该页面不提供第三方条款正文，也不会自动勾选同意。需要原条款时，请先关闭说明页，暂缓同意。

- 如果配套数据说明要求额外的引继状态字段，请在 `[byo]` 的 `labels` 所指的 JSON 字典中添加 `serviceError`，值填所需的字段名。此设置仅补充状态字段，不能迁移存档。

#### 第四步　决定是否带旧进度

**第一次用**，请保留 `[runtime]` 下的默认路径，让模板末尾的 `# [[business.slots]]` 和下面的 `# name`、`# hot`、`# cold` 四行都保持注释。按 **Ctrl + S** 保存。

程序启动时会建 `state`，其他目录按需生成。第一次成功注册新账号后，才会有类似下面的存档，实际编号可能不同。

```text
state\saves\account-000000001.sqlite
state\saves\account-000000001.complete.json
state\audit\account-000000001.sqlite
```

**想沿用旧存档**，请先看[存档和备份](#save)。写上 `new-1` 不会凭空生成这个存档。

<a id="run"></a>

### C4　检查与启动

先确认同一套存档没有被其他服务占用。如果运行过 B，先停掉演示。用 [B1](#b) 的方法在 `lsg-server.exe` 所在的文件夹打开 PowerShell。

**想用管理面板时才做这一步。** 如果文件夹中已有 `admin.key`，直接沿用。没有的话，复制下面整段运行一次，生成只供本机管理页登录的随机密钥。

```powershell
if (Test-Path .\admin.key) {
    'admin.key already exists'
} else {
    $bytes = New-Object byte[] 32
    $rng = [System.Security.Cryptography.RandomNumberGenerator]::Create()
    $rng.GetBytes($bytes)
    $rng.Dispose()
    $key = [System.BitConverter]::ToString($bytes).Replace('-', '')
    New-Item -ItemType File -Path .\admin.key -Value $key -ErrorAction Stop | Out-Null
    'admin.key created'
}
```

**先检查再启动。** 自检会打开数据库、写入缓存，并可能更新存档元数据。旧存档请先备份。把下面两行一起复制到 PowerShell，按回车。

```powershell
.\lsg-server.exe .\config.toml --check
if ($LASTEXITCODE -eq 0) { .\lsg-server.exe .\config.toml }
```

| 想做什么 | 默认设置下的操作 |
| --- | --- |
| 确认已启动 | 保持窗口打开，电脑浏览器访问 [状态页](http://127.0.0.1:8893/healthz)，找到 `"business_ready":true` |
| 查看管理面板 | 打开 [管理面板](http://127.0.0.1:8894/)，将 `admin.key` 内容填入 **Admin key**，点 **Sign in** |
| 停止 | 退出客户端，等保存完成后，回到运行程序的 PowerShell 窗口按 **Ctrl + C** |
| 下次启动 | 在同一个文件夹打开 PowerShell，执行 `.\lsg-server.exe .\config.toml` |

如果改过端口，状态页用 `game_port`，管理面板用 `companion_port`。自检通过说明程序能加载这份配置，连接客户端还需要匹配的地址、数据和证书。

<a id="https"></a>

## 客户端要求 HTTPS 时怎么做？

已经有可用的 HTTPS 配置就跳过。以下步骤用于**新建**一套默认端口的本机服务。请先停止服务。

1. 准备配套的服务端证书 `cert.pem` 和未加密的私钥 `key.pem`，放到 `private` 里。证书要包含实际使用的主机名或 IP，客户端也要信任签发证书的 CA。只改扩展名无法得到有效证书。
2. 将 `[network]` 下的 `tls_port` 恢复为 `tls_port = 8895`，去掉开头的 `#`。电脑本机使用 `webview_origin = "https://localhost:8895"` 时，证书需要包含 `localhost`。
3. 在 `config.toml` 旁边新建 `private-tls.json`。用记事本另存时选 **所有文件**，确认没有 `.txt` 后缀。按下面的内容保存。

```json
{
  "address": "127.0.0.1",
  "peers": ["127.0.0.1"],
  "certificate": "private/cert.pem",
  "key": "private/key.pem"
}
```

4. 按 [C4](#run) 重新检查并启动。如果另有对应的公开 CA 证书 `private\CA.pem`，在同目录打开第二个 PowerShell 窗口验证。看到 `"business_ready":true` 即可。

```powershell
curl.exe --cacert .\private\CA.pem https://localhost:8895/healthz
```

模拟器里的 `127.0.0.1` 指向模拟器自己。电脑状态页正常，仍需让模拟器的客户端地址连接到电脑端的 HTTPS 端口。带本地一键脚本的版本按 [A](#a) 操作，端口和模拟器编号以随附说明为准。

<a id="save"></a>

## 存档和备份

1. **备份。** 退出客户端并停服，复制整个 `state` 到另一个带日期的文件夹。另存一份对应的 `config.toml`。把备份放在私人目录，保留旧版直到确认新环境能读取进度。
2. **迁移。** 在新目录使用完整的存档副本。不要混用不同日期的 `saves` 和 `audit`，也不要让两个程序共用同一份 `state`。保留 `.complete.json` 和数据库旁边的附属文件。
3. **核对账号。** `account-数字` 这类新注册账号会自动识别。旧的 `slot-1.sqlite` 这类存档需要保留原配置里对应的 `[[business.slots]]` 段落。`new-1` 是可以显示的名称。只有主库、历史库和完整性标记全部存在时才挂载。

```toml
# 仅用于已经有 slot-1 存档的情况
[[business.slots]]
name = "new-1"
hot = "state/saves/slot-1.sqlite"
cold = "state/audit/slot-1.sqlite"
```

对应的完整性标记是 `state/saves/slot-1.complete.json`。若旧存档记录了原来的绝对路径，迁移后可能无法直接打开。请保留原件，使用对应版本的迁移工具，别手工伪造标记。

<a id="help"></a>

## 卡住了，先看这里

| 看到的提示或现象 | 先试这一步 |
| --- | --- |
| 找不到 `lsg-server.exe`，或双击后窗口一闪就没了 | 按 B1 在程序所在目录打开 PowerShell，运行命令才能看到具体错误 |
| `choose a new synthetic profile directory` | `sample` 已经存在。若里面有 `config.toml`，直接运行 B2 的检查和启动命令 |
| `invalid configuration` 或找不到配置文件 | 检查是否误存为 `config.toml.txt`、是否用了中文引号、同一项是否写了两遍。用 UTF-8 无 BOM 保存 |
| `runtime busy` 或端口被占用 | 检查演示或旧服务是否仍在运行。先正常停掉自己启动的实例，不要删除 `gateway.lock` |
| `missing LSG_CODEC…` 或 `wrong length` | 检查密钥路径前的 `#` 有没有去掉。文件分别需要 64 和 128 个十六进制字符。已有的同名环境变量会优先于文件 |
| `missing encoded index`、找不到文件 | 从 `config.toml` 所在目录逐层核对 `index`、`route_map` 和 `runtime_pack`。新用户再检查是否误启用了旧槽位 |
| `overlay mount` | 创建 `input\overlay` 文件夹，再检查 `[assets]` 下是否写了 `overlays = ["input/overlay"]` |
| 数据包不匹配或解码失败 | 核对语言、经济模式、历史活动开关、索引头、密钥和数据是否来自同一套配置 |
| `configured TLS requires private-tls.json` | 需要 HTTPS 就完成证书设置。仅做本机 HTTP 测试就按 C3 第一步检查 `tls_port` |
| 管理页面能打开，但登录不了 | 确认读取的是这套服务的 `admin.key`。如果在启动后才生成密钥，先停服再启动 |
| 电脑状态正常，模拟器连不上 | 检查模拟器实例、端口映射和证书。附带一键脚本的版本重新运行 `Start-MuMu.cmd` |

求助时只需提供做到哪一步、运行了哪条命令、最后几行报错。先遮住密钥、账号和私人路径。不要上传整个运行目录、存档或私钥。

需要自行编译、制作数据包或使用其他高级选项时，请看 [英文完整指南](BYO-SETUP.md)。

## 主线重玩只显示重置按钮，或横幅空白

1. 停止服务，备份存档和资源。更新网关后重新登录并返回首页。已通关、尚未开始重玩的章节会自动开启第一轮。已有进度会保留，无需点击重置。
2. 如果只有横幅空白，请使用与当前版本配套的本地资源包。横幅图片、资源清单和路由索引必须配套更新。单独更换程序无法补齐图片。重启服务并完全退出后重开客户端，无需删除存档。
3. 部分章节使用列表，部分章节需要先编队或完成前置关卡。不要用重置按钮排查显示问题，它会重置本章重玩进度。

### 仅供制作本地资源包时使用

运行 `python scripts/replay_banners.py manifest.json pages-new.json`。输入 JSON 包含章节数组 `wars`（id、bannerId、parentWarId）、按纹理页分组的图片信息数组 `pages`（name、width、height 和原坐标）、入口编号 `root`、重玩章节编号偏移量 `offset` 和映射表 `overrides`（章节编号字符串对应已有图片名）。入口和缺少原图的章节需指定映射。工具只输出新图片信息，制包者还需写回图集并重建资源清单和路由索引。公开包不含游戏资源。
