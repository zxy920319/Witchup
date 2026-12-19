#requires -Version 7.2
# Internal test artifacts only. Never add a root or change the Windows trust policy.
param([Parameter(Mandatory)][string]$Path,
      [Parameter(Mandatory)][string]$SignerThumbprint,
      [Parameter(Mandatory)][string]$Verifier)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$Verifier = (Resolve-Path -LiteralPath $Verifier).Path
if ((Get-FileHash -LiteralPath $Verifier).Hash -ne '32ECE0A7EB31BD0D16343269C35039E243F012D944EA23617ADF56D847572D34') {
    throw 'Expected osslsigncode 2.16 Windows amd64'
}
$sig = Get-AuthenticodeSignature -LiteralPath $Path
$leaf = $sig.SignerCertificate
if (!$leaf -or $leaf.Thumbprint -ne $SignerThumbprint -or $leaf.Subject -ne $leaf.Issuer -or
    '1.3.6.1.5.5.7.3.3' -notin $leaf.EnhancedKeyUsageList.ObjectId -or !$sig.TimeStamperCertificate) {
    throw 'Expected a timestamped signature from the specified self-signed code signer'
}
$chain = [System.Security.Cryptography.X509Certificates.X509Chain]::new()
try {
    [void]$chain.ChainPolicy.ApplicationPolicy.Add([System.Security.Cryptography.Oid]::new('1.3.6.1.5.5.7.3.8'))
    if (!$chain.Build($sig.TimeStamperCertificate)) { throw 'Untrusted timestamp authority' }
    $dir = New-Item -ItemType Directory -Path (Join-Path $PSScriptRoot ('../../target/installer/verify-' + [guid]::NewGuid()))
    $ca = Join-Path $dir 'signer.pem'
    $tsa = Join-Path $dir 'timestamp.pem'
    $leaf.ExportCertificatePem() | Set-Content -LiteralPath $ca -Encoding ascii
    $chain.ChainElements[-1].Certificate.ExportCertificatePem() | Set-Content -LiteralPath $tsa -Encoding ascii
    $log = & $Verifier verify -CAfile $ca -TSA-CAfile $tsa -in $Path 2>&1
    if ($LASTEXITCODE -ne 0 -or 'Timestamp Server Signature verification: ok' -notin $log -or
        'Signature verification: ok' -notin $log -or 'Number of verified signatures: 1' -notin $log) {
        throw "Internal signature or timestamp failed for $(Split-Path -Leaf $Path)"
    }
} finally {
    $chain.Dispose()
}
