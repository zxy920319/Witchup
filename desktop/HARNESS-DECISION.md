# Native tool sessions and verifiable results

**Proposed for review · ASSISTANT-056**

This proposal changes the priority of the next migration step. It grants no permissions and does not change the published Spec, ticket acceptance or runtime defaults.

## Decision

Use the installed tool's supported noninteractive invocation and its own model connection whenever that route can satisfy the selected task. Witchup owns the job record, approval, launch, cancellation, outcome and delivery checks. The tool owns provider sign-in, model choice within the approved scope and provider communication. Avoid making a new Witchup credential store, model proxy or identical Windows sandbox a prerequisite for every adapter.

Start with Codex and DSH. Apply this same contract to Claude Code, Gemini CLI, Antigravity CLI and OpenCode as their installed versions are tested. Keep the existing independent Client-to-Hub path separate from calls initiated by Desktop. Hub pairing never proves model authorization.

## What the user can count on

1. **One request has one local record.** Persist the request, execution, device, snapshot, approval, lease, selected tool version, working root and required capabilities before launch. The exact same request returns its recorded state. A changed payload under the same key is rejected.
2. **Associate only the invocation Witchup starts.** Bind the process identity and creation time before releasing the process. Accept a native reference only from this invocation's documented start event. Correlate later events to it. Persist a scoped local fingerprint when correlation is needed. A tool without an ID can still finish a one-shot task under its Witchup execution ID. Show that native resume is unavailable. Never search session folders, pick the latest conversation or attach to another process. A resumable conversation would require separate scope and design.
3. **Deliver a usable result.** Validate the final event, refusal state, stream completeness and exit separately. Save the approved answer or artifact in the designated local result store with a receipt and access policy. A digest alone cannot reconstruct an answer. Project only an authorized result summary and status to Monitor and Hub. Keep raw streams, prompts, internal reasoning, secrets and native identifiers out of telemetry. A proposal may be complete with zero file edits.
4. **Verify side effects separately.** Tie a change to an isolated worktree, baseline and reviewed scope. Recheck approval immediately before application. Record actual writes, tests, commits, PRs and acceptance separately. A model's description of success cannot satisfy these checks.
5. **Recover without replay.** Once a result is durably stored, resend only unacknowledged events. After uncertain launch or write, freeze the step for reconciliation. Report cancelled only after the owned process tree has stopped. Lost connectivity does not authorize relaunch or an alternate model.

## Trust and access

| Route | Permitted use | Evidence required |
| --- | --- | --- |
| Existing isolated route | Tasks within verified file and network limits | Pinned executable and version, enforced restrictions, ownership and cancellation tests |
| Proposed native route | Explicitly trusted tool on a selected device for a stated kind of task | User approval for that tool, version, account context, data destination and residual access. Validate noninteractive completion, plugin and hook behavior, revocation, cancellation and result parsing |
| Unavailable | Required protection or model access cannot be demonstrated | Explain the missing capability locally. Other tools and offline features remain available |

Native execution may give the tool the user's file and network access. A separate working directory and Windows Job Object help with organization and termination. They do not prove file isolation. Treat the native program, its extensions and its model endpoint as trusted only after an explicit local decision. Do not silently relax an isolated job, inherit the entire host environment, enable unrestricted commands or allow a remote caller to select a weaker policy. Keep File Worker restrictions independent. An enforced read-only requirement still requires a verified read-only implementation.

## DSH first experiment

The [Headless configuration](https://github.com/deepseek-ai/deepseek-harness/blob/master/packages/bundle/headless/README.md) distinguishes an API key from a stored account. Test one approved synthetic question in the tool's documented native configuration with no file operations. Record only the authentication outcome, session association, final-answer validation, exit and cancellation evidence. Do not inspect account files, copy credentials, export a key, enable remote access or forward unrelated environment variables. A key-dependent configuration that cannot meet those conditions remains unavailable until its authorization path is reviewed. A separately billed API or model broker is optional and requires separate consent.

## Release gates and rollback

- First exercise a normal answer, refusal with exit zero, missing final event, mismatched native ID, absent native ID, timeout, cancellation, competing external instance, lost acknowledgement and host loss. Verify that every result is attached to one execution and no action repeats.
- Add a worktree edit only after the proposal path passes and the write permission is verified. For each installed version publish separate evidence for proposal, file access, write, network, cancellation and resume support.
- Review C07/C10 and AC-8, AC-23, AC-26 through AC-32 before enabling a new trust mode. Do not redefine the old isolated-login test as passed. Disabling native execution stops new launches. Preserve existing receipts and honor cancellation and reconciliation of in-flight jobs.
