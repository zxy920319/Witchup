#requires -Version 7.2
# Only run against local output from package.ps1, never an untrusted installer.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Msi, [string]$SignerThumbprint, [string]$InternalVerifier)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$Msi = (Resolve-Path -LiteralPath $Msi).Path
function Test-PackageSigner([string]$Path) {
    if ($InternalVerifier) {
        & "$PSScriptRoot/check-internal.ps1" $Path $SignerThumbprint $InternalVerifier
        return
    }
    $sig = Get-AuthenticodeSignature -LiteralPath $Path
    if ($sig.Status -ne 'Valid' -or !$sig.TimeStamperCertificate -or
        $sig.SignerCertificate.Thumbprint -ne $SignerThumbprint) { throw 'Package signature mismatch' }
}
if ($InternalVerifier -and (!$SignerThumbprint -or !$Msi.EndsWith('-internal.msi'))) {
    throw 'Specify an internal MSI and the expected signer'
}
if ($SignerThumbprint) {
    Test-PackageSigner $Msi
} elseif (!$Msi.EndsWith('-rehearsal.msi')) {
    throw 'Supply the expected release SignerThumbprint'
}
$out = Split-Path -Parent $Msi
$payload = Join-Path $out 'payload'
$inventory = Get-Content -LiteralPath (Join-Path $payload 'components.json') -Raw | ConvertFrom-Json
$images = @('WuMode.exe','WuMode-File-Worker.exe')
$includeMft = $inventory.components.path -ccontains 'WuMode-MFT.exe'
if ($includeMft) { $images += 'WuMode-MFT.exe' }
& "$PSScriptRoot/check-layout.ps1" -Msi $Msi -Version $inventory.version -IncludeMft:$includeMft
$root = Join-Path $out ('自检 空间 ' + [guid]::NewGuid().ToString('N'))
$log = "$root.log"
$task = Start-Process -FilePath msiexec.exe -ArgumentList "/a `"$Msi`" /qn /norestart TARGETDIR=`"$root`" /L*v `"$log`"" -PassThru -WindowStyle Hidden -Wait
if ($task.ExitCode) { throw "Administrative extraction failed ($($task.ExitCode))" }
$files = @(Get-ChildItem -LiteralPath $root -File -Recurse | Where-Object Extension -ne '.msi')
$expected = $images + @('components.json','ThirdPartyNotices.txt','Recovery.txt')
if (Compare-Object $files.Name $expected) { throw 'Unexpected package contents' }
$dir = ($files | Where-Object Name -eq 'components.json').DirectoryName
foreach ($file in $files) {
    $reference = Join-Path $payload $file.Name
    if ($file.DirectoryName -ne $dir -or (Get-FileHash -LiteralPath $reference).Hash -ne (Get-FileHash -LiteralPath $file.FullName).Hash) {
        throw 'Layout mismatch'
    }
}
$manifest = Get-Content -LiteralPath (Join-Path $dir 'components.json') -Raw | ConvertFrom-Json
if ($manifest.components.Count -ne $images.Count -or $manifest.source_commit -notmatch '^[a-f0-9]{40}$') { throw 'Invalid inventory' }
if ($manifest.rehearsal -ne (!$SignerThumbprint -or [bool]$InternalVerifier) -or
    ($manifest.PSObject.Properties['internal_signed'] -and $manifest.internal_signed -ne [bool]$InternalVerifier)) {
    throw 'Wrong distribution mode'
}
if (Compare-Object $manifest.components.path $images -CaseSensitive) {
    throw 'Unexpected inventory paths'
}
$expectedCode = 0
foreach ($component in $manifest.components) {
    $path = Join-Path $dir $component.path
    if ($SignerThumbprint) {
        Test-PackageSigner $path
        if ($component.signer -ne $SignerThumbprint) { throw 'Unexpected inventory signer' }
    }
    # Windows trust can change after packaging. Internal signatures and their
    # timestamps were checked independently above against the requested signer.
    $currentStatus = (Get-AuthenticodeSignature -LiteralPath $path).Status.ToString()
    if ($currentStatus -ne 'Valid') { $expectedCode = 22 }
    if ($component.sha256 -ne (Get-FileHash -LiteralPath $path).Hash -or
        (!$InternalVerifier -and $component.signature -ne $currentStatus)) {
        throw 'Invalid component metadata'
    }
}
if ($SignerThumbprint -and !$InternalVerifier) {
    . "$PSScriptRoot/receiver-gate.ps1"
    Assert-TaskReceiver $dir $manifest
}
function Test-DesktopCheck([string]$Exe,[int]$ExpectedCode) {
    $result = & $Exe --self-check | ConvertFrom-Json
    if ($LASTEXITCODE -ne $ExpectedCode -or $result.exit_code -ne $ExpectedCode -or
        $result.version -ne $manifest.version -or $result.protocol -ne 'WF01' -or
        $result.tool_trust -ne 'not_granted') { throw "Unexpected self-check for $Exe" }
}
$exe = Join-Path $dir 'WuMode.exe'
$isolated = Join-Path $root '独立测试'
New-Item -ItemType Directory -Path $isolated | Out-Null
$copy = Join-Path $isolated 'WuMode.exe'
Copy-Item -LiteralPath $exe -Destination $copy
$oldPath = $env:PATH
Push-Location $isolated
try {
    $env:PATH = "$env:SystemRoot\System32;$env:SystemRoot"
    Test-DesktopCheck $exe $expectedCode
    $client = & $exe --client-check | ConvertFrom-Json
    foreach ($signal in 'vault_startup','disksense_startup','session_desktop') {
        if ($client.legacy.$signal -notin 'present','absent','unknown') { throw 'Invalid legacy diagnostic' }
    }
    if ($LASTEXITCODE -notin 0,40 -or $client.changes -ne 0 -or $null -ne $client.installation.path_entry -or $client.tool_trust -ne 'not_granted') {
        throw 'Independent Client check failed'
    }
    Test-DesktopCheck $copy 21
    [IO.File]::WriteAllText((Join-Path $isolated 'WuMode-File-Worker.exe'),'invalid fixture')
    Test-DesktopCheck $copy 21
    $denied = '{"sources":[],"exclusions":[]}' | & $exe --migration-preflight | ConvertFrom-Json
    if ($LASTEXITCODE -ne 31 -or $denied.cutover -ne $false) {throw 'Unexpected activation'}
} finally {
    $env:PATH = $oldPath
    Pop-Location
}
Write-Output "PASS hashes, signatures, restricted PATH, missing and corrupt worker, invalid migration plan"
Write-Output $exe
