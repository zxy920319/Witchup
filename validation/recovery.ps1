$ErrorActionPreference = 'Stop'
# Synthetic current-user preimage. Never read an existing user journal.
$scope = [Security.Cryptography.DataProtectionScope]::CurrentUser
$plain = [Text.Encoding]::UTF8.GetBytes('{"id":"fixture","before":"original"}')
$blob = [Security.Cryptography.ProtectedData]::Protect($plain, $null, $scope)
$before = [Security.Cryptography.ProtectedData]::Unprotect($blob, $null, $scope)
if (![Linq.Enumerable]::SequenceEqual[byte]($plain, $before)) {throw 'Restore failed'}
$blob[-1] = $blob[-1] -bxor 1
try {
    [void][Security.Cryptography.ProtectedData]::Unprotect($blob, $null, $scope)
    throw 'Tamper accepted'
} catch [Security.Cryptography.CryptographicException] {}
Write-Output 'AV09 current user DPAPI roundtrip and tamper rejection OK'
