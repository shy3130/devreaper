# DevReaper Installer for Windows (PowerShell 5.1+ / 7+)
# Usage:
#   irm https://raw.githubusercontent.com/shy3130/devreaper/main/scripts/install.ps1 | iex
#   $env:DEVREAPER_VERSION="v0.2.0"; irm https://raw.githubusercontent.com/shy3130/devreaper/main/scripts/install.ps1 | iex
#   $env:DEVREAPER_UNINSTALL="1"; irm https://raw.githubusercontent.com/shy3130/devreaper/main/scripts/install.ps1 | iex

param(
    [string]$Version = $env:DEVREAPER_VERSION,
    [string]$InstallDir = $(if ($env:DEVREAPER_INSTALL_DIR) { $env:DEVREAPER_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA "devreaper\bin" }),
    [string]$Repo = $(if ($env:DEVREAPER_REPO) { $env:DEVREAPER_REPO } else { "shy3130/devreaper" }),
    [switch]$Uninstall
)

$ErrorActionPreference = "Stop"

if ($env:DEVREAPER_UNINSTALL -eq "1" -or $env:DEVREAPER_UNINSTALL -eq "true") {
    $Uninstall = $true
}

[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

function Remove-FromUserPath {
    param([string]$Dir)
    $userPath = [Environment]::GetEnvironmentVariable("Path", "User")
    if (-not $userPath) { return }
    $parts = $userPath.Split(';') | Where-Object { $_ -and ($_.TrimEnd('\') -ine $Dir.TrimEnd('\')) }
    [Environment]::SetEnvironmentVariable("Path", ($parts -join ';'), "User")
}

function Add-ToUserPath {
    param([string]$Dir)
    $userPath = [Environment]::GetEnvironmentVariable("Path", "User")
    $existing = if ($userPath) { $userPath.Split(';') } else { @() }
    $already = $existing | Where-Object { $_.TrimEnd('\') -ieq $Dir.TrimEnd('\') }
    if (-not $already) {
        $newPath = if ($userPath) { "$userPath;$Dir" } else { $Dir }
        [Environment]::SetEnvironmentVariable("Path", $newPath, "User")
        Write-Host "Added $Dir to your user PATH."
    }
    if (($env:Path.Split(';') | Where-Object { $_.TrimEnd('\') -ieq $Dir.TrimEnd('\') }).Count -eq 0) {
        $env:Path = "$Dir;$env:Path"
    }
}

function Resolve-LatestVersion {
    param([string]$RepoName)
    $headers = @{ "User-Agent" = "devreaper-installer" }
    if ($env:GITHUB_TOKEN) {
        $headers["Authorization"] = "Bearer $env:GITHUB_TOKEN"
        $headers["Accept"] = "application/vnd.github+json"
        $resp = Invoke-RestMethod -Uri "https://api.github.com/repos/$RepoName/releases/latest" -Headers $headers
        if ($resp.tag_name) { return $resp.tag_name }
    }

    # Prefer /releases/latest redirect to avoid unauthenticated API rate limits.
    try {
        $req = [System.Net.HttpWebRequest]::Create("https://github.com/$RepoName/releases/latest")
        $req.AllowAutoRedirect = $true
        $req.UserAgent = "devreaper-installer"
        $res = $req.GetResponse()
        $finalUrl = $res.ResponseUri.AbsoluteUri
        $res.Close()
        if ($finalUrl -match "/releases/tag/([^/?#]+)") {
            return $Matches[1]
        }
    } catch {
        # Fall back to GitHub API below.
    }

    $resp = Invoke-RestMethod -Uri "https://api.github.com/repos/$RepoName/releases/latest" -Headers $headers
    if ($resp.tag_name) { return $resp.tag_name }
    throw "Could not determine latest release for $RepoName. Set `$env:DEVREAPER_VERSION='v0.2.0' and retry."
}

if ($Uninstall) {
    $binPath = Join-Path $InstallDir "devreaper.exe"
    if (Test-Path $binPath) {
        try { & $binPath guard uninstall 2>$null | Out-Null } catch { }
        Remove-Item -Path $binPath -Force
        Write-Host "Removed $binPath"
    } else {
        Write-Host "devreaper.exe not found at $binPath"
    }
    Remove-FromUserPath -Dir $InstallDir
    Write-Host "Config and local data directories were kept."
    return
}

if (-not [Environment]::Is64BitOperatingSystem) {
    throw "Prebuilt Windows binaries require 64-bit Windows (x86_64). Build from source with: cargo install --git https://github.com/$Repo --locked"
}

$arch = $env:PROCESSOR_ARCHITECTURE
if ($arch -ne "AMD64" -and $env:PROCESSOR_ARCHITEW6432 -ne "AMD64") {
    Write-Warning "Detected architecture '$arch'. Installing x86_64-pc-windows-msvc binary (runs via emulation on Windows ARM64)."
}

$target = "x86_64-pc-windows-msvc"

if (-not $Version) {
    Write-Host "Resolving latest DevReaper release..."
    $Version = Resolve-LatestVersion -RepoName $Repo
}
if (-not $Version.StartsWith("v")) {
    $Version = "v$Version"
}

$archiveBase = "devreaper-$Version-$target"
$archiveName = "$archiveBase.zip"
$baseUrl = if ($env:DEVREAPER_BASE_URL) { $env:DEVREAPER_BASE_URL.TrimEnd('/') } else { "https://github.com/$Repo/releases/download/$Version" }
$archiveUrl = "$baseUrl/$archiveName"
$checksumUrl = "$baseUrl/$archiveName.sha256"

$tmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("devreaper-install-" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $tmpDir -Force | Out-Null

try {
    $headers = @{ "User-Agent" = "devreaper-installer" }
    if ($env:GITHUB_TOKEN) { $headers["Authorization"] = "Bearer $env:GITHUB_TOKEN" }

    $zipPath = Join-Path $tmpDir $archiveName
    $shaPath = Join-Path $tmpDir "$archiveName.sha256"

    Write-Host "Downloading DevReaper $Version ($target)..."
    Invoke-WebRequest -Uri $archiveUrl -OutFile $zipPath -Headers $headers -UseBasicParsing
    Invoke-WebRequest -Uri $checksumUrl -OutFile $shaPath -Headers $headers -UseBasicParsing

    Write-Host "Verifying SHA-256 checksum..."
    $expected = ((Get-Content $shaPath -Raw).Trim() -split '\s+')[0].ToLowerInvariant()
    if (-not $expected) { throw "Empty SHA-256 checksum file." }
    $actual = (Get-FileHash -Path $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($expected -ne $actual) {
        throw "SHA-256 mismatch! expected=$expected actual=$actual"
    }

    $extractDir = Join-Path $tmpDir "extracted"
    Expand-Archive -Path $zipPath -DestinationPath $extractDir -Force

    $binSrc = Join-Path (Join-Path $extractDir $archiveBase) "devreaper.exe"
    if (-not (Test-Path $binSrc)) {
        throw "Expected binary missing in archive: $archiveBase\devreaper.exe"
    }

    New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
    $binDst = Join-Path $InstallDir "devreaper.exe"

    try {
        Copy-Item -Path $binSrc -Destination $binDst -Force
    } catch {
        throw "Failed to overwrite $binDst (is devreaper ui or guard currently running?). Stop DevReaper first and retry."
    }

    Add-ToUserPath -Dir $InstallDir

    $installedVer = & $binDst --version
    Write-Host ""
    Write-Host "Installed $installedVer to $binDst"
    Write-Host ""
    Write-Host "Quick start:"
    Write-Host "  devreaper                        # Open interactive terminal (TUI)"
    Write-Host "  devreaper ui                     # Open built-in web console (GUI)"
    Write-Host "  devreaper setup --dry-run        # Preview AI agent integration"
} finally {
    if (Test-Path $tmpDir) {
        Remove-Item -Path $tmpDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}
