<#
.SYNOPSIS
    Installs or updates the prebuilt skill-stash Windows binary from GitHub Releases.

.PARAMETER Version
    Optional stable release tag (vX.Y.Z). Defaults to the latest stable GitHub release.

.PARAMETER Destination
    Optional path ending in skill-stash.exe. Defaults to ~\.cargo\bin\skill-stash.exe.

.NOTES
    The download is verified against the SHA-256 digest GitHub publishes for the
    release asset before it is executed or installed. A previously installed binary is
    moved next to the destination as "<name>.rollback-<UTC time>-<id>" and kept; running
    copies are never stopped.
#>
param(
    [string]$Version,
    [string]$Destination
)

$ErrorActionPreference = "Stop"

$Repo = "Harisathwik/skill-stash"
$AssetName = "skill-stash-x86_64-windows.exe"
$ApiBase = "https://api.github.com/repos/$Repo/releases"
$DownloadBase = "https://github.com/$Repo/releases/download"
$HttpTimeoutSec = 30
$DownloadDeadlineSec = 600
$MaxAssetBytes = 256MB
$VersionCheckTimeoutMs = 15000
$LockTimeoutMs = 120000
$TagPattern = '^v[0-9]+\.[0-9]+\.[0-9]+\z'
$DigestPattern = '^sha256:([0-9a-fA-F]{64})\z'

function Get-Sha256Hex {
    param([IO.Stream]$Stream)
    $sha = [Security.Cryptography.SHA256]::Create()
    try {
        return ([BitConverter]::ToString($sha.ComputeHash($Stream)) -replace '-', '').ToLowerInvariant()
    } finally {
        $sha.Dispose()
    }
}

