#requires -Version 7.2
# Operator-initiated staging only. Pins come from an independently approved release.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Version,
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{64}$')][string]$Sha256,
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{40}$')][string]$SignerThumbprint,
    [string]$OfflineMsi,
    [switch]$InternalSigned
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if ($Version -notmatch '^[0-9]+\.[0-9]+\.[0-9]+$' -or
    ([version]$Version).ToString() -cne $Version -or
    ([version]$Version).Major -gt 255 -or ([version]$Version).Minor -gt 255 -or
    ([version]$Version).Build -gt 65535) { throw 'Invalid release version' }
$name = "WuMode-$Version-x64.msi"
if ($InternalSigned) {
    if (!$OfflineMsi) { throw 'Internal packages must be supplied offline' }
    $name = "WuMode-$Version-x64-internal.msi"
}
$limit = 512MB
function Receive-Package([IO.Stream]$Source, [IO.Stream]$Destination, [Threading.CancellationToken]$Token) {
    $buffer = [byte[]]::new(65536)
    while (($count = $Source.ReadAsync($buffer,0,$buffer.Length,$Token).GetAwaiter().GetResult()) -gt 0) {
        if ($Destination.Length + $count -gt $limit) { throw 'Package too large' }
        $Destination.Write($buffer,0,$count)
    }
    $Destination.Flush($true)
}
function Get-Release([IO.Stream]$Destination, [Threading.CancellationToken]$Token) {
    $handler = [Net.Http.HttpClientHandler]::new()
    $handler.AllowAutoRedirect = $false
    $handler.UseCookies = $false
    $handler.UseDefaultCredentials = $false
    $client = [Net.Http.HttpClient]::new($handler)
    try {
        $client.DefaultRequestHeaders.UserAgent.ParseAdd('Witchup-Desktop-Updater/1')
        $url = [uri]"https://github.com/zxy920319/WuMode-Deck/releases/download/v$Version/$name"
        for ($hop=0; $hop -le 3; $hop++) {
            $response = $client.GetAsync($url,[Net.Http.HttpCompletionOption]::ResponseHeadersRead,$Token).GetAwaiter().GetResult()
            try {
                if ([int]$response.StatusCode -in 301,302,303,307,308) {
                    $next = $response.Headers.Location
                    if (!$next -or !$next.IsAbsoluteUri -or $next.Scheme -ne 'https' -or
                        $next.Port -ne 443 -or $next.UserInfo -or
                        $next.Host -notin 'release-assets.githubusercontent.com','objects.githubusercontent.com') {
                        throw 'Unapproved release redirect'
                    }
                    $url = $next
                    continue
                }
                if ([int]$response.StatusCode -ne 200) { throw "Release HTTP $([int]$response.StatusCode)" }
                $length = $response.Content.Headers.ContentLength
                if ($length -gt $limit) { throw 'Package too large' }
                Receive-Package $response.Content.ReadAsStream() $Destination $Token
                if ($null -ne $length -and $length -ne $Destination.Length) { throw 'Interrupted download' }
                return
            } finally { $response.Dispose() }
        }
        throw 'Too many release redirects'
    } finally { $client.Dispose() }
}
$root = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Witchup\Updates'
foreach ($dir in (Split-Path $root),$root) {
    $info = [IO.Directory]::CreateDirectory($dir)
    if ($info.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Redirected staging folder' }
}
$slot = Join-Path $root ([guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($slot)
$part = Join-Path $slot 'pending.msi'
$ready = Join-Path $slot $name
$timer = [Threading.CancellationTokenSource]::new([timespan]::FromMinutes(10))
try {
    $out = [IO.File]::Open($part,'CreateNew','Write','None')
    try {
        if ($OfflineMsi) {
            $inputFile = [IO.File]::OpenRead((Resolve-Path -LiteralPath $OfflineMsi).Path)
            try { Receive-Package $inputFile $out $timer.Token } finally { $inputFile.Dispose() }
        } else { Get-Release $out $timer.Token }
    } finally { $out.Dispose() }
    $lock = [IO.File]::Open($part,'Open','Read','Read')
    try {
        if ((Get-FileHash -InputStream $lock).Hash -ne $Sha256) { throw 'Package digest mismatch' }
        $sig = Get-AuthenticodeSignature -LiteralPath $part
        if ($sig.Status -ne 'Valid' -or !$sig.TimeStamperCertificate -or
            $sig.SignerCertificate.Thumbprint -ne $SignerThumbprint) { throw 'Package publisher mismatch' }
        & (Join-Path $PSScriptRoot 'check-layout.ps1') $part $Version -IncludeMft:(!$InternalSigned)
    } finally { $lock.Dispose() }
    if (!$InternalSigned -and $sig.SignerCertificate.Subject -eq $sig.SignerCertificate.Issuer) {
        throw 'Self-signed package requires explicit internal mode'
    }
    [IO.File]::Move($part,$ready)
    [ordered]@{decision='staged'; version=$Version; path=$ready; sha256=$Sha256; activation=$false} | ConvertTo-Json -Compress
} finally {
    $timer.Dispose()
    if ([IO.File]::Exists($part)) { [IO.File]::Delete($part) }
    if (![IO.File]::Exists($ready)) { [IO.Directory]::Delete($slot,$false) }
}
