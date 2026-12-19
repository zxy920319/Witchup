# No prompts or sign-in. Only local discovery, version and argument parser probes.
$ErrorActionPreference = 'Stop'
foreach ($name in @('codex','dsh','agy','claude','gemini','opencode')) {
    $app = Get-Command $name -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if (!$app) { Write-Output "$name missing on PATH"; continue }
    $homeDir = New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) ([Guid]::NewGuid().ToString()))
    try {
        foreach ($flag in @('--version','--witchup-unknown-probe-option')) {
            $psi = [Diagnostics.ProcessStartInfo]::new()
            $psi.WorkingDirectory = $homeDir.FullName
            $psi.UseShellExecute = $false
            $psi.CreateNoWindow = $true
            $psi.RedirectStandardOutput = $true
            $psi.RedirectStandardError = $true
            $psi.RedirectStandardInput = $true
            foreach ($key in @('HOME','USERPROFILE','LOCALAPPDATA','APPDATA','DSH_HOME','CODEX_HOME')) {
                $psi.Environment[$key] = $homeDir.FullName
            }
            if ($app.Extension -eq '.cmd') {
                # Only a fixed version check of the installed DSH wrapper.
                if ($name -ne 'dsh' -or $flag -ne '--version') {continue}
                $psi.FileName = $env:ComSpec
                $psi.Arguments = '/d /c dsh.cmd --version'
            } elseif ($app.Extension -eq '.exe') {
                $psi.FileName = $app.Source
                $psi.ArgumentList.Add($flag)
            } else {continue}
            $process = [Diagnostics.Process]::Start($psi)
            $process.StandardInput.Close()
            $out = $process.StandardOutput.ReadToEndAsync()
            $err = $process.StandardError.ReadToEndAsync()
            if (!$process.WaitForExit(8000)) {
                $process.Kill($true)
                $process.WaitForExit()
                Write-Output "$name timed out"
                continue
            }
            $version = if ($flag -eq '--version') {[regex]::Match($out.Result,'[0-9]+\.[0-9]+\.[0-9]+[-.a-z0-9]*').Value}
            Write-Output "$name $flag exit=$($process.ExitCode) $version"
            $process.Dispose()
        }
    } finally {
        $resolved = (Resolve-Path -LiteralPath $homeDir.FullName).Path
        if ([IO.Path]::GetDirectoryName($resolved) -eq [IO.Path]::GetTempPath().TrimEnd('\') -and $homeDir.Name -match '^[0-9a-f-]{36}$') {
            Remove-Item -LiteralPath $resolved -Recurse -Force
        }
    }
}
