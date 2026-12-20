# Run from the repository root with PowerShell 7. Uses the official WiX 3.14.1 NuGet archive.
param([Parameter(Mandatory)][string]$Source,[Parameter(Mandatory)][string]$Thumbprint,[version]$Version='0.1.1')
$ErrorActionPreference='Stop'
$env:DEEPSEEK_API_KEY=$null
if($Thumbprint -notmatch '^[A-Fa-f0-9]{40}$'){throw 'Invalid signing pin'}
$cert=Get-Item -LiteralPath "Cert:\CurrentUser\My\$Thumbprint"
if($cert.Subject -ne 'CN=Witchup'){throw 'Wrong identity'}
$src=(Resolve-Path $Source).Path
$out=Join-Path $src "Witchup-RC-$Version-x64.msi"
if(Test-Path $out){throw 'Use a new package version'}
$stage=(New-Item -ItemType Directory -Path "$src/build-$Version").FullName
$zip='target/wix3141.zip'
if(!(Test-Path $zip)){Invoke-WebRequest 'https://api.nuget.org/v3-flatcontainer/wix/3.14.1/wix.3.14.1.nupkg' -OutFile $zip}
$hash=[Convert]::ToBase64String([Security.Cryptography.SHA512]::HashData([IO.File]::ReadAllBytes((Resolve-Path $zip))))
if($hash -cne 'UnChdB0hjeAgMK0v4C+QjEUhZB1OO1PLttenMhi4T3HV58TClIpk6s9nSMm2SLSqIsAaEmdBPD9APCBQ9nn70A=='){throw 'Unexpected WiX archive'}
Expand-Archive -LiteralPath $zip -DestinationPath "$stage/wix"
foreach($file in 'witchup-desktop.exe','witchup-file-worker.exe'){
    $sig=Get-AuthenticodeSignature "$src/$file"
    if($sig.Status -ne 'Valid' -or $sig.SignerCertificate.Thumbprint -ne $Thumbprint){throw 'Unexpected signer'}
}
$report=& "$src/witchup-desktop.exe" doctor | Out-String
if($LASTEXITCODE -ne 0 -or $report -notmatch 'Client=true'){throw "Self check failed $report"}
& "$stage/wix/tools/candle.exe" -nologo "-dSource=$src" "-dVersion=$Version" -out "$stage/rc.wixobj" validation/LocalRC.wxs
if($LASTEXITCODE){throw 'Candle failed'}
& "$stage/wix/tools/light.exe" -nologo -out $out "$stage/rc.wixobj"
if($LASTEXITCODE){throw 'Light failed'}
$sig=Set-AuthenticodeSignature -LiteralPath $out -Certificate $cert -HashAlgorithm SHA256
if($sig.Status -ne 'Valid'){throw $sig.StatusMessage}
Get-FileHash $out
