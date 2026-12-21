#requires -Version 7.2
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. "$PSScriptRoot/receiver-gate.ps1"
function Expect-Rejection([scriptblock]$Test, [string]$Pattern) {
    try { & $Test } catch {
        if ($_.Exception.Message -notmatch $Pattern) { throw }
        return
    }
    throw "Accepted unsafe input: $Pattern"
}
$policy = Get-Content "$PSScriptRoot/client-policy.json" -Raw | ConvertFrom-Json
$hash = $policy.approved[0].sha256
$signer = $policy.approved[0].publisher
Assert-ClientPolicy $policy $hash $signer
Expect-Rejection { Assert-ClientPolicy $policy ('a'*64) $signer } 'NOT_APPROVED'
Expect-Rejection { Assert-ClientPolicy $policy $hash ('b'*40) } 'NOT_APPROVED'
$policy.revoked = @($hash.ToUpperInvariant())
Expect-Rejection { Assert-ClientPolicy $policy $hash $signer } 'REVOKED'
$policy.min_protocol = 2
Expect-Rejection { Assert-ClientPolicy $policy $hash $signer } 'INVALID'
$ok = '{"protocol":1,"ready":true,"reason":"ready"}'
Assert-ReceiverReport $ok 0
Expect-Rejection { Assert-ReceiverReport $ok 45 } 'unavailable'
foreach ($bad in @($ok.Replace('true','false'), $ok.Replace('true','"true"'), $ok.Replace('1','2'), $ok.Replace('"ready"}','"client"}'))) {
    Expect-Rejection { Assert-ReceiverReport $bad 0 } 'unavailable'
}
Expect-Rejection { & "$PSScriptRoot/package.ps1" -ClientHash $hash -DesktopRpcHash '' } 'DesktopRpcHash'
'PASS receiver policy, revocation, startup protocol, readiness and missing RPC pin'
