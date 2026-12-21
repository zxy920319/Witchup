# Windows x64 installation rehearsal

Run PowerShell 7.2+ from a clean checkout with the Rust MSVC toolchain, Windows SDK, Node and the locked Cargo and npm dependencies cached. These are build prerequisites only. The first command downloads WiX 3.14.1 from its upstream release if absent. The SHA-256 pin matches the [Tauri MSI bundler](https://github.com/tauri-apps/tauri/blob/dev/crates/tauri-bundler/src/bundle/windows/msi/mod.rs). For offline use supply the same archive with `-WixArchive`.

```powershell
./desktop/installer/package.ps1 -DownloadWix -Rehearsal
./desktop/installer/verify.ps1 -Msi '<full path printed by package.ps1>'
```

The MSI is for the current user. The wizard supports a custom installation folder. User state stays in the Tauri profile outside the program directory. The package adds a Start menu shortcut. There are no PATH, URI, service, startup task or Skill mutations. A pre-existing independent Client remains external. The package neither installs nor authenticates any AI tool.

The manifest records relative paths under INSTALLFOLDER, the source commit, version, architecture, hashes, protocol bounds, Authenticode results, dependency notices and recovery instructions. Rehearsal permits unsigned files for testing but cannot authorize scanning. The project license is unspecified. Confirm redistribution terms and review notices before release.

For a trusted build, pass -ClientHash with the independently reviewed SHA-256 of the supported Client. Also supply -DesktopRpcHash (or WITCHUP_DESKTOP_RPC_V1_SHA256) for the separately approved signed task Client. Follow the [mandatory receiver checks](#receiver-release-checks) below. Rehearsal and internal verification packages remain diagnostic-only. On the authorized signing machine omit `-Rehearsal` and supply `-SignTool` (absolute Windows SDK signtool.exe path), `-SignerThumbprint` (current user's code signing certificate) and `-TimestampServer` (approved RFC 3161 endpoint). Signing requires timestamp service connectivity. The Preview build signs a staged worker and optional-use WuMode-MFT.exe before compiling the host against those exact bytes, then signs the staged host and finally the MSI. Cargo outputs stay unsigned. Pass the independently expected `-SignerThumbprint` to verify.ps1 as well. Verification checks the MSI before extraction and all packaged executables before launch.

Both packaging and verification inspect the compiled MSI tables with Windows Installer in read-only mode. The original MSI supports maintenance. A separate build with the same version must be blocked to prevent duplicate registrations. Increment the three-part version for upgrades. The checks cover upgrade ranges, downgrade protection, the order of removal within the rollback transaction, per-user registry entries and absence of service or environment tables.

Verification opens a disposable administrative image with Windows Installer /a. It checks the payload against the build output, then runs the extracted host under a restricted PATH, including negative controls for absent and damaged companions. It does not install or uninstall a product. Inspect Recovery.txt for exit codes.

## Internally signed rehearsal

For a self-signed test certificate use the signing parameters above and add `-InternalVerifier <absolute path to osslsigncode.exe>` to both package.ps1 and verify.ps1. The verifier is pinned to the executable from the [2.16 Windows amd64 release](https://github.com/mtrojnar/osslsigncode/releases/tag/2.16), archive SHA256 `125903750deb7b633c57a81fe3c6ae945a271c30e382b9413a2af4e4d6248ee3`. Obtain the signer thumbprint independently. The verifier uses only the matching public certificate for the code signature and a Windows-trusted timestamp chain for the RFC 3161 check. It writes public PEM files under target/installer. No certificate is installed.

The resulting -internal.msi is marked as a rehearsal. Keep it local. Successful isolated verification does not imply Windows trust. On an untrusted machine the desktop must still return 22 and prevent scanning. After the test account trusts the signer, verify.ps1 expects 0 for the same binaries. The inventory records trust at build time. For installed internal builds pass -InternalSigned to check-machine.ps1 along with the expected version and signer. It still requires valid Windows signatures and timestamps. The normal release path continues to require Windows trust.

## Read-only migration

Use `--client-check` separately to inspect the independent Client. The expected path and hash are the same ones used by the native bridge. The PATH position refers to the directory only. A matching registry command does not prove that the browser permits link launches. The check never launches a handler, opens an authentication session, writes a Skill or requests a trust grant.

The Client check also reports presence, absence or unknown status for the current user's Witchup Vault and DiskSense Run entries and the current session's DiskSenseDesktop mutex. It does not retrieve the startup commands. These are diagnostic hints only. The Vault service can run independently of the desktop. Migration preflight checks the selected Vault roots for a write-open writer.lock before importing and after restore verification. A sharing conflict stops the check with exit 33. A stale unlocked file is preserved. These point-in-time checks neither stop services nor rule out intervening writes or other writers.

Pass only user-selected absolute local directories to the extracted host. Select Vault-data, DiskSense-data or the old source data directory directly as a vault source. Use public and internal for the two Assistant Homes. Provide the full exclusion list explicitly. An optional review path must point to a specific legacy review journal directly under a selected Vault root. The command does not search for private folders, read login keys or infer ownership. It reports counts and a verified in-memory restore. It cannot change a writer, apply a pending task or switch an installation.

```powershell
$plan = @{ sources = @(@{role='vault'; root='D:\Old App\Vault-data'}); exclusions = @() }
$plan | ConvertTo-Json -Depth 4 -Compress | & $desktop --migration-preflight
```

For flat quarantine stores, explicitly supply a `hold` path on the vault source. Only a direct .witchup-vault-hold or .disksense-hold child is accepted. Missing files, mismatched sizes or hashes, unselected holds and unmatched items are reported by count. No files are moved. Other layouts need separate reconciliation.

For a repeat check retain the first report outside both data stores. Add its 64-character `checkpoint` as `expected_checkpoint` to the same selection, preserving source and exclusion order. Exit 32 with `matches_checkpoint: false` takes precedence over pending rows. Stop recovery and reconcile both states. Never silently replace the first checkpoint. Invalid checkpoints or unreadable sources return 31. A match can still return 30. This compares the selected roots, inputs, staged records and quarantine counts across runs. It cannot detect writes outside the import coverage, attest to the target database, lock writers or authorize restoration.

For the two disposable datasets, build the release example with `cargo build --offline --locked --release -p witchup-core --example migrate`. Run the [legacy staging rehearsal](../README.md#legacy-staging-rehearsal) with `--desktop <extracted host>` appended. Only the fixture driver uses Python and pywin32.

## Independent Client rehearsal

On the Windows build machine run `python -I validation/client.py` from the repository root with the pinned Client already installed. This copies the Client into a temporary directory, verifies its digest against the native bridge pin and sets a disposable profile for the child process. It checks first and repeated Skill sync, refusal to overwrite local edits and rejection of malformed and unavailable resume actions. It neither registers the URI scheme nor exercises a live session. Python is only a validation dependency.

## Clean-machine checkpoints

Copy check-machine.ps1, check-shortcut.ps1, receiver-gate.ps1 and update-health.ps1 together to the disposable test machine. Use 64-bit PowerShell 7.2 or newer under the same test account throughout. Keep the baseline outside the installation directory. The health check runs the signature-checked desktop and worker probes and reads registration. It never installs, repairs or uninstalls.

Run `./test-layout.ps1 -Msi $msi -Version $version` with PowerShell 7.2 or newer for offline regression. It verifies the original and rejects five modified temporary copies covering the shortcut target, arguments, working directory, component attributes and host file ownership. These checks do not exercise Windows Installer rollback.

```powershell
$dir = Join-Path $env:LOCALAPPDATA 'Witchup test installation'
$baseline = Join-Path $PWD 'before.json'
./check-machine.ps1 Before $dir | Set-Content -Encoding utf8 -LiteralPath $baseline
# After each signed install, repair, upgrade or rollback, use the expected release values.
./update-health.ps1 -Directory $dir -Baseline $baseline -Version $version -SignerThumbprint $thumbprint -ManifestSha256 $approvedManifestHash
# After uninstall
./check-machine.ps1 Removed $dir -Baseline $baseline
```

Check the original installer in maintenance mode, a blocked same-version rebuild, a newer installer, a blocked downgrade and an interrupted upgrade in separate VM snapshots. After each blocked or interrupted operation check for the previous working version. Run the signed host's `--self-check` separately to confirm the actual runtime version. The baseline fingerprints the user, destination, user PATH, HKCU Run values, Client executable, Witchup Skill entry file and URI command. For optional Client installation take a separate baseline after Client setup. These fingerprints do not cover scheduled tasks, all Skills or running instances. A clean Removed result by itself cannot demonstrate that an install or uninstall took place.

Check the Windows Installer registration, the version in the program directory and the actual running version together. An outer multi-package transaction rollback can restore the old files while leaving the newer product registered. Do not wrap this MSI in a multi-package transaction for deployment. Test failure injection only on a disposable VM snapshot. If registration disagrees with the files, stop and retain the log. Do not delete Installer registry keys or shared components.

## Still gated

A signed clean-machine lifecycle test must check install, repair, upgrade, interruption, rollback and uninstall with no Client, an existing Client and optional Client installation. Verify WebView2 recovery, single-instance behavior and preservation of independent user settings. Before activation, reconcile physical holds, live services, binding ownership, startup entries, pending receipts, disk space and post-freeze writes. The rehearsal never grants activation, even when counts balance.

### Independent Client build pins

For a separately reviewed CLI build, set both
`WITCHUP_INDEPENDENT_CLIENT_SHA256` (the signed witchup.exe) and
`WITCHUP_EMBEDDED_SKILL_SHA256` (the exact witchup/SKILL.md emitted by that
CLI into an empty disposable profile) to lowercase SHA-256 values before
building. Only diagnostic builds may omit both. A partial or malformed
pair fails compilation. Do not derive trust from PATH or an existing user Skill.
These pins control CLI identity for inspection, native bridge, Skill sync and
URI registration. Desktop RPC approval and the adjacent package Client retain
their separate pins. Test the approved pair with
`cargo test -p witchup-core --lib temporary_skill_sync -- --ignored`.

## Receiver release checks

A release candidate must pass all of these steps. Keep the results with the
ticket and identify the source commit, MSI digest and target environment.
Diagnostic packages cannot qualify. Do not promote a candidate on MSI exit
code or local readiness alone.

1. Review the exact Client image for desktop RPC v1 and CLI discovery.
   Review the embedded Skill separately. Record the approved SHA-256 and
   signer thumbprint in client-policy.json by PR. The Client has no reliable
   semantic version, so the exact build digest identifies the allowed build.
   An entry in revoked always wins. The minimum accepted protocol is 1.
   Set both discovery variables described above and pass the two reviewed
   package hashes. Never learn approvals from PATH or a detected file.
2. Run test-receiver.ps1, then package.ps1 with the approved signer and
   timestamp service. The production build probes the signed host before
   packaging. Its selected RPC hash and policy are included in components.json
   inside the signed MSI. The adjacent release JSON is only a handoff.
   Changes and revocations require a new signed build. An edit on disk
   cannot change the compiled pin or revoke copies already distributed.
3. On the target test account verify.ps1 must pass against the original MSI
   and payload with the independently approved SignerThumbprint. For updates,
   switch-update.ps1 checks the locked MSI by administrative extraction
   before changing the registration. Use this revision of the coordinator
   when upgrading from a host that predates the checks. The old host embeds
   its own scripts. A direct MSI launch bypasses the coordinator.
4. After installation use update-health.ps1 with the original baseline and
   independently approved manifest digest as shown above. Require all three
   booleans runtime_verified, registration_verified and receiver_verified.
   The probe must exit 0 with protocol 1, boolean ready=true and reason ready.
   Never use PayloadOnly as installed evidence. PreviousVersion is only for
   source inspection and rollback. Neither counts as target acceptance.
5. On an authorized test Hub use a non-sensitive test ticket. Confirm the
   matching device code once, check the project count and review model,
   dispatch one approved review, and verify the same ticket and a single
   result on Hub and Desktop. Restart and confirm no duplicate delivery.
   Record the ticket ID, result, version and time without tokens or codes.
   An offline Hub, missing consent, missing model or absent result leaves
   live acceptance pending. Do not auto-pair or submit real work to test it.

If a check fails, stop promotion. Missing RPC configuration requires a new
Desktop build. Missing, mismatched or untrusted Client images require the
approved signed Client. Preserve device state. For an interrupted update
follow [recovery](updates.md) before any further installation.
