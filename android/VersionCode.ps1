# Keep the published 0.2.2 code (19) as the anchor. Reserve 1000 slots per component.
function Get-AndroidVersionCode {
    param([string]$Release)
    if ($Release -cnotmatch '\A(0|[1-9]\d{0,3})\.(0|[1-9]\d{0,2})\.(0|[1-9]\d{0,2})\z') {
        throw "Expected a stable major.minor.patch release with minor and patch below 1000: $Release"
    }
    $ordinal = [long]$Matches[1] * 1000000 + [long]$Matches[2] * 1000 + [long]$Matches[3]
    $code = 19 + ($ordinal - 2002)
    if ($code -lt 19 -or $code -gt 2100000000) { throw "Unsupported Android release: $Release" }
    return [int]$code
}
