#requires -Version 7.4
# Run from the authorized reporting session after reviewing the diff, tests and acceptance.
# This step never pushes, merges, takes over an execution, or releases a build.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][guid]$Project,
    [Parameter(Mandatory)][guid]$Device,
    [Parameter(Mandatory)][guid]$Ticket,
    [Parameter(Mandatory)][guid]$Execution,
    [Parameter(Mandatory)][guid]$Snapshot,
    [Parameter(Mandatory)][string]$Checkout,
    [Parameter(Mandatory)][int]$PullRequest,
    [Parameter(Mandatory)][string]$NoReleaseReason,
    [Parameter(Mandatory)][string]$Summary,
    [Parameter(Mandatory)][hashtable]$Evidence,
    [Parameter(Mandatory)][guid]$RequestId
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
function Invoke-WuModeDelivery([string]$Operation, [hashtable]$Body) {
    $cli = if (Get-Command wumode -ErrorAction SilentlyContinue) { 'wumode' } else { 'witchup' }
    $reply = $Body | ConvertTo-Json -Compress -Depth 20 |
        & $cli --device $Device --project $Project $Operation | ConvertFrom-Json -Depth 60
    if ($reply.device_id -ne $Device.ToString()) { throw 'Device mismatch' }
    return $reply
}
$identity = @{ticket_id=$Ticket.ToString()}
$context = Invoke-WuModeDelivery context $identity
$work = $context.context.ticket
if ($context.state -ne 'in_progress' -or $context.execution_id -ne $Execution.ToString() -or
    $context.snapshot_id -ne $Snapshot.ToString() -or $context.context_changed -or
    !$context.context.leaf -or $work.type -ne 'code' -or $work.project_id -ne $Project.ToString() -or
    $work.target_branch -cne 'main' -or !$work.definition.acceptance) { throw 'Review the current ticket and execution' }
foreach ($ac in $work.definition.acceptance) {
    if ($ac.check -or [string]::IsNullOrWhiteSpace($Evidence[$ac.id])) { throw "Review $($ac.id) separately" }
}
if ($Evidence['goal.status'] -ne 'achieved' -or !$Evidence['goal.result'] -or !$Evidence['goal.evidence'] -or !$Evidence['goal.gaps']) {
    throw 'Missing outcome review'
}
$remote = $context.context.repository.canonical_url
if ($remote -cnotmatch '^https://github\.com/([a-zA-Z0-9_.-]+/[a-zA-Z0-9_.-]+)\.git$') { throw 'Unsupported origin' }
$repository = $Matches[1]
if ((git -C $Checkout remote get-url origin) -cne $remote -or
    (git -C $Checkout branch --show-current) -cne $work.work_branch -or
    (git -C $Checkout status --porcelain)) { throw 'Wrong branch or dirty checkout' }
$pr = gh pr view $PullRequest -R $repository --json state,headRefOid,mergeCommit,baseRefName,headRefName,url,isCrossRepository | ConvertFrom-Json
if ($pr.state -ne 'MERGED' -or $pr.isCrossRepository -or !$pr.mergeCommit.oid -or
    $pr.baseRefName -cne 'main' -or $pr.headRefName -cne $work.work_branch -or
    $pr.headRefOid -ne (git -C $Checkout rev-parse HEAD)) { throw 'PR mismatch' }
git -C $Checkout fetch --quiet origin main
git -C $Checkout merge-base --is-ancestor $pr.mergeCommit.oid origin/main
$book = (Invoke-WuModeDelivery manage @{kind='delivery_status'}).context
$plan = $book.Plans.($Ticket.ToString())
if (!$plan -or (!$plan.Reason -and !$plan.Units -and $plan.Git -eq 'unknown')) {
    $null = Invoke-WuModeDelivery manage @{
        kind='delivery'; request_id=[guid]::NewGuid().ToString(); row_version=$book.Revision
        task=@{Action='plan'; Tickets=@($Ticket.ToString()); Targets=@{}; Reason=$NoReleaseReason
            Commits=@($pr.headRefOid,$pr.mergeCommit.oid); PRs=@($pr.url)}
    }
} elseif ($plan.Units -or $plan.Reason -ne $NoReleaseReason) { throw 'Review existing delivery plan' }
$receipt = Invoke-WuModeDelivery complete @{
    ticket_id=$Ticket.ToString(); execution_id=$Execution.ToString(); snapshot_id=$Snapshot.ToString()
    row_version=$context.row_version; request_id=$RequestId.ToString(); summary=$Summary; evidence=$Evidence
    merges=@(@{pr=$PullRequest;head=$pr.headRefOid;result=$pr.mergeCommit.oid;contribution=$Summary})
}
$after = Invoke-WuModeDelivery context $identity
$outcome = (Invoke-WuModeDelivery evidence $identity).evidence.Outcomes
if ($receipt.state -ne 'done' -or $after.state -ne 'done' -or $outcome.Merges.result -notcontains $pr.mergeCommit.oid) {
    throw 'Check the receipt before any retry'
}
foreach ($key in $Evidence.Keys) {
    if ($outcome.Evidence.$key -cne $Evidence[$key]) { throw "Recheck recorded evidence for $key" }
}
[pscustomobject]@{Ticket=$after.ticket_key;State=$after.state;PR=$pr.url;Result=$pr.mergeCommit.oid}
