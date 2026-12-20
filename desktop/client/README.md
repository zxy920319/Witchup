# Local task transport

Run witchup-desktop.exe --local-client-info with redirected stdout before
submitting a new plan. Protocol 1 reports local prerequisites only. Exit 45
identifies an unavailable distribution, WebView2 or Client. No Hub permission
or remote protocol support is implied. Existing handles can still query or
cancel their live host if the installed Client subsequently disappears.

Release builds require a separately approved lowercase SHA-256 at build time
in WITCHUP_DESKTOP_RPC_V1_SHA256 for a signed .local\bin\witchup.exe under
the Windows profile implementing the desktop RPC contract. Leave it unset
until a compatible Client ships. Never substitute a discovery or fixture pin.
Debug builds use the adjacent witchup-client.exe and WITCHUP_CLIENT_SHA256.
A local RC without the independent RPC pin retains the approved adjacent Client
for the existing native task workflow. Its standalone submission interface
reports unavailable. With an RPC pin, failure of independent Client validation
never causes a fallback to the adjacent executable.
The host reopens and pins the executable for use. The launcher supplies the
canonical plan on stdin. Native approval remains with the Desktop user.

Use task.ps1 submit -NewPlan -OperationId <execution UUID> -Desktop <path>
-DesktopSha256 <digest> with the canonical plan on stdin. The launcher
connects to the running Desktop in this Windows session or starts it when
absent. Add -Follow to stream changed JSON snapshots every two seconds.
The first request submits once. All subsequent requests only read status.
Interrupting the stream leaves the task running.

Use status or cancel with the same operation ID, executable and digest
without sending the plan again. After restart or handle expiry, recover
accepts the exact original plan on stdin and queries the ledger without
submitting work. A running host must finish its active delegation first.
The external Client must provide the original plan and the desktop RPCs.

history reads the last observed progress snapshot for this operation under
the current Windows account, even after Desktop exits. It includes the
project, request, phase, bounded events and observation time. The snapshot
is historical, does not contact Hub and cannot confirm a later outcome.
Read the approved answer in Desktop when answerAvailableInDesktop is true.

Windows launch regression check
-------------------------------

Use an isolated Desktop identity and a temporary Hub binding. Start with
Desktop closed. Invoke submit from a process that captures both stdout and
stderr through pipes and waits for EOF (for example Go CombinedOutput).
Require the caller to return while Desktop is still running. In separate
processes, check status, reject a changed plan with the same operation ID,
then cancel during review. Confirm the final declined state in status,
history and Hub. A cancellation before approval has no execution ledger
to recover. Never resubmit the plan to manufacture a recovery result.
