$ErrorActionPreference = "Stop"

$repo = "Harisathwik/skill-stash"
$release = Invoke-RestMethod "https://api.github.com/repos/$repo/releases/latest"
$version = $release.tag_name
$asset = $release.assets | Where-Object { $_.name -eq "skill-stash-x86_64-windows.exe" }

if (-not $asset) {
    Write-Error "No Windows binary found in release $version"
    exit 1
}

$url = $asset.browser_download_url
$dest = "$env:USERPROFILE\.cargo\bin\skill-stash.exe"

# Ensure destination directory exists
$destDir = Split-Path $dest
if (-not (Test-Path $destDir)) {
    New-Item -ItemType Directory -Path $destDir -Force | Out-Null
}

Write-Host "Installing skill-stash $version..."
Invoke-WebRequest $url -OutFile $dest
Write-Host "Installed to $dest"
& $dest --version
