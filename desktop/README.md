# WuMode Preview

## Read-only inventory and monitoring

The model filter includes weights, incomplete downloads, disabled files and possible cache blobs. The list and the directory breakdown share the same category selection. Precision is a hint from a filename. The preview has no authorized runtime model feed. Service health, residency and inference each display 未知 until a permitted source can report them. A listening port, a busy GPU and a matching filename cannot establish any of these states.

The Windows copy tests use disposable folders on two different volumes. If the checkout is under a protected directory such as .wumode, set WUMODE_TEST_SECOND_VOLUME to an existing local scratch directory outside that tree on the second volume. Only the test fixtures use this variable. The production grant checks still apply to both paths.

From 本机监控, open 文件盘点 or 查看已盘点的模型文件 and select 查看空间分布. The view groups matching paths by immediate child in the latest published index. Enter a directory to see its children. 返回上级 restores the previous page, keyboard focus and scroll position. Changing the search, category or scan resets the view to the inventory root. Each page shows up to 50 entries. Percentages use all matching logical bytes in the current directory, including entries on later pages. Hard links can contribute more than once. These numbers cannot predict space recovered by deleting files. The query accepts relative index keys and never opens a file from the displayed path.

In 扫描历史, 查看明细 opens the indexed row with the current filters. 返回扫描历史 restores focus to that scan. If another scan replaces the index, the view identifies the change. A partial index includes only the readable files. The last complete comparison baseline is retained. The optional second pass requires explicit content hashing and uses the same folder grant. Cancelling either pass revokes that grant.

The window sends cancellation for the displayed scan only. Tray cancellation targets the current scan. Slow inventory reads time out independently of task polling. When a monitor stop cannot be confirmed, the interface clears its local readings immediately and offers a retry for the same subscription. The tray can also stop sampling. A delegated task card keeps up to 32 phase changes in memory across window reconstruction. Opening this history cannot replay approvals.

The Windows shell lets you choose a local folder, run a one-time inventory, cancel it, and inspect the latest results and local scan history. Content hashing is opt-in. Closing the window hides it. Use the tray to restore the window, pause new scans, cancel the current scan or quit. A second launch restores the first instance.

Open 系统监控 and choose 开始监控 to sample the Windows host every two seconds or every ten seconds in the tray. CPU and rate counters need continuous samples. GPU shows the busiest engine across processes. Dedicated usage and capacity are machine totals from PDH and DXGI. These counters cannot identify a model or prove inference. Optional Windows services and port checks are off by default.

Server monitoring follows the current Hub device registration. Only a native register/renew response can supply hostMonitor. The desktop accepts an exact state topic over MQTT TLS on the bound Hub hostname and keeps short-lived credentials in memory. A subscription check ends on acknowledgement when monitoring is off. Active monitoring stores measurements only for the current device and source. Missing support, failed subscription and lost authorization leave local monitoring independent. Legacy standalone settings are ignored. A separate local resource-history.sqlite3 database rolls over after 24 hours, with expiry on writes, reads and periodic cleanup while the app runs. It stores aggregate resource measurements, timestamps, discontinuities and a source digest. Credentials, project content and process lists are excluded. Stopping disconnects and clears live readings. 查看本机历史 works offline. 清除历史 removes all stored host measurements after confirmation while monitoring is stopped.

The service list requests query-only status for EventLog, WSearch and wuauserv from the local Windows Service Control Manager. A separate bounded poll runs about every 15 seconds while monitoring. Unavailable status stays unknown. At the same cadence Windows IP Helper checks only whether TCP ports 11434 and 8188 have a local listener. No connection is opened and no addresses or process IDs are retained. If either address family is unavailable and no listener was observed, the result stays unknown. Neither service state nor a bound port establishes application identity, health or task activity. Switching device and connection generations is tested with synthetic sources only. No Home endpoint or command channel is enabled.

The GPU trend shows the busiest engine across adapters. The sampler groups Windows GPU engine counters by adapter, physical GPU and engine, adds the contributions to each engine and keeps the largest percentage. Process identifiers and counter names are discarded before publishing. Missing or invalid counters leave a gap. Utilization alone cannot establish which application is working.

Select a service to review its observations within the current in-memory history. Repeated polls of the same cached status appear once. Changing the device, source or grant clears the selection. Reconnecting requires a new generation. No extra service query is sent when opening details.

The Desktop process tree is a separate one-shot view inside an active local subscription. Windows Tool Help enumerates process relationships in memory. The host checks creation times along its own branch and returns at most 64 process IDs, parent IDs and thread counts. Unrelated processes, command lines and names are excluded from the response. The view clears on navigation, revocation or after 15 seconds. A parent relationship grants no authority to control that process.

Model files opens a read-only category filter on the latest completed directory inventory. It combines the current path search with extension-based classification before pagination. File sizes and counts in the header describe the whole scan. The filter neither reads weights nor queries a running model server.

Before starting, uncheck either optional group to omit its native queries for this subscription. Basic monitoring keeps CPU, memory, process count, volume capacity and network rates. The service option controls SCM and local listeners. The performance option controls disk throughput, GPU usage and dedicated memory. Stop and start again to change scope. Device authorization and external tool access remain separate.

Starting reserves a generation for six seconds. Sampling begins only when a visible window returns that generation on its first read. A lost start reply cannot enable tray sampling. Stopping cancels a reservation as well as an active subscription.

Open 本次任务活动 on a delegated request to see up to 32 phase changes for that card. Each entry contains an ordinal, local timestamp and phase. A rebuilt view receives the same list. Repeated notifications of the same phase do not add an entry. Activity is memory-only and cannot approve or replay an action. A stalled status snapshot prevents new approvals until the host responds again.

The [native session and result contract](HARNESS-DECISION.md) describes the local approval boundary and the current one-turn verification scope.

## Automatic patrol and space alerts

Open 系统监控 → 自动巡检 to select saved folders or enable hourly free-space checks on local fixed disks. The switch is independent of CPU monitoring. Confirm the scope in the native dialog. A session ends on exit. Selecting 持续授权 saves the approved IDs and thresholds with Windows user protection and restores them on the next normal launch. It does not configure Windows sign-in startup. New folders require confirmation. Turning the switch off revokes the plan and keeps scan history.

The host waits for five idle minutes, defers during high load, full-screen games and low battery, and checks when 24 hours have elapsed since the last matching complete scan. A disk alert can bring forward a check of authorized folders on that disk. The worker reads metadata only. Logical growth can differ from physical disk consumption. The comparison uses the true time between snapshots. A threshold of zero records history without folder growth notifications. Reports remain available under 巡检与报告.

For a disposable Windows integration check build the UI, the debug file worker and the desktop with the smoke feature. Run the smoke binary with `--patrol-smoke` to reload a two-directory permission, execute isolated scans, check a 1 GiB growth entry through the WebView, disable patrol and verify retained history. This does not install a shortcut or verify Windows toast delivery. Verify those separately on a signed installation.

## Build and test

Use Windows x64, MSVC, Windows SDK, WebView2, Rust stable with Cargo, Node and npm. From the repository root in PowerShell, build the Worker before the desktop host. The host embeds the SHA-256 of that local build. Rebuild the shell whenever the Worker changes.

```powershell
npm ci --prefix desktop/ui
npm --prefix desktop/ui run build
npm --prefix desktop/ui test
cargo build --locked -p wumode-file-worker
cargo build --locked -p wumode-desktop
cargo test --locked --workspace --all-targets -- --test-threads=1
cargo clippy --locked --workspace --all-targets -- -D warnings
```

