$ErrorActionPreference = 'Stop'

$repo = if ($env:HYPERCOOP_REPO) { $env:HYPERCOOP_REPO } else { 'Helix128/hypercoop' }
$version = if ($env:HYPERCOOP_VERSION) { $env:HYPERCOOP_VERSION } else { 'latest' }
$installDir = if ($env:HYPERCOOP_INSTALL_DIR) { $env:HYPERCOOP_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA 'Programs\hypercoop\bin' }

if ($repo -notmatch '^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$') { throw 'HYPERCOOP_REPO must be in owner/repo format.' }
if ($version -ne 'latest' -and $version -notmatch '^v[A-Za-z0-9._+-]+$') { throw 'Set HYPERCOOP_VERSION to a valid v* tag.' }

$base = "https://github.com/$repo/releases"
$prefix = if ($version -eq 'latest') { "$base/latest/download" } else { "$base/download/$version" }
$archive = 'hypercoop_windows_amd64.zip'

$tmp = Join-Path ([IO.Path]::GetTempPath()) ("hypercoop-" + [Guid]::NewGuid())
New-Item -ItemType Directory -Path $tmp | Out-Null
try {
    Invoke-WebRequest -UseBasicParsing -Uri "$prefix/$archive" -OutFile (Join-Path $tmp $archive)
    Invoke-WebRequest -UseBasicParsing -Uri "$prefix/checksums.txt" -OutFile (Join-Path $tmp 'checksums.txt')

    $line = Get-Content (Join-Path $tmp 'checksums.txt') | Where-Object { ($_ -split '\s+')[1] -replace '^\*', '' -eq $archive } | Select-Object -First 1
    if (-not $line) { throw "$archive not found in checksums.txt" }
    $expected = ($line -split '\s+')[0].ToLowerInvariant()
    $actual = (Get-FileHash -Algorithm SHA256 (Join-Path $tmp $archive)).Hash.ToLowerInvariant()
    if ($actual -ne $expected) { throw "Checksum mismatch for $archive" }

    Expand-Archive -LiteralPath (Join-Path $tmp $archive) -DestinationPath (Join-Path $tmp 'extract')
    New-Item -ItemType Directory -Force -Path $installDir | Out-Null
    Copy-Item -Force (Join-Path $tmp 'extract\hypercoop.exe') (Join-Path $installDir 'hypercoop.exe')

    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    if (($userPath -split ';') -notcontains $installDir) {
        [Environment]::SetEnvironmentVariable('Path', "$userPath;$installDir", 'User')
        Write-Host "Added $installDir to your user PATH (restart the terminal)."
    }
    Write-Host "Installed hypercoop in $installDir"
} finally {
    Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
}
