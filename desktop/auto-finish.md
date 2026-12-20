# Single-ticket completion preview

In Task History select 自动完成 for a delegated execution. The native prompt identifies the ticket and execution. Declining keeps the previous setting. Turning it off invalidates pending checks. Pausing disables active choices until selected again. Worktree removal needs its own consent.

The Desktop timer requests reconciliation only for recorded executions with a terminal receipt chain and unacknowledged events or an outstanding checkout release. It never launches a tool, reads a conversation or takes over an external process. An existing lease prevents another worker from entering. An unknown result requires investigation. Recovery stops after three failed attempts.

## Original reporter

The originating Agent remains responsible for acceptance. Once it has verified the current criteria and any merge, it can send a reviewed evidence packet through `desktop/client/task.ps1 evidence` with the same operation ID, Desktop path and binary pin used for submission. Run it in the original native session on the delegated machine. Supply a single UTF-8 JSON object on stdin, at most 64 KiB. Only use material approved for Hub. Do not send prompts, native session identifiers, local paths or credentials.

| Field | Required value |
| --- | --- |
| execution | Original execution UUID as 16 bytes in network order |
| request_id | Fresh nonzero UUID for the completion attempt, stable across retries |
| passed, human_required | Boolean results of the reporter's checks. Only true and false respectively permit completion |
| summary | Verified result |
| evidence | Nonempty result per criterion ID and the four goal fields when applicable |
| merges | For code tickets provide PR number, head and result commit hashes and contribution using the Hub format |

The launcher needs a verified Desktop and pinned Client, project and device. An unconfigured build refuses the operation. Only the original reporting session can use its existing Hub permissions. The desktop WebView cannot submit evidence. This version does not generate test results, infer human approval, repair failed work, dispatch child tasks, or grant release permission.

Only `done` confirms success. If the reply is lost, inspect the original ticket and repeat the identical packet using the same request ID. The local ledger stores a digest and attempt state, without storing the packet body. A different packet cannot replace an uncertain submission. Reopening or retargeting invalidates the original context. A manual Hub completion does not retroactively grant automatic completion.

## Checks

Build witchup-file-worker before running the core tests on Windows. The tests in tools/proposal/completion.rs exercise synthetic Hub responses, duplicate delivery, cancellation and restart. The opt-in inspect_live_task check reads status and context only. UI tests mock IPC. Live completion requires an eligible delegated execution with genuine acceptance evidence.
