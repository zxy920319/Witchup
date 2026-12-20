# Run from the repository root with PowerShell 7 after building desktop/ui.
param([Parameter(Mandatory)][string]$Thumbprint,[Parameter(Mandatory)][string]$Client,[Parameter(Mandatory)][string]$ClientHash)
$ErrorActionPreference='Stop'
$env:DEEPSEEK_API_KEY=$null
if($Thumbprint -notmatch '^[A-Fa-f0-9]{40}$' -or $ClientHash -notmatch '^[A-Fa-f0-9]{64}$'){throw 'Invalid pin'}
$cert=Get-Item -LiteralPath "Cert:\CurrentUser\My\$Thumbprint"
if($cert.Subject -ne 'CN=Witchup' -or !$cert.HasPrivateKey){throw 'Missing signing identity'}
function Set-CandidateSignature([string]$Path) {
    $result=Set-AuthenticodeSignature -LiteralPath $Path -Certificate $cert -HashAlgorithm SHA256
    if($result.Status -ne 'Valid'){throw $result.StatusMessage}
}
if((Get-FileHash -LiteralPath $Client).Hash -ne $ClientHash){throw 'Unexpected Client'}
$env:WITCHUP_CLIENT_SHA256=$ClientHash.ToLowerInvariant()
$env:WITCHUP_WORKER_CERT_SHA256=$cert.GetCertHashString('SHA256')
$env:TAURI_CONFIG='{"identifier":"app.witchup.desktop.localrc","productName":"Witchup RC","app":{"windows":[{"title":"Witchup RC","width":1140,"height":760,"minWidth":840,"minHeight":570}]}}'
$dir=(New-Item -ItemType Directory -Path ("target/rc-"+[guid]::NewGuid())).FullName
Write-Output $dir
cargo build --locked --release -p witchup-file-worker
if($LASTEXITCODE){throw 'Worker build failed'}
$worker=Join-Path $dir 'witchup-file-worker.exe'
Copy-Item target/release/witchup-file-worker.exe $worker
Set-CandidateSignature $worker
$env:WITCHUP_WORKER_IMAGE_SHA256=(Get-FileHash $worker).Hash
Copy-Item -LiteralPath $Client -Destination "$dir/witchup-client.exe"
cargo build --locked --release -p witchup-desktop --features local-rc -j 6
if($LASTEXITCODE){throw 'Desktop build failed'}
$app=Join-Path $dir 'witchup-desktop.exe'
Copy-Item target/release/witchup-desktop.exe $app
Set-CandidateSignature $app
& $app doctor | Write-Output
if($LASTEXITCODE){throw "Doctor failed $LASTEXITCODE"}
Get-FileHash "$dir/*.exe" | Select-Object Hash,Path
