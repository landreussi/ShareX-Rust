# Turns the API_KEYS secret into the SHAREX_* variables that crates/sharex-uploaders/src/api_keys.rs builds in at
# compile time, for the later steps of a GitHub Actions job (through GITHUB_ENV). The secret holds one `NAME=value` line
# per key; blank lines and lines starting with `#` are skipped. An empty or missing secret sets nothing, and the build
# then has no API keys.

$ErrorActionPreference = 'Stop'

# Every key api_keys.rs reads; a test there checks that the two lists match.
$names = @(
    'SHAREX_IMGUR_CLIENT_ID'
    'SHAREX_IMGUR_CLIENT_SECRET'
    'SHAREX_IMAGESHACK_KEY'
    'SHAREX_FLICKR_KEY'
    'SHAREX_FLICKR_SECRET'
    'SHAREX_PASTEBIN_KEY'
    'SHAREX_GITHUB_CLIENT_ID'
    'SHAREX_GITHUB_CLIENT_SECRET'
    'SHAREX_PASTE_EE_KEY'
    'SHAREX_DROPBOX_CLIENT_ID'
    'SHAREX_DROPBOX_CLIENT_SECRET'
    'SHAREX_BOX_CLIENT_ID'
    'SHAREX_BOX_CLIENT_SECRET'
    'SHAREX_SENDSPACE_KEY'
    'SHAREX_MEDIAFIRE_APP_ID'
    'SHAREX_MEDIAFIRE_API_KEY'
    'SHAREX_ONEDRIVE_CLIENT_ID'
    'SHAREX_ONEDRIVE_CLIENT_SECRET'
    'SHAREX_BITLY_CLIENT_ID'
    'SHAREX_BITLY_CLIENT_SECRET'
    'SHAREX_GOOGLE_CLIENT_ID'
    'SHAREX_GOOGLE_CLIENT_SECRET'
)

if (-not $env:API_KEYS) {
    Write-Host 'API_KEYS is not set; building without API keys.'
    exit 0
}
if (-not $env:GITHUB_ENV) {
    throw 'GITHUB_ENV is not set.'
}

$set = [System.Collections.Generic.List[string]]::new()
foreach ($line in $env:API_KEYS -split "`r?`n") {
    $line = $line.Trim()
    if (-not $line -or $line.StartsWith('#')) { continue }
    $name, $value = $line -split '=', 2
    $name = $name.Trim()
    if ($null -eq $value) {
        Write-Host "::warning::API_KEYS has a line without '=' and it is skipped."
        continue
    }
    if ($names -cnotcontains $name) {
        Write-Host "::warning::API_KEYS has an unknown key '$name' and it is skipped."
        continue
    }
    $value = $value.Trim()
    if (-not $value) { continue }
    Write-Host "::add-mask::$value"
    Add-Content -Path $env:GITHUB_ENV -Value "$name=$value" -Encoding utf8
    $set.Add($name)
}

$missing = $names | Where-Object { $set -cnotcontains $_ }
Write-Host "API keys set: $($set.Count) of $($names.Count)."
if ($missing) {
    Write-Host "::warning::API_KEYS has no value for: $($missing -join ', ')"
}
