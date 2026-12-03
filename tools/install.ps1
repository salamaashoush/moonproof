# Moonproof CLI installer for Windows (PowerShell 5.1+ / PowerShell 7+)
#
# Usage:
#   irm https://github.com/salamaashoush/moonproof/releases/latest/download/install.ps1 | iex
#   $env:MOONPROOF_TAG = "v0.1.0"; irm https://github.com/salamaashoush/moonproof/releases/latest/download/install.ps1 | iex

$ErrorActionPreference = "Stop"

$RepoOwner = if ($env:MOONPROOF_REPO_OWNER) { $env:MOONPROOF_REPO_OWNER } else { "salamaashoush" }
$RepoName  = if ($env:MOONPROOF_REPO_NAME)  { $env:MOONPROOF_REPO_NAME }  else { "moonproof" }
$Tag       = if ($env:MOONPROOF_TAG)        { $env:MOONPROOF_TAG }        else { "latest" }
$Prefix    = if ($env:MOONPROOF_PREFIX)     { $env:MOONPROOF_PREFIX }     else { Join-Path $HOME ".moonproof" }

$Arch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString().ToLower()
switch ($Arch) {
    "x64"   { $Target = "x86_64-pc-windows-msvc" }
    "arm64" { $Target = "aarch64-pc-windows-msvc" }
    default { throw "Unsupported Windows architecture: $Arch" }
}

$Archive = "moonproof-$Target.zip"
if ($Tag -eq "latest") {
    $BaseUrl = "https://github.com/$RepoOwner/$RepoName/releases/latest/download"
} else {
    $BaseUrl = "https://github.com/$RepoOwner/$RepoName/releases/download/$Tag"
}

$Tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("moonproof-install-" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $Tmp | Out-Null

try {
    $ArchivePath = Join-Path $Tmp $Archive
    $SumsPath    = Join-Path $Tmp "SHA256SUMS.txt"

    Write-Host "==> fetching $Archive"
    Invoke-WebRequest -UseBasicParsing -Uri "$BaseUrl/$Archive" -OutFile $ArchivePath

    Write-Host "==> fetching SHA256SUMS.txt"
    Invoke-WebRequest -UseBasicParsing -Uri "$BaseUrl/SHA256SUMS.txt" -OutFile $SumsPath

    $ExpectedLine = Get-Content $SumsPath | Where-Object { $_ -match ("\s+" + [regex]::Escape($Archive) + "$") } | Select-Object -First 1
    if (-not $ExpectedLine) {
        throw "$Archive not listed in SHA256SUMS.txt"
    }
    $ExpectedHash = ($ExpectedLine -split "\s+")[0].ToLower()
    $ActualHash   = (Get-FileHash -Algorithm SHA256 -Path $ArchivePath).Hash.ToLower()
    if ($ExpectedHash -ne $ActualHash) {
        throw "SHA-256 mismatch for $Archive (expected $ExpectedHash, got $ActualHash)"
    }
    Write-Host "==> verified SHA-256 checksum"

    Expand-Archive -Path $ArchivePath -DestinationPath $Tmp -Force
    $Stage = Join-Path $Tmp "moonproof-$Target"

    $BinDir     = Join-Path $Prefix "bin"
    $LibNodeDir = Join-Path $Prefix "lib\moonproof\node"
    New-Item -ItemType Directory -Force -Path $BinDir | Out-Null

    Copy-Item (Join-Path $Stage "bin\moonproof.exe") (Join-Path $BinDir "moonproof.exe") -Force
    if (Test-Path (Join-Path $Stage "bin\moonproof-server.exe")) {
        Copy-Item (Join-Path $Stage "bin\moonproof-server.exe") (Join-Path $BinDir "moonproof-server.exe") -Force
    }
    if (Test-Path (Join-Path $Stage "bin\moonproof-wallet-server.exe")) {
        Copy-Item (Join-Path $Stage "bin\moonproof-wallet-server.exe") (Join-Path $BinDir "moonproof-wallet-server.exe") -Force
    }
    if (Test-Path (Join-Path $Stage "lib\moonproof\node")) {
        if (Test-Path $LibNodeDir) { Remove-Item -Recurse -Force $LibNodeDir }
        New-Item -ItemType Directory -Force -Path $LibNodeDir | Out-Null
        Copy-Item (Join-Path $Stage "lib\moonproof\node\*") $LibNodeDir -Recurse -Force
    }

    $UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
    if (-not $UserPath) { $UserPath = "" }
    if (($UserPath -split ";") -notcontains $BinDir) {
        $NewPath = if ($UserPath) { "$UserPath;$BinDir" } else { $BinDir }
        [Environment]::SetEnvironmentVariable("Path", $NewPath, "User")
        Write-Host "==> added $BinDir to your user PATH (restart your terminal to pick it up)"
    }

    Write-Host "==> installed $(Join-Path $BinDir 'moonproof.exe')"
} finally {
    Remove-Item -Recurse -Force $Tmp -ErrorAction SilentlyContinue
}
