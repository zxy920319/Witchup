#requires -Version 7.2
param([string]$Directory,[string]$Release,[int]$DesktopPid,[string]$OfflineMsi)
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Windows.Forms
function Notify([string]$message) {
    [void][Windows.Forms.MessageBox]::Show($message,'Witchup Desktop')
}
function Confirm([string]$message) {
    [Windows.Forms.MessageBox]::Show($message,'Witchup Desktop','OKCancel') -eq 'OK'
}
$desktop=Get-Process -Id $DesktopPid
$exe=Join-Path $Directory 'witchup-desktop.exe'
$current=Join-Path $Directory 'components.json'
$from=(Get-Content -LiteralPath $current -Raw | ConvertFrom-Json).version
$r=Get-Content -LiteralPath $Release -Raw | ConvertFrom-Json
$publisher=(Get-AuthenticodeSignature -LiteralPath $exe).SignerCertificate.Thumbprint
if (!$publisher -or $r.publisher -ne $publisher -or $r.schema -ne 1 -or
    $r.channel -notin 'release','internal') { throw 'Wrong publisher or channel' }
if ([version]$r.version -le [version]$from) {
    Notify "当前版本 $from，所选版本 $($r.version)。没有可用的新版本。"
    exit 0
}
$internal=$r.channel -eq 'internal'
if ($internal -and !$OfflineMsi) { Notify '内部版本请选择离线安装包。'; exit 0 }
if (!(Confirm "从 $from 更新到 $($r.version)？ 环境 $($r.channel)  包摘要 $($r.sha256)")) { exit 0 }
$staged=& "$PSScriptRoot/stage-update.ps1" -Version $r.version -Sha256 $r.sha256 -SignerThumbprint $publisher -OfflineMsi $OfflineMsi -InternalSigned:$internal | ConvertFrom-Json
if ($staged.decision -ne 'staged') { throw 'Not staged' }
[Console]::WriteLine('staged')
$baseline=Join-Path $PSScriptRoot 'before.json'
& "$PSScriptRoot/check-machine.ps1" BeforeUpdate $Directory -Version $from -SignerThumbprint $publisher -InternalSigned:$internal | Set-Content -LiteralPath $baseline
$params=@{
    Directory=$Directory; Baseline=$baseline; From=$from; To=$r.version
    FromManifest=(Get-FileHash -LiteralPath $current).Hash; ToManifest=$r.manifest_sha256
    SignerThumbprint=$publisher; PackageSha256=$r.sha256; InternalSigned=$internal
}
$params | ConvertTo-Json | Set-Content -LiteralPath "$PSScriptRoot/operation.json"
if (!(Confirm "安装包已就绪。现在退出 Desktop 并安装 $($r.version)？安装期间请勿重新打开。")) { exit 0 }
[Console]::WriteLine('ready')
if ([Console]::ReadLine() -ne 'install') { exit 0 }
try {
    if (!$desktop.WaitForExit(60000)) { throw 'Desktop still running' }
    $result=& "$PSScriptRoot/switch-update.ps1" @params -Package $staged.path | ConvertFrom-Json
    $result | ConvertTo-Json | Set-Content -LiteralPath "$PSScriptRoot/result.json"
    $message=if ($result.decision -eq 'previous_version_verified') {
        "安装未成功，已确认恢复到 $from。"
    } else { "已更新到 $($r.version)。" }
    if (Confirm "$message 现在重新打开 Desktop？") {
        Start-Process -FilePath $exe -WorkingDirectory $Directory
    }
} catch {
    Notify "更新未完成。$($_.Exception.Message) 操作记录保存在 $PSScriptRoot"
    exit 1
}
