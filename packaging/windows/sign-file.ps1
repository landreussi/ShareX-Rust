# Signs one file with the ShareX certificate through Artifact Signing. Inno Setup runs it as its sign tool (see
# package-windows.ps1 -Sign) for the uninstaller it puts in the setup and for the setup itself. It needs what the
# release workflow's packaging job has by then: Azure login, the ArtifactSigning module the signing action installed,
# and the account in SIGNING_ENDPOINT, SIGNING_ACCOUNT_NAME and CERTIFICATE_PROFILE_NAME.
param(
    [Parameter(Mandatory)]
    [string]$Path
)

$ErrorActionPreference = "Stop"

foreach ($name in @("SIGNING_ENDPOINT", "SIGNING_ACCOUNT_NAME", "CERTIFICATE_PROFILE_NAME")) {
    if ([string]::IsNullOrWhiteSpace([Environment]::GetEnvironmentVariable($name))) {
        throw "$name is not set."
    }
}

$file = (Resolve-Path -LiteralPath $Path).Path

Import-Module ArtifactSigning
Invoke-ArtifactSigning `
    -Endpoint $env:SIGNING_ENDPOINT `
    -CodeSigningAccountName $env:SIGNING_ACCOUNT_NAME `
    -CertificateProfileName $env:CERTIFICATE_PROFILE_NAME `
    -Files $file `
    -FileDigest SHA256 `
    -TimestampRfc3161 "http://timestamp.acs.microsoft.com" `
    -TimestampDigest SHA256

# Inno Setup only sees the exit code: refuse a file that did not come out signed and timestamped.
$signature = Get-AuthenticodeSignature -LiteralPath $file
if ($signature.Status -ne "Valid" -or -not $signature.TimeStamperCertificate) {
    throw "${file}: signature $($signature.Status), timestamped: $([bool]$signature.TimeStamperCertificate)"
}
Write-Host "${file}: signed by $($signature.SignerCertificate.Subject)"
