#requires -Version 7.2
# Fixed entry point for the core library tests: build the matching debug Worker
# first, because those tests resolve target/debug/WuMode-File-Worker.exe.
[CmdletBinding()]
param(
    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]]$TestArgs
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    & cargo build --locked -p wumode-file-worker
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    if ($TestArgs.Count -eq 0) {
        & cargo test --locked -p wumode-core --lib -- --test-threads=1
    } else {
        & cargo test --locked -p wumode-core --lib -- --test-threads=1 @TestArgs
    }
    exit $LASTEXITCODE
}
finally {
    Pop-Location
}
