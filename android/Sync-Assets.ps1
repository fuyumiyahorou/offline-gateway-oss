[CmdletBinding()]
param(
    [string]$Serial,
    [string]$Adb,
    [string]$Bundle = $PSScriptRoot,
    [string]$Apk = (Join-Path $Bundle 'companion.apk'),
    [ValidatePattern('^[a-zA-Z][a-zA-Z0-9_.]+$')]
    [string]$Package = 'org.example.localstategateway',
    [ValidatePattern('^[a-zA-Z][a-zA-Z0-9_.]+$')]
    [string]$Activity = 'org.example.localstategateway.Main',
    [string]$BackupRoot = "$HOME\LocalGatewayBackups",
    [switch]$DryRun
)
$ErrorActionPreference = 'Stop'
$Bundle = (Resolve-Path -LiteralPath $Bundle).Path
$Apk = (Resolve-Path -LiteralPath $Apk).Path
function Get-SyncDigest([string]$File) {
    (Get-FileHash -LiteralPath $File -Algorithm SHA256).Hash.ToLowerInvariant()
}
Add-Type -AssemblyName System.IO.Compression.FileSystem
$zip = [IO.Compression.ZipFile]::OpenRead($Apk)
$files = @{}
try {
    $entry = $zip.GetEntry('assets/asset-sync.tsv')
    if (!$entry) { throw 'APK 缺少资源更新清单。' }
    $reader = [IO.StreamReader]::new($entry.Open())
    try {
        while ($null -ne ($line = $reader.ReadLine())) {
            if ($line -cnotmatch '^(-|[a-f0-9]{64})\t([a-f0-9]{64})\t((?:input/)?assets/(?:[A-Za-z0-9_-]+/)*[A-Za-z0-9_-]+\.(?:txt|bin|sqlite))$') {
                throw 'Invalid asset manifest'
            }
            $key = $Matches[3]
            $files.Add($key, $Matches[2])
            if ((Get-SyncDigest (Join-Path $Bundle $key)) -ne $files[$key]) { throw "资源校验失败 $key" }
        }
    } finally { $reader.Dispose() }
} finally { $zip.Dispose() }
if (!$files.Count) { throw 'Empty manifest' }
$apkHash = Get-SyncDigest $Apk
Write-Host "已核对 $($files.Count) 个本地资源。"
if ($DryRun) { return }
if (!$Adb) {
    $Adb = (Get-Command adb.exe -ErrorAction SilentlyContinue | Select-Object -First 1).Source
    if (!$Adb) {
        $Adb = @("$env:ANDROID_HOME\platform-tools\adb.exe", "$env:LOCALAPPDATA\Android\Sdk\platform-tools\adb.exe") |
            Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
    }
}
if (!$Adb) { throw '找不到 adb.exe，请安装 Android SDK Platform-Tools 或使用 -Adb 指定路径。' }
$devices = @(& $Adb devices | ForEach-Object { if ($_ -match '^([A-Za-z0-9_.:-]+)\s+device$') { $Matches[1] } })
if (!$Serial -and $devices.Count -eq 1) { $Serial = $devices[0] }
if (!$Serial -or $devices -cnotcontains $Serial) { throw '请只连接一台已授权设备，或使用 -Serial 选择设备。' }
function Invoke-Device {
    $output = & $Adb -s $Serial @args
    if ($LASTEXITCODE) { throw "ADB failed: $($args[0])" }
    $output
}
function Read-Device([string]$Command) {
    ((Invoke-Device shell $Command) -join ' ').Trim()
}
$base = "/sdcard/Android/data/$Package/files"
if ((Read-Device 'am get-current-user') -ne '0') { throw '请切换到手机主用户。' }
if ((Read-Device "test ! -e $base/runtime.zip && echo ok || echo pending") -ne 'ok') { throw '请先处理待导入的运行包。' }
if ((Read-Device 'pidof libgateway.so || echo idle') -ne 'idle') { throw '请先退出客户端并停止伴侣本地服务。' }
function Get-InstalledDigest {
    $location = Read-Device "pm path --user 0 $Package"
    if ($location -cnotmatch '^package:(/[A-Za-z0-9_./=+~-]+/base\.apk)$') { throw '未找到已部署的伴侣，请核对设备与包名。' }
    (Read-Device "sha256sum $($Matches[1])").Split(' ')[0]
}
Write-Host "设备 $Serial  伴侣 $Package"
if ((Get-InstalledDigest) -ne $apkHash) {
    if ((Invoke-Device install -r --user 0 $Apk) -notcontains 'Success' -or (Get-InstalledDigest) -ne $apkHash) {
        throw '覆盖安装失败。请核对签名和版本，不要卸载或清数据。'
    }
    Write-Host '伴侣已覆盖升级。'
}
if ((Read-Device "test -d $base && echo ready || echo missing") -ne 'ready') {
    Invoke-Device shell am start -W --user 0 -n "$Package/$Activity" | Out-Null
    if ((Read-Device "test -d $base && echo ready || echo missing") -ne 'ready') { throw '无法准备传输目录，请检查设备存储。' }
}
$id = [guid]::NewGuid().ToString('N')
$remote = "$base/sync-$id"
$dest = Join-Path $BackupRoot "$(Get-Date -Format yyyyMMdd-HHmmss)-$id"
New-Item -ItemType Directory -Path $dest | Out-Null
Write-Host "备份位置 $dest"
function Invoke-AssetStep([string]$Mode, [string]$Proof) {
    $request = "$dest\$Mode.request"
    [IO.File]::WriteAllText($request, $Proof, [Text.Encoding]::ASCII)
    Invoke-Device push $request "$remote-$Mode.request" | Out-Null
    $flag = if ($Mode -eq 'apply') { 'true' } else { 'false' }
    Invoke-Device shell am start --user 0 -n "$Package/$Activity" --es assetSync $id --ez apply $flag | Out-Null
    for ($i=0; $i -lt 300; $i++) {
        Start-Sleep -Seconds 1
        $status = Read-Device "if [ -f $remote/$Mode.status ]; then cat $remote/$Mode.status; fi"
        if ($status -eq 'OK') { return }
        if ($status) { throw "伴侣检查失败 $status" }
    }
    throw '等待伴侣超时，请查看手机提示，不要卸载。'
}
Invoke-AssetStep check $id
Invoke-Device pull "$remote/before.txt" "$dest\before.txt" | Out-Null
Invoke-Device pull "$remote/pending.txt" "$dest\pending.txt" | Out-Null
Invoke-Device pull "$remote/backup" "$dest\state" | Out-Null
$seen = @{}
foreach ($line in Get-Content -LiteralPath "$dest\before.txt") {
    if ($line -cnotmatch '^([a-f0-9]{64})  ([A-Za-z0-9_./-]+)$' -or $line.Contains('..')) { throw 'Invalid backup path' }
    $path = $Matches[2]
    if ($path.StartsWith('/')) { throw 'Absolute backup path' }
    $seen.Add($path,$Matches[1])
    if ((Get-SyncDigest "$dest\state\$path") -ne $seen[$path]) { throw "备份校验失败 $path" }
}
if (!$seen.Count) { throw '未找到可验证的备份。' }
$before = Get-SyncDigest "$dest\before.txt"
Write-Host "已核对 $($seen.Count) 个状态文件。"
$pending = @(Get-Content -LiteralPath "$dest\pending.txt" | Where-Object { $_ })
[long]$bytes = 0
foreach ($key in $pending) {
    if (!$files.ContainsKey($key)) { throw 'Unexpected file request' }
    $file = Join-Path $Bundle $key
    $bytes += (Get-Item -LiteralPath $file).Length
    Invoke-Device push $file "$remote/delta/$key" | Out-Null
}
Invoke-AssetStep apply $before
Invoke-Device pull "$remote/after.txt" "$dest\after.txt" | Out-Null
if ((Get-SyncDigest "$dest\after.txt") -ne $before) { throw '存档不一致，请保留备份并停止操作。' }
Write-Host "同步完成。上传 $($pending.Count) 个资源，$bytes 字节。存档逐文件一致。现在可以启动伴侣服务。"
