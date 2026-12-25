# Windows architecture experiments

Run these probes from the checkout root with a non-elevated Windows x64 account, the Rust MSVC toolchain, Windows SDK, PowerShell 7, Git and Python 3.12 or later. Python drives legacy comparisons and disposable test fixtures only. There is no installer, background agent or migration command.

Use a trusted checkout. Keep the checkout and the user temp directory on separate NTFS volumes. The filesystem probes use sparse ranges, hard links and directory junctions. They create their own data and remove only temporary fixture directories. Never supply a real profile, worktree or quarantine directory to a test executable.

## Reproduce

```powershell
cargo build --locked -p desktop-probe --lib
cargo test --locked --lib av14
cargo tree --locked -p desktop-probe -e all
cargo test --locked --test shell av10 -- --nocapture
cargo build --locked --example scan
python -I validation/compare.py "../Witchup-Vault"
cargo test --locked --test storage -- --nocapture --test-threads=1
python -I validation/worktrees.py
cargo test --locked --test shell av06
python -I validation/recovery.py
./validation/recovery.ps1
./validation/tools.ps1
cargo test --locked --test delegation -- --test-threads=1
cargo run --locked --example load
cargo test --locked --test monitor -- --test-threads=1
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --workspace --locked --all-targets -- --test-threads=1
```

For the core library suite use `./validation/test-core.ps1` from the checkout root. It rebuilds the debug file Worker before running the tests; running `cargo test -p wumode-core --lib` directly can use a stale `target/debug/WuMode-File-Worker.exe`. Arguments after the script name are passed to the test binary.

Adjust the relative Vault path to a trusted Git checkout containing the pinned revision. The comparison imports four unmodified files from that revision into a temporary Python module. It does not import the installed Vault package. Source is [Witchup-Vault](https://github.com/zxy920319/Witchup-Vault/tree/96d49c787e21f0d4d57f4f21fabd0e477ac00d46/witchup_vault), MIT, copyright 2026 DiskSense contributors. The files are CDrive.py, DiskCare.py, advice.py and engine.py. The comparison exercises collection, file review and duplicate detection with Python standard library dependencies. No upstream module is distributed here.

## How to interpret a passing test

| Probe | Observable result and limits |
| --- | --- |
| AV14 | One durable intent survives a database reopen. A fresh gate starts closed. An existing request goes to reconciliation. |
| AV10, AV06 | A Windows message-only window can be recreated. The host owns the event cursor and a job containing a cooperative process pair. Two independent fixture processes survive job closure. No tray or external agent session is controlled. |
| AV01, AV02 | Compare logical bytes, size buckets, a protected extension, duplicate groups and skip counts. Allocation is a separate per-path measurement using GetCompressedFileSizeW on both sides. FileStandardInfo is reported separately. Neither value measures freed space. Access traces cover application calls on synthetic roots. |
| AV03, AV04 | Only a complete recognised frame sequence is committed. A second SQLite writer holds the control lock during revocation. The same-token write-open test is a negative control. A passing assertion reproduces the lack of OS isolation. |
| AV05 | Inspect a synthetic local Git remote and linked trees. Preserve original bytes on every refusal. The cross-volume move must fail without copying. Nothing is reclaimed. |
| AV09 | Compare held files in both directions. Check rollback, duplicate imports and collision refusal. DPAPI uses randomised ciphertext for a fixed synthetic record with the current account. |
| AV07, AV08, AV11 | Tool discovery requests versions and limited invalid-argument responses. Review installed commands before running. Six synthetic event profiles exercise bounded parsing, refusal and missing side effects. An ignored test is invoked explicitly as a child host four times. No model request or live task is submitted. |
| AV12 | Compare polling rates and single-process counters over generated files. The first page measures metadata only. The incremental list is supplied by the harness. Compiler counters and a production model are outside this baseline. |
| AV13, MN01–04 | Inject dependency outages, stale samples, device changes and independent grants. A real loopback listener accepts a connection without providing a healthy response. No remote service is modified. |

Keep machine-specific evidence and actual release decisions in the project tracker. Rerunning each probe builds fresh state. Do not treat these experiments as a production security boundary.

### Model rules and source policy

Run `python -I -B validation/model_catalog.py ../Witchup-Vault` from the repository root before `cargo test --locked -p wumode-core --lib models::`. T-V39 and T-V40 cover synthetic headers, filename-only suggestions and complete-batch validation. T-V41 uses a fake publisher transport and controlled timestamps. These are in-memory checks. No file-picker import, live refresh, persistent cache or model download is enabled by them.

## Desktop debug checks

Run the following from the checkout root after building the UI. The shell embeds the digest of the Worker available at build time. Rebuild the shell after any separate Worker build. A mixed pair should fail the runtime check. The optional Client check uses the same fixed sibling filename and compile-time SHA-256 pin as delegated execution. For Client verification, first stage the reviewed build as `target/debug/wumode-client.exe` and set `WUMODE_CLIENT_SHA256` to its independently verified digest before building. Do not derive the trusted value from the file being tested.

```powershell
cargo build --locked -p wumode-file-worker &&
  cargo build --locked -p wumode-desktop --features smoke &&
  python -I validation/portable.py &&
  cargo build --locked -p wumode-desktop &&
  (target/debug/WuMode.exe doctor | Write-Output)
```

The relocation probe checks the local runtime with the Client absent and with a deliberately invalid Client. If a pin was supplied, it also checks a matching copy. A damaged Worker must fail with exit code 3. A missing Client leaves local inventory available and disables delegation. The probe never executes a Client.

`validation/session_parity.py` accepts a legacy Vault checkout and creates an isolated two-project index. `validation/retired.py` accepts the public and internal legacy Assistant checkouts in that order. With pywin32 installed, setting `WUMODE_COUNT_FIXTURE_CHILDREN=1` also checks process counts. Only the temporary peer receives the retired-command tests. A successful response after the last request confirms the peer survived.