For the core library suite use the fixed wrapper instead of calling `cargo test -p wumode-core --lib` directly. It rebuilds the matching debug Worker first, since those tests load `target/debug/WuMode-File-Worker.exe` directly. Extra arguments are passed to the test binary:

```powershell
./validation/test-core.ps1
./validation/test-core.ps1 review::dependencies::tree_hold --exact
```

Start the preview with `target/debug/WuMode.exe`. Use a disposable folder first. Run the tests on an ordinary Windows account that can create a temporary AppContainer. A nested sandbox may reject this operation. The host refuses to fall back to an unrestricted process. The debug image pin verifies local build consistency. Distribution remains disabled pending trusted signing and installation checks.

To run the optional desktop smoke test, close the preview first. Run `cargo run --locked -p wumode-desktop --features smoke`. This build opens a real webview, checks the IPC handshake and tray, hides the window, scans synthetic data, launches a second instance, revokes monitoring, destroys the main window and issues two restore requests. The rebuilt view must query the same completed scan without restarting monitoring or duplicating the window or history row. The smoke identifier is scoped to the build directory so tests in parallel worktrees do not wake each other. The restored WebView also starts monitoring, handles a tray revocation and stops a fresh grant from the page. Rebuild without the smoke feature for interactive use.

### Interrupted scan during window reconstruction

Build the regular Worker first. Then run the following in a debug checkout with a built UI.

```powershell
cargo build --locked -p wumode-core --example truncated_worker
cargo run --locked -p wumode-desktop --features smoke -- --fault
cargo build --locked -p wumode-desktop
```

The smoke build pins a separate test child that returns one complete response and exits partway through the next. The host destroys the window after the first file. It waits for the restored view to query the in-flight ID before continuing. Exit code zero requires one interruption for that ID, the original completed page, rejection of the partial page and exactly four host state transitions. Only the smoke build accepts this test mode. The production picker has no image parameter.

### Independent process lifetime

After building the regular Worker and UI, run `cargo test --locked -p wumode-desktop --features smoke --test lifetime -- --test-threads=1`. The test launches a separate fixture, checks that pausing blocks new scans while monitoring continues, then calls the same exit handler as the tray. The host checks that it released its hidden sampler. The fixture must answer a second request after Desktop exits. This checks process lifetime without accessing an installed AI tool or a real session. Rebuild the default desktop binary for interactive use.

### Signed Worker rehearsal

For a signed development build, provide both build-time pins as 64 hexadecimal digits from a reviewed signing record. `WUMODE_WORKER_IMAGE_SHA256` covers the final signed Worker file. `WUMODE_WORKER_CERT_SHA256` covers the primary publisher's DER certificate. A missing partner, zero digest or malformed pin fails the build. Keep private keys in the signing provider and keep machine-specific pins out of the repository.

Build the desktop with `--features smoke` and place a copy of the desktop binary alongside the separately signed `WuMode-File-Worker.exe` in a disposable directory. Run the copied desktop with `--verify-worker` first. Exit 0 requires the exact file, Windows Authenticode trust and a matching primary publisher. Exit 86 means verification failed or the build lacks a publisher pin. This mode does not start the Worker. Run the same smoke binary without arguments to exercise the isolated scan. An untrusted signer, a different publisher pin and a changed file must each fail verification. The launcher checks the digest again on the locked copy before execution.

The app never installs trust anchors. This exercise leaves distribution and release dispatch closed. Clear both build variables and rebuild the ordinary preview after testing.

## Boundaries

