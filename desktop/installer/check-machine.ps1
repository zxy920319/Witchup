#requires -Version 5.1
# Read-only lifecycle assertions for the test user. Never launch a registered path.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('Before','Installed','Removed','BeforeUpdate','Updated')][string]$Stage,
    [Parameter(Mandatory)][string]$Directory,
    [string]$Version,
    [string]$SignerThumbprint,
    [string]$Baseline,
    [switch]$InternalSigned
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if (![Environment]::Is64BitProcess -or $Directory -notmatch '^[A-Za-z]:[\\/]') {
    throw 'Use x64 PowerShell and an absolute local installation path'
}
$dir = [IO.Path]::GetFullPath($Directory).TrimEnd('\')
function Get-Digest([string]$Text) {
    $sha = [Security.Cryptography.SHA256]::Create()
    try { [BitConverter]::ToString($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($Text))).Replace('-','') }
    finally { $sha.Dispose() }
}
function Get-FileDigest([string]$Path) {
    if (!(Test-Path -LiteralPath $Path -PathType Leaf)) { return 'absent' }
    (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash
}
function Get-RegistryDigest([string]$Subkey) {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($Subkey)
    if (!$key) { return 'absent' }
    try {
        $entries = foreach ($name in ($key.GetValueNames() | Sort-Object)) {
            @($name, $key.GetValueKind($name), $key.GetValue($name,$null,'DoNotExpandEnvironmentNames')) |
                ConvertTo-Json -Compress
        }
        Get-Digest ($entries -join "`n")
    } finally { $key.Dispose() }
}
$state = [ordered]@{
    user = Get-Digest ([Security.Principal.WindowsIdentity]::GetCurrent().User.Value)
    directory = Get-Digest $dir.ToUpperInvariant()
    path = Get-Digest ([Environment]::GetEnvironmentVariable('Path','User'))
    startup = Get-RegistryDigest 'Software\Microsoft\Windows\CurrentVersion\Run'
    uri = Get-RegistryDigest 'Software\Classes\wumode-core\shell\open\command'
    legacy_uri = Get-RegistryDigest 'Software\Classes\witchup-core\shell\open\command'
    skill = Get-FileDigest (Join-Path $HOME '.agents\skills\wumode\SKILL.md')
    legacy_skill = Get-FileDigest (Join-Path $HOME '.agents\skills\witchup\SKILL.md')
    client = Get-FileDigest (Join-Path $HOME '.local\bin\wumode.exe')
    legacy_client = Get-FileDigest (Join-Path $HOME '.local\bin\witchup.exe')
}
if ($Stage -notin 'Before','BeforeUpdate') {
    if (!$Baseline) { throw 'A prior baseline is required' }
    $before = Get-Content -LiteralPath $Baseline -Raw | ConvertFrom-Json
    if ($Stage -eq 'Updated') {
        if ($before.stage -ne 'BeforeUpdate' -or $before.products -ne 1 -or
            $before.publisher -ne $SignerThumbprint -or $before.internal -ne [bool]$InternalSigned) {
            throw 'Unexpected update baseline or publishing channel'
        }
    } elseif ($before.stage -ne 'Before') { throw 'Expected a clean baseline' }
    foreach ($name in $state.Keys) {
        if ($before.state.$name -ne $state[$name]) { throw "Unexpected change to $name" }
    }
}
$installer = New-Object -ComObject WindowsInstaller.Installer
$products = @($installer.RelatedProducts('{ECA12882-FCC1-4D25-BA99-425069625DCC}') | ForEach-Object { $_ })
# A rolled-back MSI can leave an advertised product outside RelatedProducts.
# Check the current user's registration independently, without a repair query.
$productRoot = 'HKCU:\Software\Microsoft\Installer\Products'
$registrations = @(
    if (Test-Path -LiteralPath $productRoot) {
        Get-ChildItem -LiteralPath $productRoot | Where-Object {
            $_.GetValue('ProductName') -in @('WuMode Preview', 'Witchup Desktop Preview')
        } | ForEach-Object { $_.PSChildName }
    }
)
if ($registrations.Count -ne $products.Count) {
    throw 'Windows Installer registration and upgrade family disagree. Check for an incomplete rollback.'
}
if ($products.Count -eq 1) {
    # Windows Installer stores the first three GUID fields reversed and swaps
    # adjacent hex characters in the remaining bytes.
    $hex = ([guid]$products[0]).ToString('N')
    $packed = -join $hex[7..0 + 11..8 + 15..12]
    $packed += $hex.Substring(16) -replace '(.)(.)', '$2$1'
    if ($packed -ne $registrations[0] -or $installer.ProductState($products[0]) -ne 5) {
        throw 'Unexpected product identity or incomplete Windows Installer registration'
    }
}
$keyPath = 'HKCU:\Software\Witchup\DesktopPreview'
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'WuMode Preview.lnk'
$files = 'WuMode.exe','WuMode-File-Worker.exe','components.json','Recovery.txt','ThirdPartyNotices.txt'
if ($Stage -in 'Installed','BeforeUpdate','Updated') {
    if (!$Version -or $SignerThumbprint -notmatch '^[0-9a-f]{40}$' -or $products.Count -ne 1) {
        throw 'Expected version, signer and exactly one installed product'
    }
    $values = Get-ItemProperty -LiteralPath $keyPath
    if ($installer.ProductInfo($products[0],'VersionString') -ne $Version -or
        $values.InstallLocation.TrimEnd('\') -ne $dir -or $values.Worker -ne $Version -or
        $values.Manifest -ne $Version -or !(Test-Path -LiteralPath $shortcut -PathType Leaf)) {
        throw 'Installed version, location or shortcut mismatch'
    }
    & (Join-Path $PSScriptRoot 'check-shortcut.ps1') $shortcut $dir
    $images = $files[0..1]
    if (Test-Path -LiteralPath (Join-Path $dir 'WuMode-MFT.exe')) {
        $images += 'WuMode-MFT.exe'
        $files += 'WuMode-MFT.exe'
    }
    foreach ($name in $files) {
        $file = Join-Path $dir $name
        if (!(Test-Path -LiteralPath $file -PathType Leaf)) { throw "Missing $name" }
        if ($name.EndsWith('.exe')) {
            $sig = Get-AuthenticodeSignature -LiteralPath $file
            if ($sig.Status -ne 'Valid' -or !$sig.TimeStamperCertificate -or
                $sig.SignerCertificate.Thumbprint -ne $SignerThumbprint) { throw "Invalid signature for $name" }
        }
    }
    $manifest = Get-Content -LiteralPath (Join-Path $dir 'components.json') -Raw | ConvertFrom-Json
    $internal = $manifest.PSObject.Properties['internal_signed'] -and $manifest.internal_signed
    if ($manifest.rehearsal -ne [bool]$InternalSigned -or $internal -ne [bool]$InternalSigned -or
        $manifest.version -ne $Version -or
        (Compare-Object $images $manifest.components.path -CaseSensitive)) { throw 'Invalid inventory' }
    foreach ($component in $manifest.components) {
        if ($component.sha256 -ne (Get-FileDigest (Join-Path $dir $component.path))) { throw 'Component changed' }
    }
} else {
    if ($products.Count -or (Test-Path -LiteralPath $keyPath) -or (Test-Path -LiteralPath $shortcut)) {
        throw 'Unexpected desktop registration or shortcut'
    }
    $files += 'WuMode-MFT.exe'
    foreach ($name in $files) {
        if (Test-Path -LiteralPath (Join-Path $dir $name)) { throw "Unexpected $name" }
    }
}
$record=[ordered]@{ stage=$Stage; state=$state; products=$products.Count }
if ($Stage -eq 'BeforeUpdate') {
    $record.publisher=$SignerThumbprint
    $record.internal=[bool]$InternalSigned
    $record.version=$Version
    $record.inventory=Get-FileDigest (Join-Path $dir 'components.json')
}
$record | ConvertTo-Json
