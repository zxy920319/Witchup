#requires -Version 7.2
# Exactly one per-user MSI transaction. Recovery observes the transaction
# outcome and never invokes the installer a second time.
[CmdletBinding(DefaultParameterSetName='Switch')]
param(
    [Parameter(Mandatory)][string]$Directory,
    [Parameter(Mandatory)][string]$Baseline,
    [Parameter(Mandatory)][version]$From,
    [Parameter(Mandatory)][version]$To,
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{64}$')][string]$FromManifest,
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{64}$')][string]$ToManifest,
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{40}$')][string]$SignerThumbprint,
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{64}$')][string]$PackageSha256,
    [Parameter(Mandatory,ParameterSetName='Switch')][string]$Package,
    [Parameter(Mandatory,ParameterSetName='Recover')][switch]$Recover,
    [Parameter(ParameterSetName='Recover')][string]$RepairPackage,
    [switch]$LocalPreview,
    [switch]$InternalSigned
)
$ErrorActionPreference='Stop'
Set-StrictMode -Version Latest
if (![Environment]::Is64BitProcess -or $To -le $From -or
    $To.Revision -ne -1 -or $From.Revision -ne -1 -or $From.Build -lt 0 -or $To.Build -lt 0) {
    throw 'Expected a newer three-part version and x64 PowerShell'
}
$root=(Resolve-Path -LiteralPath $Directory).Path
$dataRoot=[Environment]::GetFolderPath('LocalApplicationData')
$data=Join-Path $dataRoot 'app.wumode.desktop.preview'
$legacyData=Join-Path $dataRoot 'app.witchup.desktop.preview'
if (!(Test-Path -LiteralPath $data -PathType Container) -and (Test-Path -LiteralPath $legacyData -PathType Container)) {
    $data=$legacyData
}
$marker=Join-Path $data 'update.pending'
$manifest=Join-Path $root 'components.json'
$exe=Join-Path $root 'WuMode.exe'
# Explicit, local-only continuity for the existing Witchup developer installation.
# Never infer a trusted pin from the supplied MSI or its release metadata.
$previewPin='AD6595FD8B826D0EFD29A8ADA22C9AB141B9BB6AF24EDA9DC52BEE3FFBC1F903'
function Assert-PreviewSigner($Signature) {
    if ($Signature.Status -ne 'Valid' -or !$Signature.TimeStamperCertificate -or
        $Signature.SignerCertificate.Thumbprint -ne $SignerThumbprint -or
        $Signature.SignerCertificate.GetCertHashString('SHA256') -ne $previewPin) {
        throw 'Local Preview publisher mismatch'
    }
}
if ($LocalPreview) {
    if ($InternalSigned -or $root -ne (Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'WuMode Preview')) {
        throw 'Expected existing local Preview installation'
    }
    Assert-PreviewSigner (Get-AuthenticodeSignature -LiteralPath $exe)
}
function Assert-Health([version]$Version,[string]$Digest) {
    $result=& "$PSScriptRoot/update-health.ps1" -Directory $root -Version $Version.ToString() -ManifestSha256 $Digest -SignerThumbprint $SignerThumbprint -Baseline $Baseline -InternalSigned:$InternalSigned -PreviousVersion:($Version -eq $From) | ConvertFrom-Json
    if ($Version -eq $To -and !$InternalSigned -and !$result.receiver_verified) { throw 'Receiver not verified' }
    if (!$result.runtime_verified -or !$result.registration_verified) { throw 'Unconfirmed runtime or registration' }
}
# Inspect the actual locked MSI before recording an installation or repair.
function Assert-TargetPackage([string]$Path) {
    & "$PSScriptRoot/check-layout.ps1" $Path $To.ToString() -IncludeMft:(!$InternalSigned)
    if ($InternalSigned) { return }
    $extract = Join-Path ([IO.Path]::GetTempPath()) ("preflight-" + [guid]::NewGuid().ToString('N'))
    $argsList = '/a "' + $Path + '" /qn /norestart TARGETDIR="' + $extract + '"'
    $proc = Start-Process -FilePath (Join-Path ([Environment]::SystemDirectory) 'msiexec.exe') -ArgumentList $argsList -Wait -PassThru -WindowStyle Hidden
    if ($proc.ExitCode) { throw "Preflight extraction failed ($($proc.ExitCode))" }
    $dirs = @(Get-ChildItem -LiteralPath $extract -Filter components.json -File -Recurse)
    if ($dirs.Count -ne 1) { throw 'Expected one target inventory' }
    $result = & "$PSScriptRoot/update-health.ps1" -Directory $dirs[0].DirectoryName -Version $To.ToString() -ManifestSha256 $ToManifest -SignerThumbprint $SignerThumbprint -PayloadOnly | ConvertFrom-Json
    if (!$result.receiver_verified) { throw 'Receiver preflight failed' }
}
function Get-ColdCheckpoint([string]$Pin) {
    $lock=[IO.File]::Open($exe,'Open','Read','Read')
    try {
        $inventoryBytes=[IO.File]::ReadAllBytes($manifest)
        if ([Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($inventoryBytes)) -ne $Pin) { throw 'Inventory changed' }
        $inventory=[Text.Encoding]::UTF8.GetString($inventoryBytes) | ConvertFrom-Json
        $entry=@($inventory.components | Where-Object path -CEQ 'WuMode.exe')
        if ($entry.Count -ne 1 -or (Get-FileHash -InputStream $lock).Hash -ne $entry[0].sha256) { throw 'Host changed' }
        $report=@{operation='quiescence';directory=$data} | ConvertTo-Json -Compress | & $exe --update-check | ConvertFrom-Json
        if ($LASTEXITCODE -ne 0 -or $report.decision -ne 'idle' -or $report.checkpoint -notmatch '^[0-9a-f]{64}$') {
            throw "Cannot confirm idle state (exit $LASTEXITCODE, report $($report | ConvertTo-Json -Compress)). Keep current data."
        }
        $report.checkpoint
    } finally { $lock.Dispose() }
}
function Get-BootStamp {
    (Get-CimInstance -ClassName Win32_OperatingSystem -Property LastBootUpTime).LastBootUpTime.ToUniversalTime().Ticks.ToString()
}
function Assert-LocalFolder([string]$Path) {
    $item=Get-Item -LiteralPath $Path
    if (!$item.PSIsContainer -or $item.FullName -notmatch '^[A-Za-z]:\\' -or
        [IO.DriveInfo]::new($item.Root.FullName).DriveType -ne 'Fixed') { throw 'Expected a local directory' }
    while ($item) {
        if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Redirected folder' }
        $item=$item.Parent
    }
}
function Save-Record([string]$Path,$Body) {
    $pending=$Path+'.'+[guid]::NewGuid().ToString('N')+'.part'
    $stream=[IO.File]::Open($pending,'CreateNew','Write','None')
    try {
        $bytes=[Text.Encoding]::UTF8.GetBytes(($Body | ConvertTo-Json -Compress))
        $stream.Write($bytes,0,$bytes.Length)
        $stream.Flush($true)
    } finally { $stream.Dispose() }
    [IO.File]::Move($pending,$Path)
}
Assert-LocalFolder $root
Assert-LocalFolder $data
if (!(Test-Path -LiteralPath (Join-Path $data 'wumode.db') -PathType Leaf) -and
    !(Test-Path -LiteralPath (Join-Path $data 'witchup.db') -PathType Leaf)) { throw 'Missing desktop state' }
