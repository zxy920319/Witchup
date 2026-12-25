#requires -Version 7.2
# Read-only post-switch probes. Never repair, restore grants or retry work.
[CmdletBinding(DefaultParameterSetName='Installed')]
param(
    [Parameter(Mandatory)][string]$Directory,
    [Parameter(Mandatory)][string]$Version,
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{64}$')][string]$ManifestSha256,
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{40}$')][string]$SignerThumbprint,
    [Parameter(Mandatory,ParameterSetName='Installed')][string]$Baseline,
    [Parameter(Mandatory,ParameterSetName='Fixture')][switch]$PayloadOnly,
    [switch]$PreviousVersion,
    [switch]$InternalSigned
)
$ErrorActionPreference='Stop'
Set-StrictMode -Version Latest
$root=(Resolve-Path -LiteralPath $Directory).Path
$locks=[Collections.Generic.List[IO.FileStream]]::new()
function Lock-Component([string]$Name,[string]$Hash) {
    $path=Join-Path $root $Name
    if ([IO.File]::GetAttributes($path) -band [IO.FileAttributes]::ReparsePoint) { throw 'Redirected component' }
    $stream=[IO.File]::Open($path,'Open','Read','Read')
    $locks.Add($stream)
    if ((Get-FileHash -InputStream $stream).Hash -ne $Hash) { throw "Unexpected digest for $Name" }
    if ($Name.EndsWith('.exe')) {
        $signature=Get-AuthenticodeSignature -LiteralPath $path
        if ($signature.Status -ne 'Valid' -or !$signature.TimeStamperCertificate -or
            $signature.SignerCertificate.Thumbprint -ne $SignerThumbprint) { throw 'Unexpected publisher' }
    }
}
function Invoke-Probe([string]$Name,[string]$Argument) {
    $start=[Diagnostics.ProcessStartInfo]::new((Join-Path $root $Name))
    $start.UseShellExecute=$false
    $start.CreateNoWindow=$true
    $start.WorkingDirectory=$root
    $start.ArgumentList.Add($Argument)
    $start.RedirectStandardOutput=$true
    $start.Environment.Clear()
    $start.Environment['SystemRoot']=$env:SystemRoot
    $start.Environment['WINDIR']=$env:SystemRoot
    $start.Environment['PATH']=[Environment]::SystemDirectory
    $p=[Diagnostics.Process]::Start($start)
    try {
        $text=$p.StandardOutput.ReadToEndAsync()
        if (!$p.WaitForExit(30000)) {
            $p.Kill()
            throw 'Health probe timed out'
        }
        if ($p.ExitCode -ne 0 -or !$text.Wait(2000)) { throw "Health probe failed for $Name" }
        $text.Result.Trim()
    } finally { $p.Dispose() }
}
try {
    Lock-Component 'components.json' $ManifestSha256
    $manifest=Get-Content -LiteralPath (Join-Path $root 'components.json') -Raw | ConvertFrom-Json
    if ($manifest.version -cne $Version -or $manifest.rehearsal -ne [bool]$InternalSigned -or
        $manifest.components.Count -notin @(2,3)) { throw 'Wrong version or channel' }
    $images = @('WuMode.exe','WuMode-File-Worker.exe')
    if ($manifest.components.Count -eq 3) { $images += 'WuMode-MFT.exe' }
    foreach ($name in $images) {
        $record=@($manifest.components | Where-Object path -CEQ $name)
        if ($record.Count -ne 1 -or $record[0].version -cne $Version -or
            $record[0].architecture -cne 'x86_64') { throw 'Wrong component or architecture' }
        Lock-Component $name $record[0].sha256
    }
    if (!$PayloadOnly) {
        $prior=Get-Content -LiteralPath $Baseline -Raw | ConvertFrom-Json
        $stage=if ($prior.stage -eq 'BeforeUpdate') { 'Updated' } else { 'Installed' }
        $machine=& "$PSScriptRoot/check-machine.ps1" $stage $root -Version $Version -Baseline $Baseline -SignerThumbprint $SignerThumbprint -InternalSigned:$InternalSigned | ConvertFrom-Json
        if ($machine.products -ne 1) { throw 'Unexpected product registration' }
    }
    $hostReport=Invoke-Probe 'WuMode.exe' '--self-check' | ConvertFrom-Json
    $worker=Invoke-Probe 'WuMode-File-Worker.exe' '--version'
    if ($hostReport.version -cne $Version -or $hostReport.worker -cne 'verified' -or
        $hostReport.protocol -cne 'WF01' -or !$hostReport.webview2 -or $hostReport.exit_code -ne 0 -or
        $hostReport.tool_trust -cne 'not_granted' -or
        ($worker -cne "wumode-file-worker $Version WF01" -and $worker -cne "witchup-file-worker $Version WF01")) {
        throw 'Runtime and package disagree'
    }
    $checkReceiver = !$InternalSigned -and !$PreviousVersion
    if ($checkReceiver) {
        . "$PSScriptRoot/receiver-gate.ps1"
        Assert-TaskReceiver $root $manifest
    }
    [ordered]@{receiver_verified=$checkReceiver; version=$Version; protocol='WF01'; runtime_verified=$true; registration_verified=(!$PayloadOnly); replay=$false} | ConvertTo-Json -Compress
} finally {
    foreach ($stream in $locks) { $stream.Dispose() }
}