function Get-FileSha256Hex {
    param([string]$Path)
    $stream = New-Object IO.FileStream($Path, [IO.FileMode]::Open, [IO.FileAccess]::Read,
        ([IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete))
    try { return Get-Sha256Hex $stream } finally { $stream.Dispose() }
}

function Get-ReleaseInfo {
    param([string]$RequestedTag)

    if ($RequestedTag) { $uri = "$ApiBase/tags/$RequestedTag" } else { $uri = "$ApiBase/latest" }
    $headers = @{
        "Accept"               = "application/vnd.github+json"
        "User-Agent"           = "skill-stash-installer"
        "X-GitHub-Api-Version" = "2022-11-28"
    }
    try {
        $release = Invoke-RestMethod -Uri $uri -Headers $headers -TimeoutSec $HttpTimeoutSec -Method Get
    } catch {
        $status = $null
        if ($_.Exception.Response) { $status = [int]$_.Exception.Response.StatusCode }
        if ($status -eq 404) {
            if ($RequestedTag) { throw "Release $RequestedTag was not found in $Repo." }
            throw "No published release was found in $Repo."
        }
        if ($status) { throw "GitHub release lookup failed (HTTP $status)." }
        throw "GitHub release lookup failed (network error or timeout)."
    }

    $tag = [string]$release.tag_name
    if ($tag -cnotmatch $TagPattern) { throw "Release metadata has an unsupported tag; expected vX.Y.Z." }
    if ($RequestedTag -and $tag -cne $RequestedTag) { throw "Release metadata does not match requested tag $RequestedTag." }
    if ($release.draft -ne $false) { throw "Release $tag is a draft; refusing to install." }
    if ($release.prerelease -ne $false) { throw "Release $tag is a prerelease; refusing to install." }

    $assets = @($release.assets | Where-Object { $_.name -ceq $AssetName })
    if ($assets.Count -ne 1) { throw "Release $tag does not contain exactly one $AssetName asset." }
    $asset = $assets[0]
    if ($asset.state -and $asset.state -ne "uploaded") { throw "Asset $AssetName in $tag is not fully uploaded." }
    if ([string]$asset.digest -notmatch $DigestPattern) { throw "Asset $AssetName in $tag has no valid sha256 digest in GitHub metadata." }

    $size = $null
    if ($null -ne $asset.size) {
        $parsed = 0L
        if (-not [long]::TryParse([string]$asset.size, [ref]$parsed) -or $parsed -le 0 -or $parsed -gt $MaxAssetBytes) {
            throw "Asset $AssetName in $tag reports an invalid size."
        }
        $size = $parsed
    }

    return [pscustomobject]@{
        Tag    = $tag
        Digest = $Matches[1].ToLowerInvariant()
        Size   = $size
        Url    = "$DownloadBase/$tag/$AssetName"
    }
}

function Save-ReleaseAsset {
    param([string]$Url, [string]$Path, $ExpectedSize)

    $request = [Net.HttpWebRequest]::Create($Url)
    $request.Method = "GET"
    $request.UserAgent = "skill-stash-installer"
    $request.Timeout = $HttpTimeoutSec * 1000
    $request.ReadWriteTimeout = $HttpTimeoutSec * 1000
    $request.AllowAutoRedirect = $true
    $request.MaximumAutomaticRedirections = 5

    $response = $null
    $source = $null
    $target = $null
    try {
        try {
            $response = $request.GetResponse()
        } catch [Net.WebException] {
            $status = $null
            if ($_.Exception.Response) { $status = [int]$_.Exception.Response.StatusCode }
            if ($status) { throw "Download failed (HTTP $status)." }
            throw "Download failed (network error or timeout)."
        }
        if ($response.ResponseUri.Scheme -ne "https") { throw "Download was redirected to a non-HTTPS location." }
        if ($response.ContentLength -gt $MaxAssetBytes) { throw "Download is larger than the allowed maximum." }
        if ($null -ne $ExpectedSize -and $response.ContentLength -ge 0 -and $response.ContentLength -ne $ExpectedSize) {
            throw "Download size does not match release metadata."
        }

        $source = $response.GetResponseStream()
        $target = New-Object IO.FileStream($Path, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
        $buffer = New-Object byte[] 81920
        $total = 0L
        $clock = [Diagnostics.Stopwatch]::StartNew()
        try {
            while (($read = $source.Read($buffer, 0, $buffer.Length)) -gt 0) {
                $total += $read
                if ($total -gt $MaxAssetBytes) { throw "Download is larger than the allowed maximum." }
                if ($clock.Elapsed.TotalSeconds -gt $DownloadDeadlineSec) { throw "Download exceeded the time limit." }
                $target.Write($buffer, 0, $read)
            }
        } catch [IO.IOException] {
            throw "Download failed (read error or timeout)."
        }
        if ($null -ne $ExpectedSize -and $total -ne $ExpectedSize) { throw "Download size does not match release metadata." }
    } finally {
        if ($target) { $target.Dispose() }
        if ($source) { $source.Dispose() }
        if ($response) { $response.Close() }
    }
}

function Assert-CliVersion {
    param([string]$ExePath, [string]$ExpectedOutput)

    $info = New-Object Diagnostics.ProcessStartInfo
    $info.FileName = $ExePath
    $info.Arguments = "--version"
    $info.UseShellExecute = $false
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $info.CreateNoWindow = $true

    $process = [Diagnostics.Process]::Start($info)
    try {
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit($VersionCheckTimeoutMs)) {
            try { $process.Kill() } catch { }
            throw "Downloaded binary did not answer --version in time."
        }
        $process.WaitForExit()
        if ($process.ExitCode -ne 0) { throw "Downloaded binary exited with code $($process.ExitCode) for --version." }
        $actual = $stdout.Result.Trim()
        if ($actual -cne $ExpectedOutput) {
            $shown = ($actual -replace "[^\x20-\x7E]", "?")
            if ($shown.Length -gt 64) { $shown = $shown.Substring(0, 64) }
            throw "Downloaded binary reports version '$shown', expected '$ExpectedOutput'."
        }
    } finally {
        $process.Dispose()
    }
}

function Resolve-DestinationPath {
    param([string]$Requested)

    if (-not $Requested) {
        if (-not $env:USERPROFILE) { throw "USERPROFILE is not set; pass -Destination." }
        return (Join-Path $env:USERPROFILE ".cargo\bin\skill-stash.exe")
    }
    $provider = $null; $drive = $null
    $full = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Requested, [ref]$provider, [ref]$drive)
    if ($provider.Name -ne "FileSystem") { throw "-Destination must be a file system path." }
    return $full
}

function Lock-Destination {
    param([string]$Path)

    $clock = [Diagnostics.Stopwatch]::StartNew()
    while ($true) {
        try {
            return [IO.FileStream]::new($Path, [IO.FileMode]::OpenOrCreate,
                [IO.FileAccess]::ReadWrite, [IO.FileShare]::None, 4096, [IO.FileOptions]::DeleteOnClose)
        } catch [IO.IOException] {
            $code = $_.Exception.HResult -band 0xffff
            if ($code -ne 32 -and $code -ne 33) { throw }
            if ($clock.ElapsedMilliseconds -ge $LockTimeoutMs) {
                throw "Another skill-stash install for this destination is still running."
            }
            Start-Sleep -Milliseconds 200
        }
    }
}

