# Signs a file with a code-signing certificate from the current user's store.
# If no such certificate exists, a self-signed one is created and its public
# half is exported to installer/signing/NoteRift-SelfSigned.cer so it can be
# trusted on machines that should accept the build.
#
#   powershell -ExecutionPolicy Bypass -File installer/sign.ps1 -Path dist/NoteRift.exe
param(
  [Parameter(Mandatory = $true)][string]$Path,
  [string]$Subject = "CN=NoteRift Self-Signed"
)
$ErrorActionPreference = "Stop"
$Path = (Resolve-Path $Path).Path

$cert = Get-ChildItem Cert:\CurrentUser\My -CodeSigningCert |
  Where-Object { $_.Subject -eq $Subject -and $_.HasPrivateKey } |
  Sort-Object NotAfter -Descending |
  Select-Object -First 1

if (-not $cert) {
  Write-Host "no code-signing certificate found, creating self-signed one"
  $cert = New-SelfSignedCertificate `
    -Type CodeSigningCert `
    -Subject $Subject `
    -KeyUsage DigitalSignature `
    -KeyAlgorithm RSA `
    -KeyLength 3072 `
    -HashAlgorithm SHA256 `
    -CertStoreLocation Cert:\CurrentUser\My `
    -NotAfter (Get-Date).AddYears(5)
  Write-Host "created certificate $($cert.Thumbprint), valid until $($cert.NotAfter.ToString('yyyy-MM-dd'))"
}

$dir = Join-Path $PSScriptRoot "signing"
New-Item -ItemType Directory -Force -Path $dir | Out-N