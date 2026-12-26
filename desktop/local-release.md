# WuMode RC for Windows x64

The local candidate uses its own application identity and local databases. Installation adds a WuMode RC shortcut for the current Windows user. Close hides the window. Choose 退出 WuMode to quit before upgrading. Windows Installed Apps can remove the application while retaining its local data.

## Build a candidate

Use PowerShell 7 from the repository root with the desktop development prerequisites, a trusted Witchup code-signing certificate in the current user's Personal store and an independently verified Client binary. Supply the certificate thumbprint and expected Client SHA-256 from the approved build record.

```powershell
npm ci --prefix desktop/ui
npm run build --prefix desktop/ui
./validation/local-rc.ps1 -Thumbprint $thumbprint -Client $client -ClientHash $expected
```

Use the newly printed candidate directory as $source. Choose a higher three-part package version for each upgrade. The MSI build downloads WiX 3.14.1 from NuGet when needed and checks its SHA-512 before extraction.

```powershell
./validation/local-msi.ps1 -Source $source -Thumbprint $thumbprint -Version 0.1.4
```

Run the signed MSI on the intended account. Keep the installation local. The distribution certificate and clean-machine tests remain outstanding.

## Check the build

1. Run the installed desktop executable with the doctor argument. Check WebView2, Worker, signature policy and Client.
2. Open 文件盘点 and choose a disposable folder. Check the result after quitting and reopening.
3. In 受托任务 open 本机任务工作树. Choose a trusted repository and a separate destination. Approve only the intended action. A native Codex task sends relevant code to the provider and can edit files. Check the actual Git changes even when a session completes.
4. Dependency installation runs package scripts with the current user's privileges. Use trusted projects only. Git removal keeps the branch. Forced removal permanently deletes uncommitted and ignored files.
5. Check the upgrade, shortcut and uninstall using a dedicated candidate installation. Keep production data and credentials out of fixtures.

## Versioned desktop upgrade

The versioned Windows package uses the existing Preview profile. Run both scripts
in fresh PowerShell processes from the repository root. Supply the reviewed
signed CLI image digest, RPC approval and embedded Skill digest from the build
record. The CLI must match the publisher and digest in the client policy.

```powershell
./validation/local-rc.ps1 -Worktree042 -Thumbprint $thumbprint -Client $client -ClientHash $expected -DesktopRpcHash $rpc -SkillHash $skill
./validation/local-msi.ps1 -Worktree042 -Thumbprint $thumbprint -Source $source -Version $version
```

Both steps verify the signed companion against the compiled RPC digest and
require a ready installed receiver. For an offline review bundle only, add
`-StageOnly` to both commands. This permits an absent or different installed
CLI after the staged check passes. The resulting MSI has a candidate suffix.
It does not replace the independent CLI or register browser handlers.
Before rollout, install the matching approved CLI separately and check
`WuMode.exe --local-client-info` for protocol 1, ready=true and exit code 0.
Staged verification alone cannot establish task reception.

An upgrade captures the previous per-user MSI version and asks the signed
new host to migrate only the exact old login command. The Windows startup
approval flag, missing entries, other installations and custom arguments
remain untouched. Verify the login target after installation or rollback
and check the instance count and Hub connection after a natural sign-in.
