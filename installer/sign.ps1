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
New-Item -ItemType Directory -Force -Path $dir | Out-Null
Export-Certificate -Cert $cert -FilePath (Join-Path $dir "NoteRift-SelfSigned.cer") -Force | Out-Null

$signtool = $env:SIGNTOOL
if (-not $signtool) {
  $kits = Join-Path ${env:ProgramFiles(x86)} "Windows Kits\10\bin"
  $signtool = Get-ChildItem $kits -Directory -ErrorAction SilentlyContinue |
    Where-Object { Test-Path (Join-Path $_.FullName "x64\signtool.exe") } |
    Sort-Object Name -Descending |
    ForEach-Object { Join-Path $_.FullName "x64\signtool.exe" } |
    Select-Object -First 1
}
if (-not $signtool) { throw "signtool.exe not found; set SIGNTOOL to its full path" }

# Timestamp when the network allows it, then fall back to a plain signature.
& $signtool sign /sha1 $cert.Thumbprint /fd SHA256 /td SHA256 `
  /tr http://timestamp.digicert.com $Path | Out-Null
if ($LASTEXITCODE -ne 0) {
  Write-Host "timestamping unavailable, signing without a timestamp"
  & $signtool sign /sha1 $cert.Thumbprint /fd SHA256 $Path | Out-Null
}
if ($LASTEXITCODE -ne 0) { throw "signing failed for $Path" }

$sig = Get-AuthenticodeSignature $Path
Write-Host ("signed {0}: {1}" -f (Split-Path $Path -Leaf), $sig.Status)
if ($sig.Status -ne "Valid") {
  Write-Host ("  note: {0}" -f $sig.StatusMessage)
  Write-Host "  import installer\signing\NoteRift-SelfSigned.cer into Trusted Root to trust this build"
}
