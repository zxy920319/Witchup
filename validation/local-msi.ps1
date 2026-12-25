# Run from the repository root with PowerShell 7. Uses the official WiX 3.14.1 NuGet archive.
param([Parameter(Mandatory)][string]$Source,[Parameter(Mandatory)][string]$Thumbprint,[version]$Version='0.1.1',[switch]$Worktree042,[switch]$StageOnly)
$ErrorActionPreference='Stop'
$env:DEEPSEEK_API_KEY=$null
if($Thumbprint -notmatch '^[A-Fa-f0-9]{40}$'){throw 'Invalid signing pin'}
$cert=Get-Item -LiteralPath "Cert:\CurrentUser\My\$Thumbprint"
if($cert.Subject -ne 'CN=Witchup'){throw 'Wrong identity'}
$src=(Resolve-Path $Source).Path
$out=Join-Path $src "Witchup-RC-$Version-x64.msi"
if($Worktree042){
    if($Version.ToString() -ne (Get-Content 'desktop/shell/tauri.conf.json' -Raw | ConvertFrom-Json).version){throw 'Use the current desktop version'}
    $out=Join-Path $src "WuMode-$Version-x64.msi"
    if($StageOnly){$out=Join-Path $src "WuMode-$Version-x64-candidate.msi"}
}
if(Test-Path $out){throw 'Use a new package version'}
$stage=(New-Item -ItemType Directory -Path "$src/build-$Version-$([guid]::NewGuid())").FullName
$zip='target/wix3141.zip'
if(!(Test-Path $zip)){Invoke-WebRequest 'https://api.nuget.org/v3-flatcontainer/wix/3.14.1/wix.3.14.1.nupkg' -OutFile $zip}
$hash=[Convert]::ToBase64String([Security.Cryptography.SHA512]::HashData([IO.File]::ReadAllBytes((Resolve-Path $zip))))
if($hash -cne 'UnChdB0hjeAgMK0v4C+QjEUhZB1OO1PLttenMhi4T3HV58TClIpk6s9nSMm2SLSqIsAaEmdBPD9APCBQ9nn70A=='){throw 'Unexpected WiX archive'}
Expand-Archive -LiteralPath $zip -DestinationPath "$stage/wix"
foreach($file in 'WuMode.exe','WuMode-File-Worker.exe'){
    $sig=Get-AuthenticodeSignature "$src/$file"
    if($sig.Status -ne 'Valid' -or $sig.SignerCertificate.Thumbprint -ne $Thumbprint){throw 'Unexpected signer'}
}
$report=& "$src/WuMode.exe" doctor | Out-String
if($LASTEXITCODE -ne 0 -or $report -notmatch 'WebView2=true Worker=true signedPolicy=true' -or
   (!($Worktree042 -and $StageOnly) -and $report -notmatch 'Client=true')){throw "Self check failed $report"}
if($Worktree042){
    . "$PSScriptRoot/../desktop/installer/receiver-gate.ps1"
    $cli=Join-Path $src 'wumode-client.exe'
    $signature=Get-AuthenticodeSignature -LiteralPath $cli
    if($signature.Status -ne 'Valid'){throw 'CLIENT_SIGNATURE_INVALID'}
    $policy=Get-Content "$PSScriptRoot/../desktop/installer/client-policy.json" -Raw | ConvertFrom-Json
    Assert-ClientPolicy $policy (Get-FileHash $cli).Hash $signature.SignerCertificate.Thumbprint
    Assert-LocalReceiver $src -StageOnly:$StageOnly
}
$template='validation/LocalRC.wxs'
if($Worktree042){
    # Keep the existing desktop shortcut and isolate upgrades from the generic RC.
    [xml]$xml=Get-Content -Raw -LiteralPath $template
    $product=$xml.Wix.Product
    $product.Name="WuMode $Version"
    $product.MajorUpgrade.SetAttribute('AllowSameVersionUpgrades','yes')
    $product.UpgradeCode='C0A1322D-4F85-48F9-8939-37AB03B32920'
    $product.Feature.Title=$product.Name
    $folder=$product.Directory.Directory | Where-Object Id -eq 'LocalAppDataFolder'
    $install=$folder.Directory
    # Programs is an existing shared parent, never owned by this package.
    $location=$xml.CreateElement('SetDirectory',$xml.DocumentElement.NamespaceURI)
    $location.SetAttribute('Id','INSTALLDIR')
    $location.SetAttribute('Value',"[LocalAppDataFolder]Programs\WuMode $Version")
    [void]$product.AppendChild($location)
    $install.Name=$product.Name
    $install.Component.Guid='2C24BE29-6CE3-45B7-A70B-C9F9813C1828'
    $install.Component.Shortcut.Name=$product.Name
    $install.Component.RegistryValue.Key='Software\Witchup\WuMode042'
    $template=Join-Path $stage 'WuMode.wxs'
    $xml.Save($template)
}
& "$stage/wix/tools/candle.exe" -nologo "-dSource=$src" "-dVersion=$Version" "-dVersioned=$([int]$Worktree042.IsPresent)" -out "$stage/rc.wixobj" $template
if($LASTEXITCODE){throw 'Candle failed'}
& "$stage/wix/tools/light.exe" -nologo -out $out "$stage/rc.wixobj"
if($LASTEXITCODE){throw 'Light failed'}
$sig=Set-AuthenticodeSignature -LiteralPath $out -Certificate $cert -HashAlgorithm SHA256
if($sig.Status -ne 'Valid'){throw $sig.StatusMessage}
Get-FileHash $out
