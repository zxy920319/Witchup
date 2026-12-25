#requires -Version 7.2
# One invocation per action. No prompts, API keys or raw control handles in argv.
[CmdletBinding()]
param(
    [Parameter(Mandatory,Position=0)][ValidateSet('submit','status','cancel','recover','history','evidence')][string]$Action,
    [Parameter(Mandatory)][guid]$OperationId,
    [Parameter(Mandatory)][string]$Desktop,
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{64}$')][string]$DesktopSha256,
    [switch]$NewPlan,
    [switch]$Follow
)
$ErrorActionPreference='Stop'
Set-StrictMode -Version Latest
if (!$IsWindows -or $OperationId -eq [guid]::Empty -or ($NewPlan -and $Action -ne 'submit')) {
    throw 'Invalid operation or platform'
}
$id=$OperationId.ToString('D')
$exe=(Resolve-Path -LiteralPath $Desktop).Path
if ($exe -notmatch '^[A-Za-z]:\\' -or [IO.Path]::GetFileName($exe) -ne 'WuMode.exe') {
    throw 'Expected an explicit local Desktop binary'
}
$local=[Environment]::GetFolderPath('LocalApplicationData')
$cache=Join-Path $local 'WuMode\ClientOperations'
$legacyCache=Join-Path $local 'Witchup\ClientOperations'
if (!(Test-Path -LiteralPath $cache) -and (Test-Path -LiteralPath $legacyCache)) {
    $cache=$legacyCache
}
foreach ($dir in (Split-Path $cache),$cache) {
    $item=[IO.Directory]::CreateDirectory($dir)
    if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Redirected operation store' }
}
$receipt=Join-Path $cache "$id.bin"
$entropy=[Text.Encoding]::UTF8.GetBytes("witchup-task-v1/$id/$($DesktopSha256.ToUpperInvariant())")
$scope=[Security.Cryptography.DataProtectionScope]::CurrentUser
$snapshot=Join-Path $cache "$id.history"
$historyEntropy=[Text.Encoding]::UTF8.GetBytes("witchup-history-v1/$id/$($DesktopSha256.ToUpperInvariant())")
if ($Action -eq 'history') {
    $savedBytes=[Security.Cryptography.ProtectedData]::Unprotect([IO.File]::ReadAllBytes($snapshot),$historyEntropy,$scope)
    $savedReport=[Text.Encoding]::UTF8.GetString($savedBytes) | ConvertFrom-Json
    [ordered]@{source='last_observation';live=$false;report=$savedReport} | ConvertTo-Json -Depth 7 -Compress
    return
}
function Start-Endpoint([string[]]$Arguments,[byte[]]$Body) {
    $info=[Diagnostics.ProcessStartInfo]::new($exe)
    $info.UseShellExecute=$false
    $info.RedirectStandardInput=$true
    $info.RedirectStandardOutput=$true
    $info.WorkingDirectory=Split-Path $exe
    foreach ($arg in $Arguments) { $info.ArgumentList.Add($arg) }
    if ($Arguments[0] -eq '--desktop-schedule-client') {
        # Windows can inherit the original pipe handles even when the child
        # has redirected streams. A live Desktop would hold the caller's EOF.
        $info.RedirectStandardError=$true
        if (!('Witchup.LaunchStreams' -as [type])) {
            Add-Type -Namespace Witchup -Name LaunchStreams -MemberDefinition @'
[System.Runtime.InteropServices.DllImport("kernel32.dll")]
public static extern IntPtr GetStdHandle(int id);
[System.Runtime.InteropServices.DllImport("kernel32.dll")]
public static extern bool GetHandleInformation(IntPtr handle, out uint flags);
[System.Runtime.InteropServices.DllImport("kernel32.dll")]
public static extern bool SetHandleInformation(IntPtr handle, uint mask, uint flags);
'@
        }
        $restore=@()
        try {
            foreach ($stream in -10,-11,-12) {
                $handle=[Witchup.LaunchStreams]::GetStdHandle($stream)
                [uint32]$flags=0
                if ([Witchup.LaunchStreams]::GetHandleInformation($handle,[ref]$flags) -and ($flags -band 1)) {
                    if (![Witchup.LaunchStreams]::SetHandleInformation($handle,1,0)) { throw 'Cannot isolate Desktop streams' }
                    $restore+=$handle
                }
            }
            $process=[Diagnostics.Process]::Start($info)
        } finally {
            foreach ($handle in $restore) { $null=[Witchup.LaunchStreams]::SetHandleInformation($handle,1,1) }
        }
    } else {
        $process=[Diagnostics.Process]::Start($info)
    }
    try {
        if ($info.RedirectStandardError) { $null=$process.StandardError.BaseStream.CopyToAsync([IO.Stream]::Null) }
        $process.StandardInput.BaseStream.Write($Body,0,$Body.Length)
        $process.StandardInput.Close()
        $line=$process.StandardOutput.ReadLineAsync()
        $timeout=if ($Arguments[0] -in '--recover-task','--attach-recovery','--task-evidence') { 180000 } else { 15000 }
        if (!$line.Wait($timeout) -or !$line.Result -or $line.Result.Length -gt 1536) {
            throw 'Desktop did not confirm the operation. Do not retry with another plan.'
        }
        # A schedule host stays alive. Only wait for the one-shot peer.
        if ($Arguments[0] -in '--local-task','--local-client-info','--attach-task','--attach-recovery' -and !$process.WaitForExit(5000)) {
            throw 'Unknown reply. Query the original operation.'
        }
        $line.Result
    } finally { $process.Dispose() }
}
function Send-Plan([byte[]]$Body,[bool]$Recover) {
    $session=[Diagnostics.Process]::GetCurrentProcess().SessionId
    $running=@(Get-Process -Name 'WuMode' -ErrorAction SilentlyContinue |
        Where-Object { $_.SessionId -eq $session -and $_.Path -eq $exe })
    if ($running.Count -gt 1) { throw 'Multiple Desktop processes. Wait for startup to finish.' }
    if ($running.Count -eq 1) {
        $mode=if ($Recover) { '--attach-recovery' } else { '--attach-task' }
        return Start-Endpoint @($mode,$running[0].Id.ToString()) $Body
    }
    $mode=if ($Recover) { '--recover-task' } else { '--desktop-schedule-client' }
    return Start-Endpoint @($mode) $Body
}
function Read-Plan {
    $source=[Console]::OpenStandardInput()
    $buffer=[byte[]]::new(6145)
    $size=0
    while ($size -lt $buffer.Length) {
        $n=$source.Read($buffer,$size,$buffer.Length-$size)
        if (!$n) { break }
        $size+=$n
    }
    if (!$size -or $size -ge $buffer.Length) { throw 'Missing or oversized canonical plan' }
    # Do not deserialize or log the prompt. Desktop validates canonical bytes.
    $end=[Array]::IndexOf($buffer,[byte]10,0,$size)
    if ($end -lt 0) { $end=$size }
    try {
        $header=[Text.Encoding]::UTF8.GetString($buffer,0,$end) | ConvertFrom-Json
        $execution=[Convert]::ToHexString([byte[]]$header.target.execution)
        if ($execution -ne $OperationId.ToString('N')) { throw 'Wrong execution' }
    } catch { throw 'Plan does not identify this operation' }
    $body=[byte[]]::new($size+2)
    $body[0]=45
    $body[1]=10
    [Array]::Copy($buffer,0,$body,2,$size)
    return ,$body
}
$pin=[IO.File]::Open($exe,'Open','Read','Read')
try {
    if ((Get-FileHash -InputStream $pin).Hash -ne $DesktopSha256) { throw 'Desktop binary changed' }
    if ($Action -eq 'evidence') {
        # The original reporting session supplies only the reviewed acceptance packet.
        $source=[Console]::OpenStandardInput()
        $buffer=[byte[]]::new(65537)
        $size=0
        while ($size -lt $buffer.Length) {
            $count=$source.Read($buffer,$size,$buffer.Length-$size)
            if (!$count) { break }
            $size+=$count
        }
        if (!$size -or $size -ge $buffer.Length) { throw 'Missing or oversized evidence packet' }
        [Array]::Resize([ref]$buffer,$size)
        $packet=[Text.Encoding]::UTF8.GetString($buffer) | ConvertFrom-Json
        if ([Convert]::ToHexString([byte[]]$packet.execution) -ne $OperationId.ToString('N')) {
            throw 'Unexpected execution'
        }
        $outcome=Start-Endpoint @('--task-evidence') $buffer
        if ($outcome -notin 'off','paused','verify','review','limit','done','stopped','waiting','offline','recovering') {
            throw 'Completion not confirmed. Reconcile the original request.'
        }
        [ordered]@{operationId=$id;completion=$outcome} | ConvertTo-Json -Compress
        if ($outcome -ne 'done') { exit 47 }
        return
    }
    if ($Action -eq 'recover' -or ($Action -eq 'submit' -and !(Test-Path -LiteralPath $receipt))) {
        $info=Start-Endpoint @('--local-client-info') ([byte[]]::new(0)) | ConvertFrom-Json
        if ($info.protocol -ne 1 -or $info.actions -notcontains $Action -or $info.ready -isnot [bool] -or !$info.ready) {
            throw "Desktop task protocol unavailable ($($info.reason)). No plan sent."
        }
    }
    if ($Action -eq 'recover') {
        $plan=Read-Plan
        $answer=Send-Plan $plan $true | ConvertFrom-Json
        if ($answer.PSObject.Properties['error'] -or $answer.operationId -ne $id -or $answer.replay -ne $false) {
            [ordered]@{operationId=$id;error='unknown';replay=$false} | ConvertTo-Json -Compress
            exit 44
        }
        [ordered]@{operationId=$id;phase=$answer.phase;replay=$false} | ConvertTo-Json -Compress
        return
    }
    if ($NewPlan) { $plan=Read-Plan }
    if ($NewPlan -and ![IO.File]::Exists($receipt)) {
        # Reserve before launch. Concurrent submissions cannot replace an operation.
        $file=[IO.File]::Open($receipt,'CreateNew','Write','None')
        $saved=$false
        try {
            $raw=Send-Plan $plan $false
            try {
                $key=$raw | ConvertFrom-Json
                if ($key.operationId -ne $id -or $key.version -ne 1) { throw 'Mismatch' }
            } catch { throw 'Unexpected operation handle' }
            $bytes=[Text.Encoding]::UTF8.GetBytes($raw)
            $sealed=[Security.Cryptography.ProtectedData]::Protect($bytes,$entropy,$scope)
            $file.Write($sealed,0,$sealed.Length)
            $file.Flush($true)
            $saved=$true
        } finally {
            $file.Dispose()
            # No submit has been sent yet. Remove only our incomplete reservation.
            if (!$saved) { [IO.File]::Delete($receipt) }
        }
    } else {
        $entry=Get-Item -LiteralPath $receipt
        if ($entry.Length -lt 1 -or $entry.Length -gt 8192 -or
            ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw 'Operation is not confirmed. Inspect Desktop before retrying.'
        }
        $bytes=[Security.Cryptography.ProtectedData]::Unprotect([IO.File]::ReadAllBytes($receipt),$entropy,$scope)
        if ($NewPlan) {
            $prior=[Text.Encoding]::UTF8.GetString($bytes) | ConvertFrom-Json
            $hash=[Security.Cryptography.SHA256]::Create()
            try { $digest=$hash.ComputeHash($plan,2,$plan.Length-2) }
            finally { $hash.Dispose() }
            if ($prior.operationId -ne $id -or
                [Convert]::ToHexString([byte[]]$prior.digest) -ne [Convert]::ToHexString($digest)) {
                throw 'Conflicting plan for an existing operation'
            }
        }
    }
    $last=$null
    do {
    $reply=Start-Endpoint @('--local-task',$Action.ToLowerInvariant()) $bytes
    $result=$reply | ConvertFrom-Json
    if ($result.PSObject.Properties['error']) {
        $code=switch ($result.error) {
            'denied' {41}
            'offline' {42}
            'expired' {43}
            'busy' {45}
            default {44}
        }
        [ordered]@{operationId=$id;error=$result.error} | ConvertTo-Json -Compress
        exit $code
    }
    if ($result.operationId -ne $id) { throw 'Unexpected operation reply' }
    if ($reply -cne $last) {
        $report=[ordered]@{
            operationId=$id;requestId=$result.requestId;project=$result.project
            phase=$result.phase;finished=$result.finished;answerAvailableInDesktop=$result.answerAvailableInDesktop
            events=$result.events;truncated=$result.truncated;observedAt=[DateTime]::UtcNow.ToString('o')
        } | ConvertTo-Json -Depth 5 -Compress
        $report
        $sealedReport=[Security.Cryptography.ProtectedData]::Protect([Text.Encoding]::UTF8.GetBytes($report),$historyEntropy,$scope)
        $temp="$snapshot.$([guid]::NewGuid().ToString('N'))"
        [IO.File]::WriteAllBytes($temp,$sealedReport)
        [IO.File]::Move($temp,$snapshot,$true)
        $last=$reply
    }
    if (!$Follow -or $result.finished) { break }
    $Action='status'
    Start-Sleep -Seconds 2
    } while ($true)
} finally { $pin.Dispose() }