$gate=[IO.File]::Open((Join-Path $data 'update.lock'),'Open','ReadWrite','None')
try {
    $prior=Get-Content -LiteralPath $Baseline -Raw | ConvertFrom-Json
    if ($prior.stage -eq 'BeforeUpdate' -and
        ($prior.version -ne $From.ToString() -or $prior.inventory -ne $FromManifest)) {
        throw 'Update baseline is for a different source package'
    }
    $intent=[ordered]@{
        from=$From.ToString(); to=$To.ToString(); old=$FromManifest; target=$ToManifest
        package=$PackageSha256; publisher=$SignerThumbprint; internal=[bool]$InternalSigned
        baseline=(Get-FileHash -LiteralPath $Baseline).Hash
    }
    if ($LocalPreview) { $intent['localPreviewPin']=$previewPin }
    if ($Recover) {
        $record=Get-Content -LiteralPath $marker -Raw | ConvertFrom-Json
        if (!$LocalPreview -and $record.PSObject.Properties['localPreviewPin']) { throw 'Expected LocalPreview recovery' }
        foreach ($key in $intent.Keys) {
            if ($record.$key -ne $intent[$key]) { throw 'Recovery inputs differ from the original operation' }
        }
        if ($record.id -notmatch '^[0-9a-f]{32}$') { throw 'Invalid operation identifier' }
        $receipt=Join-Path $data "update-$($record.id).exit"
        if (!(Test-Path -LiteralPath $receipt -PathType Leaf)) {
            $started=Join-Path $data "update-$($record.id).started"
            if ((Get-BootStamp) -eq $record.boot) {
                if (Test-Path -LiteralPath $started -PathType Leaf) {
                    $launch=Get-Content -LiteralPath $started -Raw | ConvertFrom-Json
                    $active=Get-Process -Id $launch.process -ErrorAction SilentlyContinue
                    if ($active -and $active.StartTime.ToUniversalTime().Ticks.ToString() -eq $launch.created) {
                        throw 'The original installer is still running. Wait for it to finish.'
                    }
                }
                throw 'Missing exit receipt. Restart Windows before attempting read-only recovery.'
            }
            # A new boot fences the prior process. Infer only the installed state,
            # never an installer exit code. Health and data checks still follow.
            $code=$null
            $observed=(Get-FileHash -LiteralPath $manifest).Hash
            if ($observed -notin $FromManifest,$ToManifest) { throw 'Neither approved installation is present' }
        } else {
            $code=(Get-Content -LiteralPath $receipt -Raw | ConvertFrom-Json).exit
            if ($code -isnot [long] -and $code -isnot [int]) { throw 'Invalid installer receipt' }
        }
    } else {
        if (Test-Path -LiteralPath $marker) { throw 'An earlier update requires recovery' }
        $path=(Resolve-Path -LiteralPath $Package).Path
        Assert-LocalFolder (Split-Path $path)
        if ([IO.File]::GetAttributes($path) -band [IO.FileAttributes]::ReparsePoint) { throw 'Redirected installer' }
        if ([IO.Path]::GetExtension($path) -ne '.msi' -or $path.Contains('"')) { throw 'Expected local MSI' }
        $packageLock=[IO.File]::Open($path,'Open','Read','Read')
        try {
            if ((Get-FileHash -InputStream $packageLock).Hash -ne $PackageSha256) { throw 'MSI changed' }
            $sig=Get-AuthenticodeSignature -LiteralPath $path
            if ($LocalPreview) { Assert-PreviewSigner $sig }
            if ($sig.Status -ne 'Valid' -or !$sig.TimeStamperCertificate -or
                $sig.SignerCertificate.Thumbprint -ne $SignerThumbprint -or
                (!$InternalSigned -and !$LocalPreview -and $sig.SignerCertificate.Subject -eq $sig.SignerCertificate.Issuer)) {
                throw 'Untrusted installer'
            }
            Assert-TargetPackage $path
            Assert-Health $From $FromManifest
            $intent.boot=Get-BootStamp
            $intent.checkpoint=Get-ColdCheckpoint $FromManifest
            $intent.id=[guid]::NewGuid().ToString('N')
            $record=[pscustomobject]$intent
            $receipt=Join-Path $data "update-$($record.id).exit"
            $log=Join-Path $data "update-$($record.id).log"
            Save-Record $marker $record
            $msiexec=Join-Path ([Environment]::SystemDirectory) 'msiexec.exe'
            $argsList='/i "'+$path+'" /qn /norestart REBOOT=ReallySuppress /Lwe "'+$log+'"'
            $proc=Start-Process -FilePath $msiexec -WindowStyle Hidden -ArgumentList $argsList -PassThru
            try {
                if (!$proc.HasExited) {
                    Save-Record (Join-Path $data "update-$($record.id).started") @{
                        process=$proc.Id;created=$proc.StartTime.ToUniversalTime().Ticks.ToString()
                    }
                }
            } finally {
                $proc.WaitForExit()
                $code=$proc.ExitCode
                $proc.Dispose()
            }
            Save-Record $receipt @{exit=$code}
        } finally { $packageLock.Dispose() }
    }
    if ($code -in 3010,1641 -and (!$Recover -or (Get-BootStamp) -eq $record.boot)) {
        throw 'Restart required. Keep the pending record for post-restart recovery.'
    }
    if ($code -in 0,3010,1641 -or ($null -eq $code -and $observed -eq $ToManifest)) {
        $repair=Join-Path $data "update-$($record.id).repair"
        $repaired=Test-Path -LiteralPath $repair
        if ($repaired) {
            $boot=(Get-Content -LiteralPath $repair -Raw | ConvertFrom-Json).boot
            if (!$boot) { throw 'Invalid repair intent' }
            if (Test-Path -LiteralPath "$repair.exit") {
                $rc=(Get-Content -LiteralPath "$repair.exit" -Raw | ConvertFrom-Json).exit
                if (($rc -isnot [int] -and $rc -isnot [long]) -or $rc -notin 0,3010,1641) {
                    throw 'Repair failed. Preserve pending data for manual recovery.'
                }
            } else { $rc=$null }
            if ($rc -ne 0 -and (Get-BootStamp) -eq $boot) { throw 'Restart before inspecting repair outcome' }
        }
        try { Assert-Health $To $ToManifest } catch {
            if (!$Recover -or !$RepairPackage -or $code -ne 0 -or $repaired) { throw }
            $path=(Resolve-Path -LiteralPath $RepairPackage).Path
            Assert-LocalFolder (Split-Path $path)
            if ($path -notmatch '^[A-Za-z]:\\[^":]+\.msi$' -or
                ([IO.File]::GetAttributes($path) -band [IO.FileAttributes]::ReparsePoint)) {
                throw 'Expected original local MSI'
            }
            $lock=[IO.File]::Open($path,'Open','Read','Read')
            try {
                $sig=Get-AuthenticodeSignature -LiteralPath $path
                if ($LocalPreview) { Assert-PreviewSigner $sig }
                if ((Get-FileHash -InputStream $lock).Hash -ne $PackageSha256 -or
                    $sig.Status -ne 'Valid' -or !$sig.TimeStamperCertificate -or
                    $sig.SignerCertificate.Thumbprint -ne $SignerThumbprint -or
                    (!$InternalSigned -and !$LocalPreview -and $sig.SignerCertificate.Subject -eq $sig.SignerCertificate.Issuer)) {
                    throw 'Repair source mismatch'
                }
                Assert-TargetPackage $path
                $engine=New-Object -ComObject WindowsInstaller.Installer
                $products=@($engine.RelatedProducts('{ECA12882-FCC1-4D25-BA99-425069625DCC}') | ForEach-Object { $_ })
                $db=$engine.OpenDatabase($path,0)
                $view=$db.OpenView('SELECT `Value` FROM `Property` WHERE `Property` = ''ProductCode''')
                try { [void]$view.Execute(); $product=$view.Fetch().StringData(1) }
                finally { [void]$view.Close() }
                $location=Get-ItemPropertyValue -LiteralPath 'HKCU:\Software\Witchup\DesktopPreview' -Name InstallLocation
                if ($products.Count -ne 1 -or $products[0] -ne $product -or
                    $engine.ProductState($product) -ne 5 -or $engine.ProductInfo($product,'VersionString') -ne $To.ToString() -or
                    $location.TrimEnd('\') -ne $root.TrimEnd('\')) { throw 'Repair requires the registered target' }
                Save-Record $repair @{boot=Get-BootStamp;product=$product}
                $argsList='/fa "'+$path+'" /qn /norestart REBOOT=ReallySuppress /Lwe "'+$repair+'.log"'
                $proc=Start-Process -FilePath (Join-Path ([Environment]::SystemDirectory) 'msiexec.exe') -ArgumentList $argsList -WindowStyle Hidden -Wait -PassThru
                try { $rc=$proc.ExitCode; Save-Record "$repair.exit" @{exit=$rc} }
                finally { $proc.Dispose() }
                if ($rc -in 3010,1641) { throw 'Restart then run -Recover without repair' }
                if ($rc -ne 0) { throw 'Repair failed. Do not retry.' }
            } finally { $lock.Dispose() }
            Assert-Health $To $ToManifest
            $repaired=$true
        }
        $after=Get-ColdCheckpoint $ToManifest
        $decision=if ($null -eq $code) { 'target_verified_after_restart' } else { 'updated' }
        if ($repaired) { $decision='target_verified_after_repair_attempt' }
    } else {
        # A failed MSI may have rolled itself back. Never assume that it did.
        Assert-Health $From $FromManifest
        $after=Get-ColdCheckpoint $FromManifest
        $decision='previous_version_verified'
    }
    if ($after -ne $record.checkpoint) { throw 'Data changed. Preserve both versions and reconcile before opening.' }
    [IO.File]::Move($marker,(Join-Path $data "update-$($record.id).closed"))
    [ordered]@{operationId=$record.id;decision=$decision;installerExit=$code;replay=$false} | ConvertTo-Json -Compress
} finally { $gate.Dispose() }