function Install-SkillStash {
    if ($env:OS -ne "Windows_NT" -or -not [Environment]::Is64BitOperatingSystem) {
        throw "This installer supports 64-bit Windows only."
    }
    try { [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12 } catch { }

    if ($Version -and $Version -cnotmatch $TagPattern) { throw "-Version must be a stable tag like v1.2.3." }

    $requestedPath = Resolve-DestinationPath $Destination
    # Require the installed long filename so an 8.3 alias cannot bypass recovery.
    if ([IO.Path]::GetFileName($requestedPath) -ine "skill-stash.exe") {
        throw "-Destination must end in skill-stash.exe."
    }
    $destDir = [IO.Path]::GetDirectoryName($requestedPath)
    $dest = Join-Path $destDir "skill-stash.exe"
    if (Test-Path -LiteralPath $dest -PathType Container) { throw "-Destination is a directory." }

    [IO.Directory]::CreateDirectory($destDir) | Out-Null

    # The lock follows filesystem aliases to the same installation.
    $lock = Lock-Destination "$dest.install-lock"
    $stage = $null
    $pending = "$dest.update-pending"
    try {
        # An unfinished swap never takes precedence over the saved original.
        if (Test-Path -LiteralPath $pending -PathType Leaf) {
            try {
                if (Test-Path -LiteralPath $dest) {
                    [IO.File]::Move($dest, "$dest.rejected-$([Guid]::NewGuid().ToString('N'))")
                }
                [IO.File]::Move($pending, $dest)
            } catch {
                throw "Could not restore $pending after an interrupted update. Do not launch $dest until the original is restored."
            }
            Write-Host "Restored the executable from an interrupted update."
        }

        $release = Get-ReleaseInfo $Version
        $tag = $release.Tag
        $expectedOutput = "skill-stash $($tag.Substring(1))"
        if (Test-Path -LiteralPath $dest -PathType Leaf) {
            if ((Get-FileSha256Hex $dest) -eq $release.Digest) {
                Write-Host "skill-stash $tag is already installed at $dest (SHA-256 matches); nothing to do."
                return
            }
        }

        $id = [Guid]::NewGuid().ToString("N").Substring(0, 12)
        $baseName = [IO.Path]::GetFileNameWithoutExtension($dest)
        $stage = Join-Path $destDir "$baseName.stage-$id.exe"

        Write-Host "Installing skill-stash $tag..."
        Save-ReleaseAsset -Url $release.Url -Path $stage -ExpectedSize $release.Size

        # Hold the staged file read-locked (no writers) from hashing through execution.
        $hold = New-Object IO.FileStream($stage, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
        try {
            if ((Get-Sha256Hex $hold) -ne $release.Digest) {
                throw "SHA-256 of the download does not match GitHub's published digest; nothing was installed."
            }
            Assert-CliVersion -ExePath $stage -ExpectedOutput $expectedOutput
        } finally {
            $hold.Dispose()
        }

        # Non-overwriting moves let running Windows clients keep their original image.
        $stamp = [DateTime]::UtcNow.ToString("yyyyMMddTHHmmssZ")
        $rollback = "$dest.rollback-$stamp-$id"
        $movedOld = $false
        $installedNew = $false
        try {
            if (Test-Path -LiteralPath $dest) {
                [IO.File]::Move($dest, $pending)
                $movedOld = $true
            }
            [IO.File]::Move($stage, $dest)
            $installedNew = $true
            if ((Get-FileSha256Hex $dest) -ne $release.Digest) {
                throw "Installed file failed post-install SHA-256 verification."
            }
            if ($movedOld) { [IO.File]::Move($pending, $rollback) }
        } catch {
            $reason = $_.Exception.Message
            try {
                if ($installedNew) { [IO.File]::Move($dest, "$dest.rejected-$stamp-$id") }
                if ($movedOld) { [IO.File]::Move($pending, $dest) }
            } catch {
                throw "Install failed ($reason) and recovery failed. Do not launch $dest; check for the saved original at $pending."
            }
            throw "Install failed; destination restored to its prior state. ($reason)"
        }

        Write-Host "Installed to $dest"
        if ($movedOld) { Write-Host "Previous version retained at $rollback." }
        Write-Host $expectedOutput
    } finally {
        try {
            if ((Test-Path -LiteralPath $pending -PathType Leaf) -and -not (Test-Path -LiteralPath $dest)) {
                try { [IO.File]::Move($pending, $dest) } catch { Write-Warning "Restore $pending to $dest before reconnecting." }
            }
            if ($stage -and (Test-Path -LiteralPath $stage)) {
                try { Remove-Item -LiteralPath $stage -Force } catch { Write-Warning "Could not remove staged file $stage." }
            }
        } finally {
            $lock.Dispose()
        }
    }
}

try {
    Install-SkillStash
} catch {
    throw "skill-stash install failed: $($_.Exception.Message)"
}
