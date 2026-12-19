#requires -Version 5.1
param([Parameter(Mandatory)][string]$Shortcut, [Parameter(Mandatory)][string]$Directory)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if (!(Test-Path -LiteralPath $Shortcut -PathType Leaf)) { throw 'Missing shortcut' }
# Read an existing link. Never save or launch it.
$shell = New-Object -ComObject WScript.Shell
$link = $shell.CreateShortcut((Resolve-Path -LiteralPath $Shortcut).Path)
if ($link.TargetPath -ne (Join-Path $Directory 'witchup-desktop.exe') -or
    $link.WorkingDirectory.TrimEnd('\') -ne $Directory.TrimEnd('\') -or $link.Arguments) {
    throw 'Unexpected installed shortcut target, working directory or arguments'
}
