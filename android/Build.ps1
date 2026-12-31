[CmdletBinding()]
param(
    [string]$Sdk = $env:ANDROID_HOME,
    [string]$Ndk = $env:ANDROID_NDK_HOME,
    [string]$BuildTools = '36.0.0',
    [string]$Platform = 'android-36',
    [string]$KeyStore,
    [string]$AssetManifest,
    [int]$VersionCode,
    [switch]$Demo,
    [switch]$Offline
)
$ErrorActionPreference = 'Stop'
function Invoke-Checked {
    $program, $parameters = $args
    & $program @parameters
    if ($LASTEXITCODE) { throw "$program failed ($LASTEXITCODE)" }
}
if (!$Sdk) { $Sdk = "$env:LOCALAPPDATA\Android\Sdk" }
if (!$Ndk) { $Ndk = "$Sdk\ndk\28.2.13676358" }
. "$PSScriptRoot/VersionCode.ps1"
$tools = "$Sdk\build-tools\$BuildTools"
$platformJar = "$Sdk\platforms\$Platform\android.jar"
$bin = "$Ndk\toolchains\llvm\prebuilt\windows-x86_64\bin"
$root = Split-Path -Parent $PSScriptRoot
$arch = 'aarch64-linux-android'
$work = "$root\target\android\$([guid]::NewGuid())"
$suffix = if ($Demo) { '-demo' } else { '' }
$out = "$root\dist\local-state-gateway-arm64$suffix.apk"
if ($AssetManifest) { $AssetManifest = (Resolve-Path -LiteralPath $AssetManifest).Path }
if ($KeyStore) { $KeyStore = (Resolve-Path -LiteralPath $KeyStore).Path }
$env:CC_aarch64_linux_android = "$bin\aarch64-linux-android28-clang.cmd"
$env:AR_aarch64_linux_android = "$bin\llvm-ar.exe"
$env:CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER = $env:CC_aarch64_linux_android
$homeDir = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$HOME\.cargo" }
$env:CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS = '-C link-arg=-Wl,-z,max-page-size=16384 -C strip=symbols'
if ($homeDir -notmatch '\s') { $env:CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS += " --remap-path-prefix=$homeDir=cargo" }
if ($root -notmatch '\s') { $env:CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS += " --remap-path-prefix=$root=." }
foreach ($file in $platformJar, $env:CC_aarch64_linux_android, "$tools\aapt2.exe", "$tools\d8.bat", "$tools\apksigner.bat", "$tools\zipalign.exe") {
    if (!(Test-Path -LiteralPath $file)) { throw "Missing Android SDK/NDK component $file" }
}
Push-Location $root
try {
    $metadata = cargo metadata --format-version 1 --no-deps --locked --offline
    if ($LASTEXITCODE) { throw 'Cannot read workspace version' }
    $release = (($metadata | ConvertFrom-Json).packages | Where-Object name -eq 'lsg-server').version
    $minimum = Get-AndroidVersionCode $release
    if (!$PSBoundParameters.ContainsKey('VersionCode')) { $VersionCode = $minimum }
    if ($VersionCode -lt $minimum -or $VersionCode -gt 2100000000) {
        throw "Invalid VersionCode $VersionCode for $release. Expected $minimum to 2100000000."
    }
    Write-Host "Building $release (versionCode $VersionCode)"
    $flags = @('build','--locked','--release','--target',$arch,'--bin','lsg-server','--target-dir',"$root\target")
    if ($Offline) { $flags += '--offline' }
    Invoke-Checked cargo @flags
    New-Item -ItemType Directory -Force -Path "$work\classes", "$work\lib\arm64-v8a", "$root\dist" | Out-Null
    Set-Location $work
    Copy-Item -LiteralPath "$root\target\$arch\release\lsg-server" -Destination lib\arm64-v8a\libgateway.so
    $xml = Get-Content "$PSScriptRoot\AndroidManifest.xml" -Raw
    if ($Demo) {
        $xml = $xml.Replace('package="org.example.localstategateway"', 'package="org.example.localstategateway.demo"').Replace('android:label="Local State Gateway"', 'android:label="Local State Gateway Demo"')
    }
    [xml]$manifest = $xml
    $ns = 'http://schemas.android.com/apk/res/android'
    $null = $manifest.DocumentElement.SetAttribute('versionName', $ns, $release)
    $null = $manifest.DocumentElement.SetAttribute('versionCode', $ns, [string]$VersionCode)
    $manifest.Save("$work/AndroidManifest.xml")
    Invoke-Checked javac "-Xlint:-options" -encoding UTF-8 -source 8 -target 8 -bootclasspath "$tools\core-lambda-stubs.jar;$platformJar" -d classes "$PSScriptRoot\Main.java" "$PSScriptRoot\Host.java" "$PSScriptRoot\AssetSync.java"
    Invoke-Checked jar cf app.jar -C classes .
    Invoke-Checked "$tools\d8.bat" --min-api 28 --lib $platformJar --output . app.jar
    Invoke-Checked "$tools\aapt2.exe" link -I $platformJar --manifest AndroidManifest.xml -o base.apk
    Invoke-Checked jar u0f base.apk classes.dex lib/arm64-v8a/libgateway.so
    $gate = "$root/assets/gate"
    $hashes = Get-Content "$gate/sha256.json" -Raw | ConvertFrom-Json
    New-Item -ItemType Directory -Path assets/gate -Force | Out-Null
    foreach ($id in (17500000..17500005) + (17500012..17500023) + (19002015..19002026)) {
        $file = "$id.png"
        if ((Get-FileHash -LiteralPath "$gate/$file").Hash -ne $hashes.$file) {
            throw "Gate artwork mismatch: $file"
        }
        Copy-Item -LiteralPath "$gate/$file" -Destination assets/gate
    }
    $menu = Get-Content "$gate/menu.json" -Raw | ConvertFrom-Json
    if ((Get-FileHash "$gate/menu.astc").Hash -ne $menu.sha256) { throw "Gate texture mismatch" }
    foreach ($file in $hashes.PSObject.Properties.Name) {
        if ($menu.originals.$file -ne $hashes.$file) { throw "Stale gate texture" }
    }
    Copy-Item "$gate/menu.astc", "$gate/menu.json", "$gate/sha256.json" -Destination assets/gate
    Invoke-Checked jar u0f base.apk assets/gate
    if ($AssetManifest) {
        Copy-Item -LiteralPath $AssetManifest -Destination assets\asset-sync.tsv
        Invoke-Checked jar u0f base.apk assets/asset-sync.tsv
    }
    Invoke-Checked "$tools\zipalign.exe" -P 16 -f 4 base.apk aligned.apk
    $options = @()
    if (!$KeyStore) {
        $KeyStore = "$HOME\.android\lsg-local.p12"
        New-Item -ItemType Directory -Force -Path "$HOME\.android" | Out-Null
        if (!(Test-Path -LiteralPath $KeyStore)) {
            Invoke-Checked keytool -genkeypair -keystore $KeyStore -storetype PKCS12 -storepass android -alias local -keyalg RSA -keysize 3072 -validity 10000 -dname "CN=Local Test Only"
        }
        $options = @('--ks-pass','pass:android')
    }
    Invoke-Checked "$tools\apksigner.bat" sign --ks $KeyStore @options --out signed.apk aligned.apk
    Invoke-Checked "$tools\zipalign.exe" -c -P 16 4 signed.apk
    Invoke-Checked "$tools\apksigner.bat" verify --verbose signed.apk
    $badging = & "$tools\aapt2.exe" dump badging signed.apk
    if ($LASTEXITCODE -or !$badging[0].Contains("versionCode='$VersionCode' versionName='$release'")) {
        throw 'Signed APK version does not match the requested release'
    }
    Copy-Item signed.apk -Destination $out -Force
    Write-Output $out
    Get-FileHash $out
} finally {
    Pop-Location
}
