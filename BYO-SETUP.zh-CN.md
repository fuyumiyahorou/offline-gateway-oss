# BYO 中文上手指南（Windows 和 Android）

新目录和经济档位见[统一目录快速上手](docs/UNIFIED-LAYOUT.zh-CN.md)。已有长配置可继续使用。


手机端请直接看[构建 Android 手机伴侣 APK](#构建-android-手机伴侣-apk)。只有构建源码才需要安装开发工具。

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

## 可选功能　给电脑端挂载原生剧情 DLC

公开程序包不含剧情或游戏资源。先退出客户端、停止网关，再备份 `config.toml` 和整个 `state`。若出现 `unknown field persistent_flags`，请使用支持通关标记的新版源码构建网关。v0.2.7 预编译版不支持此字段，请保留剧情包原文。升级程序时保留原有的配置、`input`、`private`、`state` 和 `dlc`，不要用示例配置覆盖现有文件。

1. 将自备的完整剧情包放在 `config.toml` 旁的 `dlc/example/story/`，打开这一层就应看到 `dlc.json` 和 `story.json`。将配套原生覆盖层放在 `dlc/example/native/`，这一层应有 `overlay.json` 和全部资源包。
2. 在现有的 `[business]` 内、首个 `[[business.slots]]` 之前加入以下两行。如果已有这两个键，请修改原行。原生模式需启用业务服务并配置匹配的 `runtime_pack`，无需另填网页播放器的 `story_accounts`。

```toml
story_mounts = ["dlc/example/story"]
story_assets = "dlc/example/native"
```

3. 在网关目录打开 PowerShell，依次执行 `.\lsg-server.exe .\config.toml --check-byo` 和 `.\lsg-server.exe .\config.toml --check`。第一项检查 BYO 映射，第二项加载资源和剧情。两项通过后启动网关，在浏览器访问 `http://127.0.0.1:游戏端口/story-dlc/catalog`（把游戏端口换成 `network.game_port` 的数字），确认列出你挂载的剧情包 ID。
4. 若提示 `rebuild stale native overlay`，请按当前资源索引和全部启用的原生包重新生成或取得配套覆盖层。切换语言、规则或更新资源后都要复查。不要手改摘要，也不要覆盖基础资源。
5. 卸载前退出剧情并停服，撤回上述配置，保留 `state`（含默认路径 `state/story-dlc/progress.sqlite`）。电脑挂载不会自动更新手机独立伴侣。

## 主线重玩只显示重置按钮，或横幅空白

1. 停止服务，备份存档和资源。更新网关后重新登录并返回首页。已通关、尚未开始重玩的章节会自动开启第一轮。已有进度会保留，无需点击重置。
2. 如果只有横幅空白，请使用与当前版本配套的本地资源包。横幅图片、资源清单和路由索引必须配套更新。单独更换程序无法补齐图片。重启服务并完全退出后重开客户端，无需删除存档。
3. 部分章节使用列表，部分章节需要先编队或完成前置关卡。不要用重置按钮排查显示问题，它会重置本章重玩进度。

### 万华镜之门

**玩家**　同时包含主线重玩和历史活动的兼容包会自动合并这两个入口。无需安装 Python、挂载剧情 DLC 或填写 `story_assets`。完整导入配套数据包，重启网关和游戏，按提示更新本地图集。终端会显示“万华镜之门”。如果旧包没有配套图集，点原来的主线重玩横幅进入统一目录。只换 APK 不会生成图集。两种模式都不会开启剧情阅读。

**数据包制作者**　用与当前配置匹配的本地图集提供器，在解压后的 Windows 目录运行 `python scripts/story_overlay.py gate-art --gate-only`。将整个 `gate-art` 目录放到该配置 `[assets].index` 指向的 `AssetStorage.txt` 旁，随本地数据一起导入。示例目录如下。

```text
offline_boosted/
  AssetStorage.txt
  gate-art/
    overlay.json
    Banner_DownloadBanner.unity3d
```

每套基础索引需单独生成。基础索引变更后请重新制作，摘要不匹配时网关会拒绝加载。此模式只用基础图集、索引和已预处理的原创纹理，不要求 AVG 脚本、主表或现场压缩。生成物包含自备资源，请勿上传公开仓或 Release。显式配置的 `story_assets` 优先，使用 reader 或剧情 DLC 的用户请保留完整覆盖层。

### 生成含剧情阅读的本地资源包

「主线剧情」直接显示「主线重玩」使用的章节横幅，点章节即可选剧情。「活动剧情」仍按年份分组。已有阅读包无需为此次菜单调整重做，章节和阅读记录编号保持不变。


Windows ZIP 自带 30 张原创 PNG，位于 `assets/gate`。需自备 `story_resource_provider`、Pillow 10.1+ 和 msgpack。

1. 将 `runtime_master.sqlite` 替换为 BYO 主表名（含路径）。
2. 解压 ZIP，运行

   ```sh
   python scripts/story_overlay.py reader --gate-master runtime_master.sqlite
   ```

3. 在 `[business]` 下配置 `story_assets = "reader"`，重启 BYO，再重启 App。
4. Android 端也需 `reader`。APK 不含 BYO 图集。详见[Gate 指南](docs/STORY-DLC-SPEC.md#kaleidoscope-gate)。

## 构建 Android 手机伴侣 APK

只用电脑服务端可以跳过本节。手机伴侣把同一套 Rust 网关放进 Android 应用，支持本机服务启停和首次导入。适用于 Android 9 及以上的 ARM64 设备。公开版有独立包名，不会接管其他伴侣的存档，也不包含客户端、游戏资源或专用同步功能。

### 1. 准备工具（只需一次）

1. 在 GitHub 仓库首页点 **Code → Download ZIP**，解压到路径较短的文件夹，例如 `C:\lsg`。打开能看到 `Cargo.toml` 和 `android` 的那一层。只有 Windows 发布包时，需要另外下载源码。
2. 安装 PowerShell 7、Rust 稳定版（rustup，Windows MSVC）、Visual Studio 2022 生成工具（勾选“使用 C++ 的桌面开发”及 Windows SDK）、JDK 21 和 Android Studio。把 JDK 的 bin 目录加入 Path。
3. 在 Android Studio 的 **SDK Manager** 记下 Android SDK Location。勾选 **Show Package Details**，安装 SDK Platform 36、Build-Tools 36.0.0、NDK (Side by side) 28.2.13676358。想用 USB 安装时再选 Platform-Tools。
4. 在源码文件夹空白处右键，选择“在终端中打开”，使用 PowerShell 7。以下每行单独执行，报错就先停下来。

```powershell
$env:ANDROID_HOME = "$env:LOCALAPPDATA\Android\Sdk"
$env:ANDROID_NDK_HOME = "$env:ANDROID_HOME\ndk\28.2.13676358"
Get-ChildItem "$env:ANDROID_HOME\platforms" -Name
Get-Command pwsh,cargo,rustup,javac,jar,keytool,java
rustup target add aarch64-linux-android
```

如果 SDK 装在其他盘，把第一行的引号内换成自己的 SDK Location。NDK 路径应指向能看到 `toolchains` 的目录。下面按本机测试使用的 `android-36.1` 演示。如果上方列出的是 `android-36`，请把后续的 `android-36.1` 换成 `android-36`。

项目默认离线构建。新电脑没有依赖缓存时，在允许联网下载 Rust 依赖的环境执行一次下方命令。已有完整缓存可跳过，离线电脑需先准备与 Cargo.lock 匹配的缓存。

```powershell
cargo --config net.offline=false fetch --locked
```

### 2. 构建和安装

先做一个可独立安装的演示版。第一次编译会比较久，看到 `Verifies`、APK 路径和 SHA-256 后再继续。

```powershell
pwsh -NoProfile -File .\android\Build.ps1 -Platform android-36.1 -Offline -Demo
```

打开 `dist` 文件夹，将 `local-state-gateway-arm64-demo.apk` 拖入模拟器，或复制到手机后点击安装。打开 **Local State Gateway Demo**，点 **Test native gateway**，显示 **Native test passed** 即表示手机能运行网关。此步骤不用准备任何数据。

需要使用自己准备的运行数据时，去掉 `-Demo` 构建正式通用版。

```powershell
pwsh -NoProfile -File .\android\Build.ps1 -Platform android-36.1 -Offline
```

产物是 `dist\local-state-gateway-arm64.apk`，包名为 `org.example.localstategateway`。演示版包名多一个 `.demo`。两者的数据相互独立，但共用端口，请先停止另一端服务。

### 3. 跑一次完整演示（可选）

再准备 Python 3.11 以上和 OpenSSL 3。安装 Git for Windows 且使用默认路径的用户可以直接试下列命令。若已将 OpenSSL 加入 Path，可去掉最后的 `--openssl` 及其路径。

```powershell
cargo build --locked --offline --release --bin lsg-server
python .\android\demo.py .\dist\demo.zip --openssl "C:\Program Files\Git\usr\bin\openssl.exe"
```

将 `demo.zip` 原样复制到手机的 Download 文件夹。打开**演示版**，点 **Import trusted profile ZIP**，选这个压缩包。看到 **Profile ready** 后点 **Start**。用完点 **Stop**，显示 **Stopped** 后再退出。演示使用随机数据和有效期 7 天的自签名测试证书。压缩包含临时私钥，请勿上传或转发。再次生成时请换一个新文件名。

### 4. 导入自己的数据与升级

- 只导入自己制作、可信的移动运行包。首次导入后不能覆盖。正式版不要导入演示包。工具不会把 Windows 目录自动转换成手机运行包。
- ZIP 根目录直接放 `config.toml`、`private-tls.json` 和配置引用的文件，路径均使用相对路径。不要多套一层目录或放入 `admin.key`。应用会自行生成管理密钥。解压上限 8 GiB、65536 项。
- 配置要求为 `network.bind = "127.0.0.1"`，端口 game_port 为 8893，companion_port 为 8894。省略 tls_port 时在 8893 提供 HTTPS。启用 business.enabled 并提供 runtime_pack。设置 assets.micro 为 true，准备 SQLite 路由表、已编码清单及至少一个 overlays 目录。私有 TLS 文件中的 address 及 peers 只用 127.0.0.1，省略 companion。完整合成例子见 `android/demo.py`。
- 默认测试签名保存在 `$HOME\.android\lsg-local.p12`，密码公开，仅用于本机测试。长期使用时请从第一次安装起选用自己的签名。以下命令在用户目录创建专用密钥，按提示输入密码并妥善备份，创建命令只运行一次。

```powershell
keytool -genkeypair -keystore "$HOME\lsg-private.p12" -storetype PKCS12 -alias gateway -keyalg RSA -keysize 3072 -validity 10000 -dname "CN=Local Gateway"
pwsh -NoProfile -File .\android\Build.ps1 -Platform android-36.1 -Offline -KeyStore "$HOME\lsg-private.p12"
```

后续更新请复用相同密钥。脚本按 Cargo 中的服务端版本自动生成版本码，0.2.2 对应 19，0.2.3 对应 20。同一版本重复构建不会加号。公开版构建时请省略 -VersionCode。如果自用包曾手动设过更高的版本码，在自动值超过已安装版本码之前，请继续指定更高的值。若提示签名冲突，先核对包名和签名，不要卸载清数据。若提示缺少 SDK 组件，核对目录和版本。若显示导入失败，先查看停在哪一步，检查 ZIP 顶层、证书、配置和端口占用。

## 手机资源一键增量同步

适用于已导入运行包、存档位于应用内 `state` 目录的通用伴侣。使用其他包名的本地版本时，请用该版本配套的同步套件。两种签名和存档不能混用。

### 已拿到配套更新包

1. 在电脑上安装 PowerShell 7 和 Android SDK Platform-Tools。解压整个可信的更新包，保留脚本、签名 APK 和资源的相对位置。无需自己编译。
2. 退出客户端，在手机伴侣里点 **Stop**。只连接一台手机，打开 USB 调试并允许本机连接。保持手机解锁、伴侣在前台。
3. 双击 `Sync-Assets.cmd`。如果已有安装包与目标不一致，脚本先执行同签名覆盖升级。请勿卸载或清除数据。资源写入前会把状态目录导出到电脑上的 `$HOME\LocalGatewayBackups` 并逐文件核对 SHA-256。
4. 等待“存档逐文件一致”，再启动伴侣。第二次执行仍会备份，正常情况下资源上传量为 0。电脑备份包含个人数据，请单独保管，不要传到仓库。
5. 多台设备时在解压目录打开 PowerShell，运行 `adb devices` 查设备号，再运行 `.\Sync-Assets.ps1 -Serial '设备号'`。找不到 adb 时追加 `-Adb '完整路径\adb.exe'`。仅核对本地清单请用 `-DryRun`。

出现 `Different baseline` 时，现有资源与更新包要求不一致，请核对配置和原版本。中断时保留备份，保持服务停止，排除连接或空间问题后重新执行。更新过程中不要切换配置或操作存档。每个文件单独替换，突然断电可能需要重跑。

### 如何制作配套包

以下示例接着前面的演示版操作，假定已导入原始 demo.zip，演示版初始版本号为 1。在仓库根目录用 PowerShell 7 执行。演示文件仅用于本地验证。

```powershell
$kit = ".\dist\sync-demo"
New-Item -ItemType Directory -Force "$kit\input\assets" | Out-Null
Copy-Item .\android\Sync-Assets.ps1, .\android\Sync-Assets.cmd $kit
$old = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes("Local sample`n"))).ToLowerInvariant()
"Local sample updated" | Set-Content "$kit\input\assets\sample.txt" -Encoding utf8NoBOM
$new = (Get-FileHash "$kit\input\assets\sample.txt").Hash.ToLowerInvariant()
"$old`t$new`tinput/assets/sample.txt" | Set-Content "$kit\asset-sync.tsv" -Encoding utf8NoBOM
pwsh -NoProfile -File .\android\Build.ps1 -Platform android-36.1 -Offline -Demo -AssetManifest "$kit\asset-sync.tsv"
if ($LASTEXITCODE) { throw "Build failed" }
Copy-Item .\dist\local-state-gateway-arm64-demo.apk "$kit\companion.apk"
& "$kit\Sync-Assets.ps1" -Package org.example.localstategateway.demo
```

正式通用版构建时去掉 `-Demo`，使用原签名、递增版本号，复制对应正式 APK 为 `companion.apk`。正式版可直接使用套件中的 CMD。清单每行按顺序写旧文件 SHA-256、新文件 SHA-256 和相对路径，三列用制表符分隔，哈希小写，新增文件的旧哈希填 `-`。只允许 `assets/` 或 `input/assets/` 下的 bin、txt、sqlite 资源。每套数据必须提供匹配的资源和索引。清单随 APK 签名，修改后必须重建。请勿将本地资源、存档、密钥或安装包加入源码仓库。

## 首次助战报错时怎样检查数据包

1. 从 v0.1.9 起，关闭网关，备份配置和存档，换用新版程序。保留原来的数据和标签，不用另下兼容包，也不用清空存档。手机要更新实际运行网关的伴侣，电脑换程序不会自动更新手机。
2. 在网关文件夹打开 PowerShell，运行 `.\lsg-server.exe .\config.toml --check-byo`。检查不打开存档或监听端口。先看最后是否显示 OK。四项数字分别表示用户填写（user）、自动推导（inferred）、默认或继承（default）、缺失或冲突（missing）。有默认项可以正常启动。
3. 原来的 15 项或 60 项文件都可以保留。设置了 `labels` 就要有对应的 UTF-8 文件，最简内容是 `{}`。没有自定义内容时也可以同时省略 `labels` 和 `labels_sha256`。不要拿[示例文件](labels.example.json)覆盖原文件。
4. 程序先用你填写的值，再从运行库和初始化模板读取。道具和材料卡按编号取名，助战、编队、成长、章节和掉落规则按数据结构识别。缺少界面文字会用中性默认值或继承已有翻译。程序不会改写文件。
5. 模板可能没有唯一的引继状态字段或工房记录标识。只有需要精确匹配时，才向数据提供者确认 `serviceError` 或 `offline-local-workshop-v1` 的值。若检查失败，核对报错的键和运行库版本。首次助战规则要与 `meta/battle → runtime → teaching_battles → models → npc_support → policy → offline_rule` 一致。保留原来的 `script_origin`，末尾不加斜杠。改好后重新检查并启动。

### 如何检查文件有没有换错（可选）

如果提供者给了这份完整 `labels.json` 的 SHA-256 校验值，且网关已支持 `labels_sha256`，可以按下面操作。旧版网关遇到新配置项会报错。没有可信校验值时跳过本节，原有检查仍然有效。

1. 在网关目录打开 PowerShell，运行 `(Get-FileHash -LiteralPath .\input\labels.json -Algorithm SHA256).Hash`。如果文件放在别处，把命令中的路径换成实际路径。
2. 将输出与提供者给出的 64 位校验值逐字比较，字母大小写不影响。只计算自己手头文件的校验值，无法证明里面的映射正确。
3. 确认一致后，在 `config.toml` 已有的 `[byo]` 下、`labels` 那一行的下面写入 `labels_sha256 = "这里填提供者给出的64位校验值"`。替换引号里的说明文字，保留英文双引号。
4. 重新运行 `.\lsg-server.exe .\config.toml --check-byo`。启动网关时也会核对整个文件。出现 `labels_sha256 mismatch` 时，先恢复匹配的文件。空格、换行或道具名变动也会改变校验值。升级数据包后，请一起核对新文件和新校验值。

#### 可按需指定的规则和字段名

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

可选的文本键

`Boss`, `Catalog changed`, `Challenge`, `Duplicate reward`, `Gear 3`, `Gear 4`, `Gear 5`, `Local rules`, `Local shop`, `Login bonus`, `New profile`, `No active battle`, `No battle to resume.`, `One use only`, `Resource run A`, `Resource run B`, `Restock token`, `Return to the title to refresh.`, `Series reward`, `Story reward`, `Supplies`, `Total reward`, `Unit 3`, `Unit 4`, `Unit 5`, `Use one token per reset.`.

其他语言和测试数据键

`Boss alternate`, `Boss localized`, `Challenge alternate`, `Login bonus alternate`, `Series alternate`, `Total alternate`, `Temporary actor field`, `No active battle alternate`, `No battle to resume. alternate`, `Catalog changed alternate`, `Return to the title to refresh. alternate`, `Story reward alternate`, `Item <id>`.

本次兼容修复按关卡资料核对七场个人战与一场变身战的掉落，变身前后重复出现的记录只按实际位置计算。另有四场限时讨伐改为通关对应前置关卡后个人可打一次，不需要联机或重置存档。原来排除的共享重复战仍然关闭。


## 可选的发行包测试（仅供打包者使用）

运行 scripts/package_clean_release.ps1 前，把环境变量 GATE_AUDIT_DB 设为自备 runtime_master.sqlite 的绝对路径，即可额外运行两项只读兑换测试。普通玩家无需设置。
