# Completed delegated checkouts

WI-016 covers C04 cleanup and C07 delegation. The host records the checkout only during an active, physically matched assignment. Task history addresses that execution by its existing cursor. No fallback searches disk for a similarly named directory.

The control database stores a DPAPI-protected locator and a per-execution choice. The default is off. The native confirmation names the checkout and branches. Turning the option off invalidates outstanding requests. While the main window is visible and idle the host checks opted-in records every minute. A missing client, stale evidence, offline response or busy checkout leaves the task outcome alone. Neither a completion click nor a local exit establishes a merge.

The permanent operation reuses the clean-checkout review without parking the tree. Before committing the intent it checks current Hub completion and GitHub delivery again, pins the reviewed files and compares the choice generation inside a write transaction. The database transition to deleting is the point after which cancellation cannot undo the operation. Only the pinned entries are disposed. Branch refs and the main checkout stay in place.

## Recovery

Reopen task history. A pending removal with both original names absent can be recorded as removed. If either remains, stop and inspect the checkout and its Git registration manually. An interruption can leave a partially removed tree. Do not retry by pathname, prune registrations, restore a parked tree over it, or reuse the original grant. Reverting the build stops the timer and cannot restore deleted uncommitted data. Preserve the control database and retained Git objects for investigation.

## Verification and release limits

- AC-1–4 and AC-6. Build witchup-file-worker and run `cargo test --locked -p witchup-core --lib tree_hold` on Windows with NTFS and Git. The tests use temporary repositories, synthetic grants and delivery evidence. They exercise manual and automatic removal, cancellation, changed files, repeated requests, interrupted operations and pathname reuse.
- AC-5–7. Run `npm test` and `npm run build` in desktop/ui. The component tests simulate IPC. Run `cargo check --locked -p witchup-desktop` after building the UI.
- The current Codex filter fixture is nested inside a protected repository. It must remain ineligible. A live eligible delegated checkout, authenticated completion from both sources, native dialogs, actual power loss and the four WI-017 switch combinations still require integration validation. Do not release this preview on the strength of the isolated tests.
