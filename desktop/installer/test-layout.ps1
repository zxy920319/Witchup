#requires -Version 7.2
# Modify only disposable MSI copies. Never invoke installer actions.
param([Parameter(Mandatory)][string]$Msi, [Parameter(Mandatory)][string]$Version, [switch]$IncludeMft)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$check = Join-Path $PSScriptRoot 'check-layout.ps1'
& $check $Msi $Version -IncludeMft:$IncludeMft
$original = (Get-FileHash -LiteralPath $Msi).Hash
$cases = @(
    ,@("UPDATE ``Shortcut`` SET ``Target``='[#Companion]'", 'Unexpected shortcut')
    ,@("UPDATE ``Shortcut`` SET ``Arguments``='--unexpected'", 'Unexpected shortcut')
    ,@("UPDATE ``Shortcut`` SET ``WkDir``='ProgramMenuFolder'", 'Unexpected shortcut')
    ,@("UPDATE ``File`` SET ``Component_``='Worker' WHERE ``File``='Host'", 'Unexpected file ownership')
    ,@("UPDATE ``Component`` SET ``Attributes``=4 WHERE ``Component``='Desktop'", 'Unexpected component ownership')
)
$engine = New-Object -ComObject WindowsInstaller.Installer
try {
    foreach ($case in $cases) {
        $copy = Join-Path ([IO.Path]::GetTempPath()) ("witchup-layout-" + [guid]::NewGuid() + ".msi")
        [IO.File]::Copy((Resolve-Path -LiteralPath $Msi).Path, $copy, $false)
        try {
            $db = $engine.OpenDatabase($copy, 1)
            try {
                Write-Verbose $case[0]
                $view = $db.OpenView([string]$case[0])
                try { [void]$view.Execute() }
                finally { [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($view) }
                [void]$db.Commit()
            } finally { [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($db) }
            try { & $check $copy $Version -IncludeMft:$IncludeMft; throw 'Unexpected acceptance' }
            catch { if (!$_.Exception.Message.StartsWith($case[1])) { throw } }
        } finally { Remove-Item -LiteralPath $copy }
    }
} finally {
    [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($engine)
    if ((Get-FileHash -LiteralPath $Msi).Hash -ne $original) { throw 'Source MSI changed' }
}
Write-Output "PASS $Version original and $($cases.Count) rejected layouts"

$shell = New-Object -ComObject WScript.Shell
$folder = [IO.Path]::GetTempPath().TrimEnd('\')
$checkLink = Join-Path $PSScriptRoot 'check-shortcut.ps1'
foreach ($scenario in 'valid','target','arguments','directory') {
    $path = Join-Path $folder ("witchup-test-" + [guid]::NewGuid() + ".lnk")
    $link = $shell.CreateShortcut($path)
    $link.TargetPath = Join-Path $folder 'WuMode.exe'
    $link.WorkingDirectory = $folder
    switch ($scenario) {
        'target' { $link.TargetPath = Join-Path $folder 'WuMode-File-Worker.exe' }
        'arguments' { $link.Arguments = '--unexpected' }
        'directory' { $link.WorkingDirectory = $PSScriptRoot }
    }
    $link.Save()
    try {
        if ($scenario -eq 'valid') { & $checkLink $path $folder }
        else {
            try { & $checkLink $path $folder; throw 'Unexpected acceptance' }
            catch { if (!$_.Exception.Message.StartsWith('Unexpected installed shortcut')) { throw } }
        }
    } finally { Remove-Item -LiteralPath $path }
}
Write-Output 'PASS shortcut and three rejected changes'
