#requires -Version 7.2
# Read the compiled database in read-only mode. No installer actions are run.
param([Parameter(Mandatory)][string]$Msi, [Parameter(Mandatory)][string]$Version, [switch]$IncludeMft)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$engine = New-Object -ComObject WindowsInstaller.Installer
$db = $engine.OpenDatabase((Resolve-Path -LiteralPath $Msi).Path, 0)
function Read-MsiRows([string]$Sql, [int]$Columns) {
    $view = $db.OpenView($Sql)
    try {
        [void]$view.Execute()
        while ($row = $view.Fetch()) {
            @(for ($i=1; $i -le $Columns; $i++) { $row.StringData($i) }) -join '|'
        }
    } finally {
        [void]$view.Close()
        [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($view)
    }
}
function Test-Layout {
$family = '{ECA12882-FCC1-4D25-BA99-425069625DCC}'
$props = Read-MsiRows 'SELECT `Property`, `Value` FROM `Property`' 2
if ($props -notcontains "ProductVersion|$Version" -or $props -notcontains "UpgradeCode|$family") {
    throw 'Unexpected version or upgrade family'
}
# MSI attribute bits: migrate features 1, detect only 2, inclusive bounds 256 and 512.
$rules = Read-MsiRows 'SELECT * FROM `Upgrade`' 7
$expected = @(
    "$family||$Version||1||WIX_UPGRADE_DETECTED"
    "$family|$Version|||2||WIX_DOWNGRADE_DETECTED"
    "$family|$Version|$Version||770||SAME_VERSION_FOUND"
)
if (Compare-Object $expected $rules) { throw 'Upgrade ranges do not protect existing installations' }
$conditions = Read-MsiRows 'SELECT `Condition` FROM `LaunchCondition`' 1
foreach ($condition in 'Installed OR NOT SAME_VERSION_FOUND','NOT WIX_DOWNGRADE_DETECTED',
                       'Installed OR NOT ALLUSERS','Installed OR VersionNT64') {
    if ($conditions -notcontains $condition) { throw "Missing launch condition $condition" }
}
$sequence = @{}
foreach ($entry in (Read-MsiRows 'SELECT `Action`, `Sequence` FROM `InstallExecuteSequence`' 2)) {
    $action,$position = $entry.Split('|')
    $sequence[$action] = [int]$position
}
$last = 0
foreach ($action in 'FindRelatedProducts','AppSearch','SetINSTALLFOLDER','LaunchConditions',
                     'InstallInitialize','RemoveExistingProducts','InstallFiles','InstallFinalize') {
    if ($sequence[$action] -le $last) { throw "Missing or misordered installer action $action" }
    $last = $sequence[$action]
}
$registry = Read-MsiRows 'SELECT `Root`, `Key`, `Name`, `Value` FROM `Registry`' 4
$key = '1|Software\Witchup\DesktopPreview'
if (Compare-Object $registry @("$key|InstallLocation|[INSTALLFOLDER]","$key|Worker|$Version","$key|Manifest|$Version")) {
    throw 'Unexpected user registry changes'
}
# Verify the compiled ownership and key paths, not just the set of registry values.
$owners = @(Read-MsiRows 'SELECT `Component`.`Component`, `ComponentId`, `Directory_`, `Component`.`Attributes`, `Registry`.`Name` FROM `Component`, `Registry` WHERE `Component`.`KeyPath` = `Registry`.`Registry` AND `Component`.`Component` = `Registry`.`Component_`' 5)
$expectedOwners = @(
    'Desktop|{03BBAADF-D288-4816-A9E8-EFF217DFFB11}|INSTALLFOLDER|260|InstallLocation'
    'Worker|{B1C01BD6-E788-46CD-9582-A9767B7B10C6}|INSTALLFOLDER|260|Worker'
    'Inventory|{DA8754F3-62C7-41A1-BE5E-B94C87E424CC}|INSTALLFOLDER|260|Manifest'
)
if (@(Read-MsiRows 'SELECT `Component` FROM `Component`' 1).Count -ne 3 -or
    (Compare-Object $expectedOwners $owners)) { throw 'Unexpected component ownership or registry key path' }
$files = @(Read-MsiRows 'SELECT `File`, `Component_`, `FileName` FROM `File`' 3 | ForEach-Object {
    # FileName optionally stores an 8.3 alias before the long name.
    $_ -replace '^([^|]+\|[^|]+\|)[^|]+\|', '$1'
})
$expectedFiles = 'Host|Desktop|WuMode.exe','Companion|Worker|WuMode-File-Worker.exe',
    'Manifest|Inventory|components.json','Notices|Inventory|ThirdPartyNotices.txt','Recovery|Inventory|Recovery.txt'
if ($IncludeMft) { $expectedFiles += 'MftHelper|Worker|WuMode-MFT.exe' }
if (Compare-Object $expectedFiles $files -CaseSensitive) { throw 'Unexpected file ownership' }
$links = @(Read-MsiRows 'SELECT `Shortcut`, `Directory_`, `Component_`, `Target`, `WkDir`, `Arguments` FROM `Shortcut`' 6)
if ($links.Count -ne 1 -or $links[0] -cne 'OpenDesktop|ProgramMenuFolder|Desktop|[#Host]|INSTALLFOLDER|') {
    throw 'Unexpected shortcut target, working directory or arguments'
}
$identities = @(Read-MsiRows 'SELECT * FROM `MsiShortcutProperty`' 4)
if ($identities.Count -ne 1 -or $identities[0] -cnotlike '*|OpenDesktop|System.AppUserModel.ID|app.witchup.desktop.preview') {
    throw 'Unexpected shortcut notification identity'
}
$tables = Read-MsiRows 'SELECT `Name` FROM `_Tables`' 1
foreach ($table in 'Environment','ServiceInstall','ServiceControl') {
    if ($tables -contains $table) { throw "Unexpected installer table $table" }
}
}
try {
    Test-Layout
} finally {
    # SignTool needs an exclusive handle immediately after the table checks.
    [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($db)
    [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($engine)
}
