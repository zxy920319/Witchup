#requires -Version 7.2
[CmdletBinding()]
param([switch]$PayloadOnly, [string]$WixArchive, [switch]$Rehearsal, [switch]$DownloadWix,
      [string]$SignerThumbprint, [uri]$TimestampServer, [string]$SignTool, [string]$InternalVerifier, [string]$ClientHash,
      [string]$DesktopRpcHash = $env:WUMODE_DESKTOP_RPC_V1_SHA256)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
function Get-CompatEnv([string]$New, [string]$Old) {
    $value = [Environment]::GetEnvironmentVariable($New)
    if ([string]::IsNullOrEmpty($value)) { $value = [Environment]::GetEnvironmentVariable($Old) }
    $value
}
if ([string]::IsNullOrEmpty($DesktopRpcHash)) { $DesktopRpcHash = Get-CompatEnv 'WUMODE_DESKTOP_RPC_V1_SHA256' 'WITCHUP_DESKTOP_RPC_V1_SHA256' }
$previousFlags = $env:CARGO_ENCODED_RUSTFLAGS
$previousWorker = Get-CompatEnv 'WUMODE_PACKAGE_WORKER' 'WITCHUP_PACKAGE_WORKER'
$previousCert = Get-CompatEnv 'WUMODE_WORKER_CERT_SHA256' 'WITCHUP_WORKER_CERT_SHA256'
$previousImage = Get-CompatEnv 'WUMODE_WORKER_IMAGE_SHA256' 'WITCHUP_WORKER_IMAGE_SHA256'
$previousMft = Get-CompatEnv 'WUMODE_MFT_IMAGE_SHA256' 'WITCHUP_MFT_IMAGE_SHA256'
$previousRpc = Get-CompatEnv 'WUMODE_DESKTOP_RPC_V1_SHA256' 'WITCHUP_DESKTOP_RPC_V1_SHA256'
if (!$Rehearsal -and !$InternalVerifier -and ($DesktopRpcHash -notmatch '^[a-fA-F0-9]{64}$' -or $DesktopRpcHash -match '^0+$')) {
    throw 'Task reception requires a separately approved -DesktopRpcHash.'
}
$previousClient = Get-CompatEnv 'WUMODE_CLIENT_SHA256' 'WITCHUP_CLIENT_SHA256'
if (!$Rehearsal -and !$InternalVerifier -and ($ClientHash -notmatch '^[A-Fa-f0-9]{64}$' -or $ClientHash -match '^0+$')) {
    throw 'A production build requires the reviewed Client SHA-256 (-ClientHash).'
}
. "$PSScriptRoot/receiver-gate.ps1"
$production = !$Rehearsal -and !$InternalVerifier
if ($production) {
    # Discovery and RPC use the same installed image but separate approvals.
    $independent = Get-CompatEnv 'WUMODE_INDEPENDENT_CLIENT_SHA256' 'WITCHUP_INDEPENDENT_CLIENT_SHA256'
    $skillPin = Get-CompatEnv 'WUMODE_EMBEDDED_SKILL_SHA256' 'WITCHUP_EMBEDDED_SKILL_SHA256'
    if ($independent -cne $DesktopRpcHash.ToLowerInvariant() -or
        $skillPin -cnotmatch '^[0-9a-f]{64}\z') {
        throw 'Review the discovery Client and embedded Skill pins for this RPC release.'
    }
    $policy = Get-Content "$PSScriptRoot/client-policy.json" -Raw | ConvertFrom-Json
    $bin = Join-Path ([Environment]::GetFolderPath('UserProfile')) '.local\bin'
    $client = Join-Path $bin 'wumode.exe'
    if (!(Test-Path -LiteralPath $client -PathType Leaf)) { $client = Join-Path $bin 'witchup.exe' }
    $publisher = (Get-AuthenticodeSignature -LiteralPath $client).SignerCertificate.Thumbprint
    Assert-ClientPolicy $policy $DesktopRpcHash $publisher
    if ((Get-FileHash -LiteralPath $client).Hash -ne $DesktopRpcHash) { throw 'CLIENT_HASH_MISMATCH' }
}
if ($Rehearsal) {
    if ($SignerThumbprint -or $TimestampServer -or $SignTool -or $InternalVerifier) { throw 'Rehearsal does not sign' }
} else {
    if ($SignerThumbprint -notmatch '^[a-fA-F0-9]{40}$' -or !$TimestampServer -or
        !$TimestampServer.IsAbsoluteUri -or $TimestampServer.Scheme -notin 'http','https' -or
        !$SignTool -or ![IO.Path]::IsPathFullyQualified($SignTool)) {
        throw 'Release requires SignerThumbprint, TimestampServer and an absolute SDK SignTool path'
    }
    $sdk = Get-AuthenticodeSignature -LiteralPath $SignTool
    if ($sdk.Status -ne 'Valid' -or $sdk.SignerCertificate.Subject -notmatch '(^|, )O=Microsoft Corporation(,|$)') {
        throw 'Expected Microsoft-signed SDK tool'
    }
}
function Set-PackageSignature([string]$Path) {
    if ($Rehearsal) { return }
    & $SignTool sign /sha1 $SignerThumbprint /fd SHA256 /tr $TimestampServer.AbsoluteUri /td SHA256 $Path
    if ($LASTEXITCODE) { throw 'Signing failed' }
    if ($InternalVerifier) {
        & "$PSScriptRoot/check-internal.ps1" $Path $SignerThumbprint $InternalVerifier
        return
    }
    $signature = Get-AuthenticodeSignature -LiteralPath $Path
    if ($signature.Status -ne 'Valid' -or !$signature.TimeStamperCertificate -or
        $signature.SignerCertificate.Thumbprint -ne $SignerThumbprint) { throw 'Unexpected signer or timestamp' }
}
Push-Location (Join-Path $PSScriptRoot '../..')
try {
    $source = git rev-parse HEAD
    if ($LASTEXITCODE -or !$source) { throw 'Cannot determine source revision' }
    $dirty = git status --porcelain --untracked-files=normal
    if ($LASTEXITCODE -or $dirty) { throw 'Build from a clean checkout' }
    if (!$WixArchive) { $WixArchive = Join-Path $PWD 'target/wix314-binaries.zip' }
    $out = Join-Path $PWD ('target/installer/' + [guid]::NewGuid().ToString('N'))
    $payload = Join-Path $out 'payload'
    $tools = Join-Path $out 'wix'
    New-Item -ItemType Directory -Path $payload | Out-Null
    if ($DownloadWix -and !(Test-Path -LiteralPath $WixArchive)) {
        Invoke-WebRequest 'https://github.com/wixtoolset/wix3/releases/download/wix3141rtm/wix314-binaries.zip' -OutFile $WixArchive
    }
    if ((Get-FileHash -LiteralPath $WixArchive).Hash -ne '6AC824E1642D6F7277D0ED7EA09411A508F6116BA6FAE0AA5F2C7DAA2FF43D31') {
        throw 'WiX 3.14.1 archive does not match the pinned Tauri digest'
    }
    Expand-Archive -LiteralPath $WixArchive -DestinationPath $tools
    $env:CARGO_ENCODED_RUSTFLAGS = @(
        "--remap-path-prefix=$($env:CARGO_HOME ?? (Join-Path $HOME '.cargo'))=/cargo"
        "--remap-path-prefix=$($env:RUSTUP_HOME ?? (Join-Path $HOME '.rustup'))=/rust"
        "--remap-path-prefix=$PWD=/witchup"
    ) -join [char]31
    npm --prefix desktop/ui ci --offline --no-audit --no-fund
    if ($LASTEXITCODE) {throw 'Offline UI restore failed'}
    npm --prefix desktop/ui run build
    if ($LASTEXITCODE) {throw 'UI build failed'}
    cargo build --offline --locked --release -p wumode-file-worker
    if ($LASTEXITCODE) {throw 'Worker build failed'}
    $env:WUMODE_PACKAGE_WORKER = Join-Path $payload 'WuMode-File-Worker.exe'
    Copy-Item -LiteralPath target/release/WuMode-File-Worker.exe -Destination $payload
    Set-PackageSignature $env:WUMODE_PACKAGE_WORKER
    # Rehearsals stay diagnostic-only even on a developer machine with local RC pins.
    $env:WUMODE_WORKER_CERT_SHA256 = $null
    $env:WUMODE_WORKER_IMAGE_SHA256 = $null
    $env:WUMODE_DESKTOP_RPC_V1_SHA256 = $null
    $env:WUMODE_CLIENT_SHA256 = $null
    $env:WUMODE_MFT_IMAGE_SHA256 = $null
    $images = @('WuMode.exe','WuMode-File-Worker.exe')
    $wixOptions = @()
    $features = @()
    if (!$Rehearsal -and !$InternalVerifier) {
        $publisher = (Get-AuthenticodeSignature -LiteralPath $env:WUMODE_PACKAGE_WORKER).SignerCertificate
        if (!$publisher -or $publisher.Thumbprint -ne $SignerThumbprint) { throw 'Worker publisher mismatch' }
        $env:WUMODE_WORKER_CERT_SHA256 = $publisher.GetCertHashString('SHA256')
        $env:WUMODE_WORKER_IMAGE_SHA256 = (Get-FileHash -LiteralPath $env:WUMODE_PACKAGE_WORKER).Hash
        $env:WUMODE_DESKTOP_RPC_V1_SHA256 = $DesktopRpcHash.ToLowerInvariant()
        $env:WUMODE_CLIENT_SHA256 = $ClientHash.ToLowerInvariant()
        cargo build --offline --locked --release -p wumode-core --bin WuMode-MFT
        if ($LASTEXITCODE) {throw 'MFT build failed'}
        $helper = Join-Path $payload 'WuMode-MFT.exe'
        Copy-Item -LiteralPath target/release/WuMode-MFT.exe -Destination $helper
        Set-PackageSignature $helper
        $env:WUMODE_MFT_IMAGE_SHA256 = (Get-FileHash -LiteralPath $helper).Hash
        $images += 'WuMode-MFT.exe'
        $wixOptions += '-dIncludeMft=1'
        $features = @('--features', 'local-rc')
    }
    cargo build --offline --locked --release -p wumode-desktop @features
    if ($LASTEXITCODE) {throw 'Desktop build failed'}
    Copy-Item -LiteralPath target/release/WuMode.exe -Destination $payload
    Set-PackageSignature (Join-Path $payload 'WuMode.exe')
    if ((git rev-parse HEAD) -ne $source -or (git status --porcelain)) {throw 'Source changed during build'}
    $version = (Get-Content desktop/shell/tauri.conf.json -Raw | ConvertFrom-Json).version
    if ($version -notmatch '^\d+\.\d+\.\d+$') { throw 'Invalid MSI version' }
    $files = foreach ($name in $images) {
        $path = Join-Path $payload $name
        $sig = Get-AuthenticodeSignature -LiteralPath $path
        if (!$Rehearsal -and !$InternalVerifier -and $sig.Status -ne 'Valid') { throw "Untrusted $name" }
        $bytes = [IO.File]::ReadAllBytes($path)
        $pe = [BitConverter]::ToInt32($bytes,60)
        if ([BitConverter]::ToUInt32($bytes,$pe) -ne 17744 -or [BitConverter]::ToUInt16($bytes,$pe+4) -ne 0x8664) {
            throw "$name is not an x64 PE"
        }
        foreach ($root in @($PWD.Path,$env:USERPROFILE,$env:CARGO_HOME,$env:RUSTUP_HOME)) {
            if ($root -and ([Text.Encoding]::UTF8.GetString($bytes).Contains($root) -or [Text.Encoding]::Unicode.GetString($bytes).Contains($root))) {
                throw "Build path found in $name. Rebuild with remapped paths."
            }
        }
        $file = Get-Item -LiteralPath $path
        [ordered]@{
            path=$name; architecture='x86_64'; version=$version; source_commit=$source
            sha256=(Get-FileHash -LiteralPath $file.FullName).Hash; signature=$sig.Status.ToString()
            signer=if($sig.SignerCertificate){$sig.SignerCertificate.Thumbprint}else{$null}
            license='Project terms unspecified'; attribution='WuMode contributors'
            protocol_min=$(if ($name -eq 'WuMode-MFT.exe') {'MFT1'} else {'WF01'})
            protocol_max=$(if ($name -eq 'WuMode-MFT.exe') {'MFT1'} else {'WF01'})
        }
    }
    $worker = & "$payload/WuMode-File-Worker.exe" --version
    if ($LASTEXITCODE -or ($worker -ne "wumode-file-worker $version WF01" -and $worker -ne "witchup-file-worker $version WF01")) { throw 'Worker protocol mismatch' }
    $check = & "$payload/WuMode.exe" --self-check | ConvertFrom-Json
    $code = $LASTEXITCODE
    if (($code -ne 0 -and !(($Rehearsal -or $InternalVerifier) -and $code -eq 22)) -or $check.exit_code -ne $code -or $check.protocol -ne 'WF01' -or $check.version -ne $version) {
        throw "Host self-check failed ($code)"
    }
    node desktop/installer/notices.mjs "$payload/ThirdPartyNotices.txt"
    if ($LASTEXITCODE) {throw 'Dependency notices failed'}
    Copy-Item -LiteralPath desktop/installer/Recovery.txt -Destination $payload
    $manifest = [ordered]@{
        schema=1; source='https://github.com/zxy920319/WuMode-Deck'; source_commit=$source
        version=$version; rehearsal=($Rehearsal -or [bool]$InternalVerifier); components=@($files)
        internal_signed=[bool]$InternalVerifier
        runtime=@{name='Microsoft Edge WebView2 Evergreen'; bundled=$false; repair='https://developer.microsoft.com/microsoft-edge/webview2/'}
        client='independent'; migration='no automatic cutover'; recovery='Recovery.txt'
        notices='ThirdPartyNotices.txt'; notices_sha256=(Get-FileHash "$payload/ThirdPartyNotices.txt").Hash
    }
    if ($production) {
        $manifest.client_policy = $policy
        $manifest.desktop_rpc_sha256 = $DesktopRpcHash.ToLowerInvariant()
        Assert-TaskReceiver $payload $manifest
    }
    $manifest | ConvertTo-Json -Depth 6 | Set-Content "$payload/components.json" -Encoding utf8NoBOM
    # Exercise the signed desktop and verified helper set before producing an MSI.
    if ($PayloadOnly) { Write-Output $payload; return }
    $obj = Join-Path $out 'Witchup.wixobj'
    $suffix = if ($Rehearsal) {'-rehearsal'} elseif ($InternalVerifier) {'-internal'} else {''}
    $msi = Join-Path $out "WuMode-$version-x64$suffix.msi"
    & "$tools/candle.exe" -nologo -arch x64 @wixOptions "-dVersion=$version" "-dPayload=$payload" -out $obj desktop/installer/Witchup.wxs
    if ($LASTEXITCODE) {throw 'WiX compilation failed'}
    & "$tools/light.exe" -nologo -ext WixUIExtension -cultures:en-us -spdb -out $msi $obj
    if ($LASTEXITCODE) {throw 'WiX link failed'}
    & "$PSScriptRoot/check-layout.ps1" -Msi $msi -Version $version -IncludeMft:($images.Count -eq 3)
    Set-PackageSignature $msi
    # Save the exact post-signing digests for independent release approval.
    # This unsigned handoff is never itself a trusted update source.
    if (!$Rehearsal) {
        [ordered]@{
            schema=1
            version=$version
            channel=$(if ($InternalVerifier) { 'internal' } else { 'release' })
            package=[IO.Path]::GetFileName($msi)
            sha256=(Get-FileHash -LiteralPath $msi -Algorithm SHA256).Hash
            manifest_sha256=(Get-FileHash -LiteralPath (Join-Path $payload 'components.json') -Algorithm SHA256).Hash
            publisher=$SignerThumbprint
            commit=$manifest.source_commit
        } | ConvertTo-Json | Set-Content -LiteralPath "$msi.release.json" -Encoding utf8NoBOM
    }
    Write-Output $msi
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $previousFlags
    $env:WUMODE_WORKER_CERT_SHA256 = $previousCert
    $env:WUMODE_WORKER_IMAGE_SHA256 = $previousImage
    $env:WUMODE_MFT_IMAGE_SHA256 = $previousMft
    $env:WUMODE_DESKTOP_RPC_V1_SHA256 = $previousRpc
    $env:WUMODE_CLIENT_SHA256 = $previousClient
    $env:WUMODE_PACKAGE_WORKER = $previousWorker
    Pop-Location
}
