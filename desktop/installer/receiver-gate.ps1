#requires -Version 7.2
# The signed MSI carries this policy in components.json. A loose file never
# grants runtime trust. The executable pins the selected digest separately.
function Assert-ClientPolicy($Policy, [string]$Digest, [string]$Publisher) {
    if ($Policy.schema -isnot [long] -or $Policy.schema -ne 1 -or
        $Policy.protocol -isnot [long] -or $Policy.protocol -ne 1 -or
        $Policy.min_protocol -isnot [long] -or $Policy.min_protocol -ne 1 -or
        $Policy.approved -isnot [array] -or $Policy.revoked -isnot [array]) {
        throw 'CLIENT_POLICY_INVALID'
    }
    if ($Digest -notmatch '^[a-f0-9]{64}\z' -or $Digest -match '^0+$' -or
        $Publisher -notmatch '^[a-f0-9]{40}\z') { throw 'CLIENT_IDENTITY_INVALID' }
    foreach ($hash in $Policy.revoked) {
        if ($hash -isnot [string] -or $hash -notmatch '^[a-f0-9]{64}\z') { throw 'CLIENT_POLICY_INVALID' }
        if ($hash -eq $Digest) { throw 'CLIENT_REVOKED' }
    }
    $match = @($Policy.approved | Where-Object { $_.sha256 -is [string] -and $_.sha256 -eq $Digest })
    if ($match.Count -ne 1 -or $match[0].publisher -isnot [string] -or
        $match[0].publisher -ne $Publisher) { throw 'CLIENT_NOT_APPROVED' }
}

function Assert-ReceiverReport([string]$Text, [int]$ExitCode) {
    $report = ConvertFrom-Json -InputObject $Text -ErrorAction Stop
    if ($report -isnot [pscustomobject] -or $report.protocol -isnot [long] -or
        $report.protocol -ne 1 -or $report.ready -isnot [bool] -or !$report.ready -or
        $report.reason -cne 'ready' -or $ExitCode -ne 0) {
        throw "Task receiver unavailable ($ExitCode): $($report.reason)"
    }
}

function Assert-LocalReceiver([string]$Directory, [switch]$StageOnly) {
    $app=Join-Path $Directory 'WuMode.exe'
    $staged=& $app --verify-staged-rpc | Out-String
    if($LASTEXITCODE -ne 0 -or $staged.Trim() -cne 'staged_rpc_verified=true'){
        throw 'Staged RPC Client verification failed'
    }
    $report=& $app --local-client-info | Out-String
    $code=$LASTEXITCODE
    if($StageOnly){
        $check=ConvertFrom-Json -InputObject $report -ErrorAction Stop
        if($code -eq 45 -and $check.protocol -is [long] -and $check.protocol -eq 1 -and
           $check.ready -is [bool] -and !$check.ready -and $check.reason -is [string] -and
           $check.reason -cin 'CLIENT_HASH_MISMATCH','CLIENT_NOT_FOUND'){
            Write-Warning "Offline candidate only. Installed receiver not verified ($($check.reason))."
            return
        }
    }
    Assert-ReceiverReport $report $code
}

function Assert-TaskReceiver([string]$Directory, $Manifest) {
    $bin = Join-Path ([Environment]::GetFolderPath('UserProfile')) '.local\bin'
    $client = Join-Path $bin 'wumode.exe'
    if (!(Test-Path -LiteralPath $client -PathType Leaf)) { $client = Join-Path $bin 'witchup.exe' }
    if (!(Test-Path -LiteralPath $client -PathType Leaf)) { throw 'CLIENT_NOT_FOUND' }
    $file = [IO.File]::Open($client,'Open','Read','Read')
    try {
        $hash = (Get-FileHash -InputStream $file).Hash
        $signature = Get-AuthenticodeSignature -LiteralPath $client
        if ($signature.Status -ne 'Valid') { throw 'CLIENT_SIGNATURE_INVALID' }
        Assert-ClientPolicy $Manifest.client_policy $hash $signature.SignerCertificate.Thumbprint
        if ($hash -ne $Manifest.desktop_rpc_sha256) { throw 'CLIENT_HASH_MISMATCH' }

        $start = [Diagnostics.ProcessStartInfo]::new((Join-Path $Directory 'WuMode.exe'))
        $start.UseShellExecute = $false
        $start.CreateNoWindow = $true
        $start.WorkingDirectory = $Directory
        $start.ArgumentList.Add('--local-client-info')
        $start.RedirectStandardOutput = $true
        $p = [Diagnostics.Process]::Start($start)
        try {
            $text = $p.StandardOutput.ReadToEndAsync()
            if (!$p.WaitForExit(30000)) { $p.Kill(); throw 'Receiver check timed out' }
            if (!$text.Wait(2000)) { throw 'Receiver output timed out' }
            Assert-ReceiverReport $text.Result $p.ExitCode
        } finally { $p.Dispose() }
    } finally { $file.Dispose() }
}