- The webview requests a native picker. It cannot provide a scan path or executable. A selection authorizes one traversal. Known private roots, offline entries, links and sensitive file names are skipped. Unknown custom locations need explicit exclusions at the core boundary. Keep private data outside test roots.
- The host enumerates authorised directories and holds directory handles while descending. The [rf-win notices](core/THIRD_PARTY.md) describe the adapted Windows listing logic. The host supplies the independent Worker with file handles. By default they grant attributes only. A content read requires a hashing request and an eligible file.
- The Worker runs in a [less privileged AppContainer](https://learn.microsoft.com/en-us/windows/win32/secauthz/implementing-an-appcontainer) with no capabilities. The host creates it suspended in a single-process job, verifies the token and job, records the launch and checks the grant. It provides only two inherited pipe handles. The binary protocol binds each fixed-size response to a job and sequence. A failed launch, invalid response or interrupted scan cannot publish a partial page.
- The local preview data directory contains wumode.db for scan receipts and historical totals, and inventory.db for rebuildable relative names and optional hashes. Startup reconciles unfinished scans without replay. File allocation is per path. Hard links may count more than once. Trends compare complete scans of the same volume, directory and exclusion set. If a volume goes missing, no inferred deletion is published.
- Ordinary inventory does not install services, migrate daily data, delete files or dispatch tools. No cloud provider, account or remote connection is needed for inventory. Network paths and volume-wide USN enumeration remain unavailable in this strict traversal.

For the legacy comparison, build both probes with `cargo build --locked --example scan --example compare`. Follow the [fixture prerequisites](../validation/README.md) and add `--desktop` to the comparison command.

For a local throughput sample build `cargo build --locked -p wumode-core --example profile` and run `python -I validation/compare.py <vault-repo> --profile`. The driver reuses 512 files of 64 KiB for three trials. The legacy timer covers collection and optional hashing. The desktop timer includes startup, an isolated Worker, handle validation and SQLite publication. Page time includes the first core query. Working sets are sampled for the core probe and its owned child at progress boundaries. Shared pages can be counted twice. Cancellation is measured from revocation after 32 results to return. These are development observations without webview rendering.

The post-completion review tests use Git for Windows and generated repositories only. The review library expects trusted local Git and occupancy evidence and grants no removal authority.

The Task Coordinator stores local intent, receipt, evidence digests and acknowledgement state in the control database. Startup marks ambiguous interrupted work for reconciliation and reserves its workspace. Run `cargo test --locked -p wumode-core --test round` for the one-shot process fixture. The test uses an isolated child and a disposable effect file. Baseline identities and the successful delivery chain use synthetic evidence. This synthetic test has no live model dispatcher, Hub reporter or proposal writer. Only trusted host code may supply scope, permission and evidence to the library.

The offline `installed` example accepts six pairs of locally selected executable paths and observed versions in Codex, DSH, Claude, Gemini, Antigravity and OpenCode order. Use `- -` for an unavailable tool. It records file identity and SHA-256 in memory, checks for replacement, and reports each entry independently. It never invokes a tool. Wrappers and paths through reparse points remain unverified. The segmented JSON tests use synthetic normalized events only. No account or native tool protocol is certified by these tests.

## Legacy staging rehearsal

Use the three pinned Git repositories as read-only source references. The driver needs Windows Python with pywin32 and Node for the legacy fixture code. Pass the Vault, public Assistant and internal Assistant repository paths in that order. From the repository root run

```powershell
cargo build --locked --example migrate
python -X utf8 -I validation/migration.py <vault-repo> <public-repo> <internal-repo>
```

The driver generates two sets of sample files. It uses old storage functions, an in-memory acknowledgement callback and stubs for unrelated modules. The new importer stages selected fields in memory. It checks SQLite backups including a committed WAL row, file aliases, compressed history, rule conflicts, pending audit events, archived scopes and execution IDs shared by both legacy versions. The hold test restores into an independent temporary copy. Closing the rehearsal discards staging. This cannot switch an installation, transfer trust, replay a task or resume a session. The CurrentUser interop test checks a synthetic .NET preimage in Rust. It does not cover other Windows users.

## Native Windows diagnostics

Use `cargo run --locked -p wumode-core --example attest` to check two exact reviewed Windows releases. The Codex profile follows only the two expected Junction targets to 0.175.0. The DSH profile verifies the 0.3.0-rc.5 wrapper as data and binds its signed Electron host to the ASAR header and CLI. Three independently signed native binaries have separate release pins. Runtime hashes are local build pins. A different build requires review. This adds no directory exception to the inventory Worker or generic registry.

The separate `profiles` example directly launches only the pinned images with fixed arguments, an isolated temporary profile and a Windows job. It checks version and help, and asks the Codex sandbox to run the test host's fixed file-access canary. The job establishes process ownership. The canary tests the ability to open one existing fixture for writing. Neither proves general filesystem containment, login or consent.

The `bridge` example reads a bounded binding from native stdin (device_id, project_id, session_id, ticket_id, execution_id, snapshot_id and row_version). It checks the observed non-expiring unified grant and active assignment using the existing native Agent's Client. The Client build has a local hash pin only. This is a read-only reconciliation check, with no endpoint for command forwarding, pairing or remote task creation. Keep bindings and receipts out of source control.

## One-shot integration fixture

The native `profiles` test host has a separate, opt-in mode for an explicitly authorized, public synthetic input. Its local operation key binds the Hub execution and fixture. A short validity window, matching live Client context and an existing login are required for Codex. The per-run Job includes a suspended launch receipt. Only the tool's normal login mechanism is used. DSH supports an anonymous refusal check and the isolated local fixture below. Approval and expiry are local test inputs. Neither the UI nor remote requests can select a command, model input, profile or working directory.

The parser accepts a single terminal sequence and checks the expected literal or strict counter object. Advisory items, tool activity and unknown results do not authorize any application. A separate narrow report path checks the recorded counter evidence and live binding, reports only the unresolved status and acknowledges the corresponding event after read-back. Keep the local ledger under the ignored target directory intact for reconciliation. This is a developer rehearsal, without a remote scheduling lease or production dispatcher.

`cargo test --locked -p wumode-core --test change` exercises two disposable Git repositories on Windows with Git for Windows at its default location. It uses synthetic receipts and a separate approval to test a single fixed change through a retained handle. This does not apply output from the live diagnostic.

### Migration coverage and recovery

The two disposable datasets include review-provider preferences, optional Home references, prior installation and repository identities, model benchmarks, worktree totals, inspection settings and background jobs. Each uses seven physical SQLite sources, sixteen JSON documents and one encrypted edit journal. The driver expects 47 rows (26 archived, 21 pending) and no additional rows on either repeated import. Provider keys, private session data, live endpoints and automatic actions are excluded. The tests hold exclusive locks on five synthetic private files. A separate unit test interrupts a disk-backed SQLite transaction and reopens the fixture three times. The desktop preview still has no live importer or cutover switch.

Both legacy review workers run against injected local channels. Review IDs, versions, origins and delivery states remain distinct. A missing result stays unknown. Unacknowledged reports remain in their original databases for reconciliation. The optional closing table is projected by ID only. No process list, session content or terminal operation is required. The driver constructs the interrupted-close row without starting a terminal.

The original Vault writes a synthetic CurrentUser journal. Rust checks the batch identifier, state and bounds, stages the original ciphertext as pending and refuses a damaged or mismatched journal. The driver sends a byte-identical copy through the old rollback routine inside a disposable project. It checks a changed destination, recovery from the interrupted state, exact UTF-8 bytes and a second rollback. The original journal must remain unchanged. This test grants no write authority to the importer.

The same driver runs both legacy explanation functions with injected evidence and inference callbacks. Compare with `cargo test --locked -p wumode-core --test explanation`. The native core retains a fixed CPU or Git summary and at most three pairs of messages in memory. Closing, changing the selection, revocation and expiry invalidate that context. A new selection starts empty. These fixtures exercise provider boundaries without contacting a model or migrating any conversation. UI integration and the other evidence types remain open.

Duplicate JSON keys cause rejection before projection in the Client, native event parser and staged documents. A one-shot diagnostic that does not return a new clean proposal now exits unsuccessfully, including cases with a zero tool exit code and advisory items. Reporting an unresolved observation does not authorize applying it.

### Optional startup check

The native bridge checks `projects --access` for exactly one unified connection matching the requested device and project. It requires a canonical HTTPS origin and a grant managed by that device. The first successful execution check pins the origin and grant ID in memory for that binding. Rechecks reject a different source or replacement grant. Settings display the origin but never receive the grant ID or connection list. A new process establishes its own first match.

Timed grants are display-only. The host checks the RFC 3339 deadline before and after the context read and when returning a snapshot. Settings independently clear the pairing at the deadline, including during stalled polls. The bridge still requires the non-expiring grant profile for reconciliation and progress writes.

WebView offline notifications clear the displayed pairing and invalidate pending Client responses. After an online notification, a visible window can check the original binding again. If the check was still busy or the window was hidden, use 重新核对原绑定. Connectivity notifications never authorize a task. Local scan cancellation and monitor revocation remain available. In a smoke build, adding `--recheck` to `--check-active` exercises the settings button and, for a matched binding, simulates offline and online notifications around a real read-only Client check. This leaves the machine's network connection unchanged.

Only a trusted native caller in the existing Agent context should launch the debug desktop with `--check-active`. Send the same bounded JSON binding as the bridge example on standard input, then close the pipe. A running instance only opens its window. Normal launches make no Client request. After a successful status and execution match, 设备与权限 shows the device and project IDs, observation time and selected scope flags. The original binding stays in native memory. 重新核对原绑定 repeats the read-only Client checks against that binding and clears the old display while checking. The window cannot supply a replacement identity. No task control is granted. Failure leaves local inventory available.

The settings dialog can cancel one scan or stop one monitoring subscription by generation without a Hub connection. Closing the dialog preserves either operation. Select 排除私密子目录 before picking a folder to exclude one or more subdirectories for both scan passes. Cancelling either picker cancels the entire request. The host checks both selections locally and sends no absolute folder names to the renderer. Unknown custom session locations require manual exclusion.

Open 设备与权限 → 模型连接设置 to save separate preferences for explanations and ticket reviews. Choose 本机解释 for CPU analysis. Use a direct HTTPS endpoint or anonymous HTTP on 127.0.0.1 (localhost maps to that address). Choose the root or /api for Ollama and the root or /v1 for OpenAI-compatible servers. To use a bearer token, save the protected slot, then add a generic credential in Windows Credential Manager with the displayed name as the address and the token as the password. Revisions and purposes have distinct names. Remove obsolete entries in Windows. Saving and clearing do not call a provider, authorize egress, modify Harness login or send settings to Hub.

In 本机监控, start sampling and wait for three CPU readings. Choose 解释本机 CPU 趋势 and inspect the native preview. Confirm only if the destination processes the request directly. The desktop cannot verify a server's internal forwarding. One request sends a fixed question and at most 30 readings summarized as count, latest, median and peak. It sends no paths or session data. Changing settings or stopping monitoring invalidates the request. Cancellation cannot recall sent data. The answer is displayed as text for up to ten minutes. No automatic retries or provider fallback.

读取一次本机 Ollama 状态 is independent. A native confirmation permits one anonymous read of 127.0.0.1:11434/api/ps. Residency expires after 15 seconds. Inference stays unknown. 查看已盘点的模型文件 opens the separate read-only inventory.

The model explanation library requires the host to resolve the current endpoint, protocol, model, protected credential reference and actual destination before use. A local proxy needs a verified destination. `ask` permits only verified local processing. External calls require both a matching destination approval and a fresh native decision through `ask_reviewed` for each message. The review receives the selection, deadline, facts, recent dialogue and question. A refusal sends nothing and leaves no new history. The host checks the selection again after review and after inference. The library does not discover endpoints or inspect tool credentials.

### Pinned CLI diagnostics

For Codex 0.175.0, the fixed numeric sample can distinguish the exact development notice for skipping host skills and the exact warning that Code Mode will fail closed. Template hashes are tied to the release. The native configuration path is checked in memory. An explicit direct-tools fallback, different message, extra notice, invalid result, operation event or terminal error cannot pass this exception. A verified sample has no write or delivery authority. Previous unresolved requests remain unresolved.

Run `cargo run --locked -p wumode-core --example profiles -- --dsh-local` for the installed DSH 0.3.0-rc.5 contract. It requires the reviewed bundle, creates an empty profile and synthetic credential, and uses the isolated transport below. The gateway and remote access service are both disabled. A request advertising tools or including the credential marker in its body is rejected. The pinned release uses final.text. This checks native Headless configuration and protocol only. No real account, externally hosted model or comprehensive Windows read isolation is attested.

DSH also runs with a one-process job and the Windows child-process restriction. The supervisor reads the mitigation back while the process is suspended. The test binary attempts a second copy of itself under that policy and requires Windows error 367. The profile uses inherited pipes with no console. The LPAC checks below cover file and socket access separately. Keep real-account dispatch unavailable.

### Single-turn text tasks

Use a native launcher with one of `codex_text`, `agy_text` or `dsh_api_text`. Generate the input commitment by feeding the exact UTF-8 bytes to the profiles example with `--text-digests`. Pair the matching tool, approved binary and digest with the Owner. Feed the canonical Plan bytes, one LF delimiter and those same task bytes to the desktop on stdin. The task is local. Never add it to the Plan JSON or to process arguments. The DSH option requires the same explicit API startup flag as the check below. The operator reads the task and approves the destination and local retention in the window.

Tasks accept up to 1,500 UTF-8 bytes with LF and tab. Encoded stdin including the fixed instructions must fit 2,048 bytes. Use plain text, no commands or file operations. The trusted tool can still have user-level access. An operation requiring enforced isolation is ineligible. A single strict JSON answer with status ok and a nonempty answer string must fit the bounded event stream (32 KiB per event line, 1 MiB total). Reject invalid or oversized output as unconfirmed. A valid answer proves delivery of text only.

The local transaction stores the complete final string under Windows current-user DPAPI protection with a session fingerprint and the result and exit receipts. The prompt, raw stream and provider reasoning are excluded. Open 上次文本结果 to read the latest saved desktop answer after restarting. 更早一条 moves through older answers. Recovery checks the original binding, sealed data and exit proof. It can show pending receipts without contacting the provider. Native session resume is unavailable.

### Trusted native checks

The debug host supports separate codex_native_check, agy_native_check and dsh_native_check plans for one fixed arithmetic question. Use the profiles example's `--native-digests` option to inspect reviewed executable and input commitments. These offers have no application step. The local ledger stores a typed number and scoped session fingerprint after verification. The UI shows the result only on the matching approved card. The Hub gets lifecycle receipts.

The separate dsh_api_check and dsh_api_text plans require the exact local arguments `--desktop-proposal --approve-dsh-api` in that order plus visible approval. The launcher removes DEEPSEEK_API_KEY from its process environment before WebView startup. Only explicit opt-in retains a short-lived, single-use memory buffer for the pinned DSH process. Keep the temporary Hub and test driver free of this variable. The Windows test driver writes a disposable witchup-test.plan under its test profile. Supply its exact bytes over stdin to the independent window with that profile as APPDATA and return the numeric process exit in witchup-test.plan.exit. A line terminator changes the frame. Use only a disposable pairing, explicit billing consent and the reviewed release. See the [trust contract](HARNESS-DECISION.md).

### Desktop delegation rehearsal

For the cross-repository test, build `cargo build --locked -p wumode-core --example desktop_link`. The Windows Client test in the companion Hub change runs this peer in synthetic mode with a disposable HTTPS service. It relays only fixed typed frames. The native peer checks the approved request before admission and polls during the fixture. A changed response, cancellation or transport loss invalidates that generation. The Rust host and Client keep separate approval and pairing state. This is a local integration test without an unattended dispatcher, installer or production pairing UI.

The execution process exits with code 41 after sending the first receipt, before reading any acknowledgement. Its supervisor receives only the synthetic target and binding at startup. Recovery opens the ledger in the supervisor process. It checks the stored request against the expected target, canonical encoding and original intent digest before requesting a fresh reconciliation grant. The typed frame contains identifiers, lease metadata and commitments. It is committed alongside the intent and first event, without credentials or model content. Missing, damaged and pre-upgrade records without a frame require review. Recovery never restores a live permit.

Run `cargo test --locked -p wumode-core --test delegation` for the native gate and `cargo run --locked -p wumode-core --example lease` for a disposable DSH run with an in-process issuer and receipt sink. No production transport, remote pairing or real account is involved. Keep this native interface inaccessible to the WebView and untrusted input. The embedding host must authenticate both sides, verify the local approval and source the target independently. Never derive a lease from Client status.

The version 1 offer binds a fresh challenge, target and single capability. The local gate accepts a response within 15 seconds and caps validity at 120 seconds. Dropping the connection invalidates all permit copies. The database preserves the highest accepted generation. Requests bind the approval, worktree, baseline and fixture digest. Only new admissions can launch. After losing an acknowledgement and reopening the database, a new reconciliation grant binds the exact original digest and permits only ordered receipt recovery. Deduplicate using the target, original lease and generation, request and sequence. Acknowledgements must also match the current delivery lease and generation. An ambiguous effect remains pending review.

### Tauri proposal path

The debug application accepts one preselected v1 Plan from native stdin when launched with `--desktop-proposal`. Supply compact canonical JSON and close the pipe. The plan contains only typed identifiers and commitments. It must match the independent Owner pairing, live target, pinned tool release and fixed input for the selected capability. The window shows the project, ticket, revision and request. The operator can approve once or decline. The tray can stop a task after the window is hidden. Reopening the window cannot start a second task.

Build the reviewed companion Client with `go build -trimpath -buildvcs=false -o <desktop-target>/debug/wumode-client.exe ./cmd/wumode` in the WuMode-Cli checkout. Set the build-time `WUMODE_CLIENT_SHA256` to the verified lowercase SHA-256 of that local build. Build the UI, Worker and desktop as above. The native host checks and locks the sibling executable. Missing or changed Client builds disable the connector. Release dispatch stays closed pending signature policy. Never derive a trusted pin from runtime input.

The native controller uses a separate execution-scoped Client profile and directly exchanges offers, polls, ordered receipts, refusals and withdrawals over HTTPS. The WebView can only approve, stop or reconcile its current request. It cannot provide an endpoint, profile, plan, prompt or program. Process interruption requires the retained process identity and confirmation that the owned job is empty. Failed delivery of an observed stop leaves the local receipt pending. The reconciliation button requires the same stopped turn and can only send existing events with a new grant. No inference is retried.

For disposable automated testing only, build with `--features smoke` and use the Hub Windows test driver with `WUMODE_TEST_DESKTOP` set to the absolute desktop executable and `WUMODE_TEST_WINDOW` set to success, decline, remote, local or offline. This build drives actual WebView buttons. Use only disposable Hub profiles. The optional Codex case below separately requires an authorized native model login. Rebuild the default application after testing.

The synthetic DSH adapter remains limited to a synthetic identity, temporary workspace, no tool calls and a loopback model. Run `cargo run --locked -p wumode-core --example dsh_boundary` to check isolated file and loopback prerequisites using a separate LPAC probe. It does not open a credential store, change installation ACLs or run a model. A probe cannot certify confinement of the installed application.

### Selecting DeepSeek Harness locally

In AI settings, DeepSeek Harness is offered beside Codex for the default route, local analysis and ticket review. The same local CLI can be chosen for one worktree task in 本机任务工作树, and the phone dispatch page offers Codex or DeepSeek Harness for a development-enabled computer. No ticket, seed or pairing grants this choice; each use is a visible local action. A DSH account must already be signed in on that computer.

The saved-account route is the pinned 0.3.0-rc.5 Headless profile with `credentials`, `authorization` and `deepseek-account` re-enabled **and** `agent-default-model` set to `provider: deepseek-account, model: deepseek-flash`. Without that explicit provider row the headless default (`deepseek-official`) still asks for an API key and authentication fails even though the account store is readable. The read-only analysis overlay additionally disables every tool, plugin, remote module, skill and telemetry row and keeps session persistence off. The worktree overlay keeps `tool-fs`, `tool-fs-search`, `tool-pwsh`, `tool-jobs` and `tool-todo`, keeps session persistence so `--session-id` can resume, and selects `--permission-mode workspace-write --approval-policy never`. The DSH stream parser for a worktree accepts `tool_call`/`tool_result`; the read-only parser still rejects them. A worktree or phone turn requires one opening `session` and one terminal `final` with `reason.kind=completed`, a matching `sessionId` and exit code 0. Session ids use the `session-<uuid>` form; the Hub's legacy `codex_thread` column stores the uuid part for both tools. The phone UI does not offer the `codex://threads/...` link when the chosen tool is DSH.

DSH's Windows file sandbox is partial (ACL restricted token, reads remain unconfined). It is not the Codex sandbox and older evidence that only covers LPAC or synthetic fixtures does not certify it. The installation, version, bundle, entry and file digests stay pinned; upgrading DSH needs a fresh review. A missing saved login is reported by the first turn, because the DSH CLI has no local login-status command.

### Selecting Grok locally

In AI settings, Grok is offered beside Codex, DeepSeek Harness and Antigravity for the default route, local analysis and ticket review. The same pinned CLI can be chosen for one worktree task in 本机任务工作树, and the phone dispatch page offers Grok for a development-enabled computer. No ticket, seed or pairing grants this choice; each use is a visible local action. A Grok account must already be signed in on that computer with `grok login`.

The reviewed installation is `%USERPROFILE%\.grok\bin\grok.exe` version 2.0.25, SHA-256 `a9dbc7d1083fac53dae9d4d9f3601b1622290fb2b86ef4468add647ac8bdf1d3`, with a valid Authenticode signature. A different build needs a new review. Availability checks the pin and the advertised `--prompt-file`, `--output-format`, `--permission-mode`, `--sandbox`, `--disable-web-search`, `--no-subagents` and `--resume` switches. It does not start a model turn.

Read-only analysis and ticket review write the prompt to a temporary file and run `--output-format json --permission-mode plan --sandbox read-only --disable-web-search --no-subagents --no-memory --max-turns 1`. The answer must be one JSON object, `stopReason` must be `end_turn`, and the process must exit 0. Plan mode refuses edits other than the plan file. On Windows the Grok sandbox does not isolate the filesystem, so this is not claimed as the Codex sandbox. The pinned Windows build also prints that the read-only profile is not in effect; that notice is accepted when it is the only diagnostic. Ticket review must allow Grok to start its background service, because a single-process job blocks that child.

A worktree or phone turn uses `--output-format streaming-json --permission-mode bypassPermissions --sandbox off --disable-web-search --no-subagents --no-memory`. Windows locks always-approve whenever a sandbox profile other than `off` is set, and a headless run cannot answer an approval prompt, so the approved worktree turn leaves the sandbox off. The stream may include thought, tool and usage events, and must end with one `end` event whose `stopReason` is `end_turn` and whose `sessionId` is a UUID. The Hub's legacy `codex_thread` column stores that UUID. The phone UI does not offer the `codex://threads/...` link when the chosen tool is Grok. A missing saved login is reported by the first turn.

### Selecting CodeBuddy locally

CodeBuddy is offered beside Codex, DeepSeek Harness, Antigravity and Grok in AI settings, 本机任务工作树 and phone dispatch. Unlike the pinned tools above, CodeBuddy is detected from the local npm global install: the adapter runs `node %APPDATA%\npm\node_modules\@tencent-ai\codebuddy-code\bin\codebuddy` with `%APPDATA%\npm\node.exe` or `%ProgramFiles%\nodejs\node.exe`, and never accepts an executable path from IPC. There is no reviewed package hash or Authenticode pin; the computer's installed CLI and login decide readiness.

Read-only analysis and ticket review run `--print --output-format json --permission-mode plan --max-turns 1 --tools "" --session-id <uuid>` with the prompt on stdin. Approved worktree turns use `--print --output-format json --permission-mode bypassPermissions` with `--session-id <uuid>` for a new conversation or `--resume <uuid>` for an existing one; the two session flags are never combined. Availability runs `--help` and checks the advertised switches without starting a model turn. The answer must be one `result` object with `subtype: "success"`, `is_error: false`, a UUID `session_id` equal to the requested id and a non-empty `result`, and the process must exit 0. The Hub's legacy `codex_thread` column holds that UUID, and the phone UI does not offer the `codex://threads/...` link for CodeBuddy.

### Opt-in Codex filter change

The additional `codex_filter_change` capability verifies a single concrete code change. The installed Codex CLI uses the tool's existing sign-in, a temporary empty working directory, read-only sandbox, disabled tools and a fixed public programming question. The native host checks login status and runs a sandbox write-denial canary before admission. No project content or Hub credential is passed as input. The host checks a complete structured turn and accepts only the reviewed filter expression. The two exact advisory templates described above can qualify this one answer for review. Unknown event notices, direct fallback, tool events, mismatches and failed exits cannot qualify. An accepted answer alone grants no write permission.

The operator sees a second action for the specific change in `desktop/core/src/store.rs`. The host pins Git metadata and the file identity, verifies the baseline again after process exit and asks the original Hub lease for a separate, non-repeatable apply-once reservation. It records the write intent before modifying the exclusive handle, flushes and compares the bytes before reporting verified_change. Preserve the source revision, worktree and ledger for any interrupted write. Reconcile before deciding how to restore. The host cannot commit, push or merge. The coordinator reviews and tests the actual diff separately.

This exercise uses the **pre-change** revision of the inventory filter. It is intentionally unavailable for the updated source. To reproduce in an authorized test checkout, prepare a fresh linked worktree at `.wumode/worktrees/056-codex` on `codex/assistant-056-codex-turn` from the reviewed pre-change commit using the standard HTTPS origin. Confirm that the worktree is clean. Set build-time `WUMODE_CODEX_BASE` to that full commit ID and `WUMODE_CODEX_SOURCE` to the verified lowercase SHA-256 of the original file bytes. Both are required in addition to the companion Client pin. Run `cargo run --locked -p wumode-core --example codex_preview` to obtain the local baseline and input commitments. Follow the companion Hub test instructions. The smoke driver simulates both approvals, uses a real model account and changes that dedicated file on success. Never run this without permission for those effects. A smoke pass does not verify human consent or a production rollout. No other edit is implemented by this adapter.

### DSH isolation and independent Client checks

On Windows x64 with the pinned installation, run `cargo test --locked -p wumode-core --lib dsh_lpac -- --ignored --nocapture --test-threads=1`. The library test compares a zero-capability LPAC to a second disposable LPAC with the named [registryRead capability](https://learn.microsoft.com/en-us/windows/win32/secauthz/implementing-an-appcontainer). This capability can expose more than the Winsock catalog. It is limited to disposable DSH fixtures. The inventory Worker continues to require zero capabilities. No loopback exemptions, network capabilities, drive ACL changes or profile copies are used.

The test holds the verified source files and stages 1,769 reviewed files without the command wrapper. It pins the staged bytes again. The package and work directory are read-only to the child. Temporary state goes to a separate low-integrity scratch directory. The supervisor checks LPAC, capability, image, Job membership and child restriction before resume. The Node path options depend on rejecting redirects in the staged tree. Native caching and local builds are disabled.

On the reference machine, the second LPAC passed version and Headless flag checks and Winsock initialization. The positive-control listener was unreachable from the probe. The pinned JSONL persistence service checks every parent up to the volume root on Windows. The disposable profile disables this service, checkpoints that depend on it and Agent teams. It keeps temporary spill files in scratch. The empty profile must now reach authentication refusal without a volume error. This says nothing about a user's login. The host still records launch and outcome in its own ledger. [Headless authentication](https://github.com/deepseek-ai/deepseek-harness/blob/master/packages/bundle/headless/README.md) remains separate from the Client grant.

The window sends the original typed request to the paired Client's desktop model-once operation after the launch receipt is acknowledged. A mismatch, denial or lost response prevents sending the input. The reservation may be consumed without inference. Never retry a lost reservation. Startup, cancellation and pending receipts use the same local ledger.

The pinned Node entry loads a fixed dispatcher from a locked bootstrap and the bundle's own HTTP library. The loopback URL is SDK syntax only. A single local named pipe checks the per-run LPAC SID through its ACL and the connected PID against the held launch identity. The supervisor accepts one bounded Messages request with the synthetic marker, fixed input and no tools. The host discards runtime context and reconstructs a public sample for its own loopback listener. No child-selected URL, headers or payload reach a socket. A separate two-instance test cancels one job before input and requires the other to complete in its own LPAC. No external endpoint or credential store is connected. The broader registry capability is unsuitable for account-backed use without further review.

For the independent reverse direction, build `cargo build --locked -p wumode-core --example dsh_pin` and follow the companion Hub internal/desktop/README.md. This helper holds verified files open for the duration of a standalone Windows test. It neither launches DSH nor reads sessions. The Hub fixture uses a temporary extension in a new profile only. Never connect it to the Desktop child.

### Optional model origin check

With explicit permission to contact the [official model catalog](https://api-docs.deepseek.com/api/list-models/), run `cargo test --locked -p wumode-core --test model_origin -- --ignored --nocapture`. This separate Windows host test makes one anonymous HTTPS GET to the fixed catalog route. It uses platform certificate verification and disables proxy use, redirects, cookies and automatic authentication. Only HTTP 401 passes. It reads no body and sends no application data. This tests reachability and unauthenticated refusal only. The DSH process and its transport remain offline.

### Inventory and archive verification

For the active page, the index checkpoint must agree with the published file count and byte total. Before calculating changes, the previous checkpoint and the measured row count and byte sum must agree with the control database. If any of these checks fail, a full scan can publish a fresh baseline without reporting growth or deletions. This is a consistency check, not an incremental journal reader.

When staging selected legacy sources, pass the private directories to `Freeze::with_exclusions` before the first snapshot. The freeze pins those directories for its lifetime. A default freeze only applies the built-in exclusions. An inventory grant does not authorize migration. The importer checks original and resolved source paths, and rejects excluded path references in inventory, settings, project, timeline, rule and vault records before committing the source. Historical paths are checked lexically without opening their targets. This does not inspect arbitrary note text or infer aliases of missing historical files. Only the explicit review importer accepts a validated encrypted review journal.

Before opening a linked SQLite source, the importer checks every hard-link name against the exclusions. It refuses an incomplete list or any excluded name. Allowed aliases still share one frozen database. Existing WAL, shared-memory and rollback journal files must be ordinary local files with one link. These checks cover files present at inspection time. Keep legacy writers idle during migration.

On Windows, build the debug file worker and run `cargo test --locked -p wumode-core --test privacy_dump`. A separate test process uses a disposable profile, scans synthetic files, exercises cancellation and recovery, checks basic monitoring and writes a Windows minidump of its own private read/write memory into a temporary file that closes with the test. The parent checks random filename, content and digest markers against the dump, captured output and state files. A visible filename and a stored digest serve as positive controls. This covers the scanner after recovery. It does not exercise system crash reporting, the WebView or a separate worker dump.

The synthetic migration rehearsal writes a fresh temporary SQLite backup, flushes it, closes the writer, reopens it read-only and restores into a separate inactive database. Each step checks integrity and compares per-domain dispositions and a manifest of ordered identities, revisions and content digests. A changed payload cannot count as a duplicate just because its stored digest matches the source. Keep the original databases and encrypted journals intact. This check provides neither a live cutover nor a replacement for independently protected backups.

### Rebuildable scan index

The scanner omits credential YAML files and SQLite sidecars before delegation. The policy revision starts a fresh comparison scope. For same-size paths the scanner compares existing digests only when both scans have complete hashes. Unknown comparisons are counted separately, including protected files and hard links. Historical scans without comparison evidence keep that field unavailable. This comparison still requires a scoped enumeration.

The scan transaction writes its checkpoint after the last entry. Later inserts, updates and deletes invalidate the affected checkpoint in the same SQLite transaction. Paging then requires a rebuild and the next scan cannot infer growth from the invalid snapshot. This also covers same-size metadata edits. It does not detect offline database replacement or tampering with the triggers themselves.

### Browsing the local inventory and task ledger

In 文件盘点, choose 目录占用 for the latest complete or partial scan. Each level lists indexed descendants by logical bytes, with a separate bucket for direct files. The denominator includes all pages at that level. Folder navigation uses literal relative prefixes in the published index. It does not open a path or request a new grant. Empty folders and entries skipped by the scan are absent. A partial scan covers only indexed files.

In 空间地图 open a file or directory and choose an analysis model. The selection is local to the map. Opening details reads the latest successful answer from the local database without contacting a model. The cache matches scan scope, relative path and item type. Re-scanning with different indexed counts, bytes or recognized markers flags the answer as stale. Only an explicitly confirmed request can replace it. Cancelling or failing preserves the old answer. The cache retains the answer, model label and time locally, independently of scan history.

After quick inventory, open 空间地图 → 查重复文件. Select all indexed locations or the current subtree, optionally limit to model candidates, and choose a minimum size. Search text does not constrain the check. Confirm the scope to read only nonempty files with a same-size peer. The restricted worker computes SHA-256. Protected paths, links and changed files are excluded or skipped. Results are temporary. 定位 rechecks the file before opening Explorer. Close the panel to discard results. Repeat inventory if an older index cannot establish its original scope.

Use 仅看重复文件 after a content scan. At least two distinct paths in that scan must have the same digest. Quick and non-hashing scans hide this control. For older scans without a recorded flag, an indexed digest is required. Set the size cutoff before scanning. The display filter never changes which files are hashed. A path or model filter may hide the other copy. The list offers no deletion action.

For a reproducible Windows comparison, build the debug file worker and the compare example, then run `python -I validation/compare.py <vault-repo> --daily`. The driver extracts pinned legacy modules into a temporary directory, builds 74 files and compares three levels, page boundaries and same-size files with different middles. Allow about 130 MiB of temporary disk space.

Open 受托任务 to read up to 100 recent local desktop admissions. Filter by tool, state or identifier, expand a ticket to inspect receipt timestamps and delivery status, and use 刷新 to reread. The page shows a local snapshot. It does not poll the provider or verify live process state. 查看结果 explicitly opens one saved text answer through the same checks as 上次文本结果. A delivered receipt alone cannot establish ticket acceptance.

### Local review and selection

Expand 清理建议 on a file row. Review uses the scan-time age, extension, directory rules and link count. It cannot infer an active writer. 未知 and old rows without verification data are never considered safe to delete. 定位文件 asks for the original directory again. The host resolves only a published scan and integer entry, checks the scope and stored file identity, pins the path and asks Windows Shell to select the file. The feature declines unsupported long Shell paths and missing or replaced entries. Re-scan older inventories before locating.

### Scheduling one native plan

The debug launcher can start a fresh desktop instance with `--desktop-schedule`. Supply a single HTTPS origin or a single hyphen on the first line of stdin, one LF, then the existing canonical plan bytes including the optional text suffix. The hyphen selects an existing independent Client binding. The renderer cannot supply an origin, profile path, executable or plan. DSH API plans require the existing separate opt-in flow and are refused here.

In 受托任务, choose 创建本机配对 for a fresh origin, verify the project and execution in the native window and have the owner independently confirm the displayed fingerprint with the Hub. This creates a local slot only. The pinned Client refuses replacement. 请求一次调度 consumes the local handoff once. The Hub controls dispatch and the operator still approves execution separately. The single-plan entry has no automatic replay or implicit credential import. Receipt history refreshes when the active phase changes.

Run `python -I validation/assistant_daily.py <public-repo> <internal-repo>` for the two pinned legacy test sets. The suites use mocked transports, temporary ledgers and no installed runtime. The installation refusal check does not exercise successful legacy pairing. The native pairing test requires a fresh disposable APPDATA and a pinned Client beside the test executable.

### Cleanup and recovery in the desktop development build

After a content scan, choose 清理与恢复 and reselect the same root. Preview lists up to 200 eligible files at a time. Local Temp and explicit allow rules are subject to built-in exclusions and protected directories. Remove a conflicting protection explicitly before adding an allow rule. The preview starts empty of selections. Confirm up to 20 files at once in the native dialog. Re-scan after changes.

The coordinator journals moves before renaming by handle into a sibling .wumode-vault-hold directory on the same volume. This is reversible staging, not secure storage or permanent deletion. The isolated file worker only receives a reduced read handle. Refresh records even if the volume is offline. 检查位置 queries presence only. 恢复原位置 requires reselecting the original root, matching identity and content, and a free destination. An interrupted move may require checking both locations. No automatic expiry or purge runs.

Permanent removal requires an explicit selection and a separate native warning with No as the default. Low-risk selections are staged first. The optional expiry view requires at least 30 days in quarantine. Recheck the manifest, rules, volume, file identity, exclusive access, stream count and digest before deletion by handle. A failed check can leave a staged copy to restore. If interrupted after journaling deletion, inspect the locations. An intact held copy can be restored. If both locations are missing the outcome remains unresolved and the deletion is never automatically repeated.

The completed checkout view estimates logical bytes in one explicitly selected directory. It checks for a Git marker without following its contents and counts six dependency/cache directory names. Seven-day bytecode candidates require a corresponding source file. Lockfile presence is only a hint. The estimate excludes protected or inaccessible items and cannot establish session inactivity, Git cleanliness or actual space reclaimed. No dependency installation or checkout removal is authorized by this view.

### Independent text tasks

Launch a fresh development instance with `--desktop-batch`. Native stdin accepts up to 65536 bytes of UTF-8 JSON, an array of 1–8 objects. Each has a plan string (canonical plan, LF, task text), session (16 UUID bytes), and optionally recipient and handoff (two distinct-purpose UUID arrays for the receiving session and idempotent request). Use already paired Codex or AGY text plans with distinct tickets, executions, worktree commitments, approval and request identifiers. DSH API consent stays single-use outside this path. No renderer-supplied commands, credentials or plan editing.

Under 受托任务 check each dependency set and select one or two concurrent slots. Approval and cancellation are per request. A stopped task with synchronized receipts and a preselected recipient can request a separately confirmed handoff. Unknown outcomes or pending stop receipts suspend new batches. No automatic replay. On the receiving device launch `--check-handoff` with a JSON object containing sender (session UUID) and binding (recipient device_id, session_id, project_id, ticket_id, previous execution_id, snapshot_id and previous row_version). This checks current assignment and revision using the pinned Client. It does not authenticate the historical sender or start an execution. Verify the handoff history in Hub before starting separately.

### Failure and concurrency checks

The cleanup history displays the latest 100 operations with local numeric references. Interrupted operations stay unconfirmed in history. Reselect the original root and use 核对并恢复 to resolve a pending move. A verified original can close an interrupted restore without renaming it again. A conflict leaves both files untouched. Run the core library test `six_interruption_boundaries` after building the file worker to exercise four move/restore exits and two deletion exits. Test-only exit points are absent from desktop builds.

The scheduler binds the reviewed set of prerequisite ticket and completion IDs. A missing done state, absent completion, duplicate, or changed result prevents using the prior review. The Hub test `TestDeviceTicketMatrix/dependency_then_active_desktop_handoff` uses separate HTTPS clients in a disposable schema.

The opt-in debug example `profiles` with feature `native-pair-test` accepts `--native-pair-test` only with explicit local authorization and WUMODE_TEST_NATIVE_PAIR set to codex-agy. It uses both native accounts and can consume quota. This fixed-input integration exercise starts two independent jobs in the shared pool, cancels AGY and checks the surviving Codex answer after reopening the local ledger. It does not dispatch a Hub ticket. Normal tests make no such calls.

### Dependency staging after completion

In the cleanup view choose uv or pnpm and request a preview. Select one completed checkout. For a linked checkout, separately select the main repository. Confirm inspection and review the native count and size before approving any move. The coordinator checks the reciprocal registration, Git locks, symbolic HEAD, loose branch tip, index, local file sharing and protected paths. The pinned Worker verifies content by reduced read handles. No Git hooks, package managers or session discovery run in this path.

The selected top-level .venv or node_modules is renamed to payload under .wumode-held-uv or .wumode-held-pnpm in the same checkout. A local ignore marker keeps normal Git status from reporting packages. This is a reversible change to the working directory. It frees zero bytes. Keep the checkout and the local control database together. Do not remove the checkout while dependencies are staged. After restarting, choose the same tool and checkout and request recovery. The original path must be vacant and the recorded identities, manifests, lockfile and dependency contents must still match. If verification fails or the app is interrupted, preserve both locations and inspect the operation history before retrying. The ignore marker can remain after recovery.

Unverified links, missing markers, detached or packed-only refs, protected content and unavailable notifications block the action. The checks are bounded to 100,000 entries, depth 64 and 256 watched directories. A successful sharing probe cannot establish that all tools have finished. The user must confirm completion. Staging checks the selected payload and hold paths against the ordinary SHA-1 Git index (v2/v3). Unsupported or hidden entries, submodules, tracked payloads and corrupt indexes block the action. Automatic rebuild and permanent removal are outside this action.

For hard-linked packages, explicitly select a separate package store. A metadata-only scan in that directory finds candidate file identities. Both names must still resolve to the same two-link file while the Worker checks its content. A third alias, a missing grant or a reparse point cannot authorize a shared file. Only the checkout directory is moved. Select the store again when restoring shared files.

Optional NTFS compression and expansion operate on one confirmed standalone file of at least 64 KiB inside a verified hold. The preview selects the largest eligible file. Review its name before continuing. Shared packages are excluded. Results compare file allocation before and after the operation. A failed or interrupted verification leaves the data in place for inspection. Expansion requires free space. Compression can remain in effect after a path restore.

The local commit check compares the linked checkout tip with the branch currently checked out in the selected main repository. It checks loose refs and packed refs, validates loose and packed commit IDs and follows at most 512 unique target ancestors with a 256 KiB object limit. Pack lookup accepts v2 indexes and same-pack commit deltas. Invalid indexes, absent bases and unsupported formats cannot establish ancestry. Missing or unsupported evidence can yield an unknown result. A positive result does not establish a remote PR merge, complete delivery, or permission to delete the tree. The check never contacts a remote.

For an offline integration check set TEST_UV and TEST_PNPM to absolute paths of approved native executables and build the Worker. Run `cargo test --locked -p wumode-core --test review offline_dependencies -- --ignored --nocapture`. The driver generates a wheel and tarball in temporary repositories, installs without scripts or builds, stages and restores both copy-mode and hard-linked dependencies, and loads each package. Real user repositories are never used by the driver.

### Reconciliation timing

The profile example reports independent scans and a baseline followed by reconciliation inside one grant. The latter requires an intact checkpoint, unchanged file identity, size, attributes, timestamps, USN and a clean directory signal. An entirely verified batch reuses the first Worker's measured values after handle-based size checks. The first miss launches a fresh pinned Worker. There is no cross-grant or persistent digest cache. Compare the second pass separately from the end-to-end two-pass duration. The development profile optimizes the existing SHA-256 dependency without changing release settings.

### Checking a GitHub pull request

Paste a URL of the form https://github.com/owner/repository/pull/123 and confirm the native prompt. The debug host uses the installed GitHub CLI at its fixed installation path, checked against a build-time digest, with a restricted environment. An update to the CLI requires a new build. No credentials enter the WebView. This command queries only the selected GitHub pull request and, for a merged pull request, the corresponding branch and comparison. It rechecks the branch and pull before reporting inclusion. Changes, missing access or timeouts leave the result unconfirmed. The comparison with the previous local head is informational and does not establish repository ownership or grant removal authority.

### Checking a current Hub delivery

In a development build, set the build-time values `WUMODE_EVIDENCE_PROJECT` and `WUMODE_EVIDENCE_DEVICE` to the authorized project and device UUIDs. Set `WUMODE_EVIDENCE_CLIENT_SHA256` to the reviewed lowercase SHA-256 of the installed native Client. Keep all three out of source control. The read-only check uses the current native Agent session and the pinned Client in the user's local bin directory. It cannot pair a device, authorize a delegated run or create a missing session.

Enter a ticket key alone to discover a single current PR. A second native prompt shows the resolved URL before any GitHub request. For multiple PRs, enter the ticket key alongside the specific PR link. Confirm the project, ticket and PR in the native dialog. The host resolves the ticket ID through the project overview and compares the unique current Hub delivery with the execution snapshot and GitHub response. A matching merge must be included in the target. The host re-reads Hub after the remote check. Missing or changed evidence cannot authorize cleanup. Leaving the ticket field blank selects the local receipt comparison. Neither action writes an observation, completes a ticket or publishes a branch.

### Delegated checkout reservations

The reviewed Codex change path records the physical directory identity after the Hub acknowledges the apply intent and before writing. A different logical worktree ID cannot reserve the same physical checkout concurrently. Task history shows the reservation. Releasing it requires a confirmed withdrawal, the matching verified-change sequence and no outstanding receipts. Unknown writes stay reserved. Releasing a reservation preserves the directory and its Git registration. External checkouts cannot enroll by being scanned.

### Reversible delegated checkout hold

Stop writers and select one completed linked checkout and its main repository in the debug desktop. Provide the Hub ticket key and optionally a PR to disambiguate. Approval is local and defaults to No. The host checks a released assignment, the current Hub delivery and GitHub inclusion, checks the local target, compares the full index tree to the commit and uses the isolated worker to compare the actual file bytes. Reconfirming triggers a second delivery check. Unregistered trees, detached or packed refs, unsupported objects (including objects above 256 KiB), converted line endings, extra entries, active locks and uncertain states are retained.

A hold locks the original Git registration and moves the directory beside it with the suffix `.wumode-parked`. It frees zero bytes. Keep the directory, registration and local ledger together. Avoid Git operations on the parked tree. To recover offline, select the parked directory and the main repository. After an interruption select the original directory if it is already back in place. A conflict, changed checkout or unverified lock blocks the operation. Do not remove or replace a lock to force recovery.

### Checking retired legacy staging

Run `python -I validation/portable.py --retired-staging` with the debug smoke build. This checks a fresh profile and two launches using a synthetic interrupted queue. Existing source files, copies and incomplete files remain in place. The application does not resume these operations.

### Reviewing build inputs

Build the UI, then from the repository root run `python -I validation/notices.py` or add `--release`. Keep the same configured Cargo and Rust toolchain as the desktop build. The check builds the worker first, builds the shell separately and rejects a different embedded worker digest. It compares all frontend assets with a fresh in-memory build and records compiler features, upstream references, archive checksums and notice texts under `target/attribution`. Review the limitations in [THIRD_PARTY.md](core/THIRD_PARTY.md). These files are local review material. The command does not sign, publish, package or deploy the application.

### Assistant automation

The headless Receiver negotiates automationVersion 1 only when the Hub
advertises it and the selected local model is available on loopback Ollama.
Ticket review and development permissions cannot authorize a prompt job.
The Hub owner must grant a specific revision, project, device, model, input
fields, actions and deadline. Turn off that grant before rollback. The
Receiver renews the step while waiting for inference. It stores a pending
submission using Windows data protection in the control database and
checks the receipt before it resends. Unlinking the device clears pending
submissions. No cloud fallback or other agent session is involved.

The opt-in test model_settings::assistant::automation::fixture::live_prompt
is driven by the Hub TestAutomationAssistantLive integration. It requires a
real local Ollama model. Only the test executable accepts the disposable
loopback server certificate. The system certificate store is unchanged.
