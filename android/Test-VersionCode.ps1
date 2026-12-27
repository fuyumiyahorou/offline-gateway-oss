$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/VersionCode.ps1"

$previous = 18
foreach ($version in '0.2.2','0.2.3','0.2.9','0.2.10','0.2.999','0.3.0','0.999.999','1.0.0','2100.1.983') {
    $code = Get-AndroidVersionCode $version
    if ($code -le $previous -or $code -ne (Get-AndroidVersionCode $version)) {
        throw "Non-monotonic or unstable version code for $version"
    }
    $previous = $code
}
if ((Get-AndroidVersionCode '0.2.2') -ne 19 -or (Get-AndroidVersionCode '0.2.3') -ne 20) {
    throw 'Published version code anchor changed'
}
foreach ($version in '0.2.1','0.2.1000','0.1000.0','0.2.3-rc.1','0.02.3','1.0','2100.1.984','9999.0.0','') {
    try { Get-AndroidVersionCode $version } catch { continue }
    throw "Should reject $version"
}
'Version code tests passed'
