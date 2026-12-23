# Install the latest (or HYPERCOOP_VERSION) hypercoop release from GitHub on Windows.
# Verifies the SHA-256 of the archive against the release's checksums.txt.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

function Get-Setting {
    param ([string]$Name, [string]$Default)
    $value = [Environment]::GetEnvironmentVariable($Name)
    if ([string]::IsNullOrEmpty($value)) { return $Default }
    return $value
}

# An antivirus often has a new program open for a moment: try for up to three seconds.
function Move-Program {
    param ([string]$From, [string]$To)
    for ($try = 1; ; $try++) {
        try { Move-Item -LiteralPath $From -Destination $To -Force -ErrorAction Stop; return }
        catch [IO.IOException] { if ($try -ge 60) { throw } }
        Start-Sleep -Milliseconds 50
    }
}

$repo = Get-Setting 'HYPERCOOP_REPO' 'Helix128/hypercoop'
$version = Get-Setting 'HYPERCOOP_VERSION' 'latest'
$installDir = Get-Setting 'HYPERCOOP_INSTALL_DIR' (Join-Path $env:LOCALAPPDATA 'Programs\hypercoop')

if ($repo -notmatch '^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$' -or $repo -match '(^|/)\.{1,2}(/|$)') {
    throw 'HYPERCOOP_REPO must be in owner/repo format.'
}
if ($version -ne 'latest' -and $version -notmatch '^v[A-Za-z0-9._+-]*$') {
    throw 'Set HYPERCOOP_VERSION to a valid v* tag.'
}

if ([Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne [Runtime.InteropServices.Architecture]::X64) {
    throw 'Unsupported architecture. Windows releases are built for amd64 only.'
}
$archive = 'hypercoop_windows_amd64.zip'

if ($version -eq 'latest') {
    $prefix = "https://github.com/$repo/releases/latest/download"
} else {
    $prefix = "https://github.com/$repo/releases/download/$version"
}

[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

$tmp = Join-Path ([IO.Path]::GetTempPath()) "hypercoop-install-$([Guid]::NewGuid())"
New-Item -ItemType Directory -Path $tmp | Out-Null
try {
    Invoke-WebRequest -UseBasicParsing -Uri "$prefix/$archive" -OutFile (Join-Path $tmp $archive)
    Invoke-WebRequest -UseBasicParsing -Uri "$prefix/checksums.txt" -OutFile (Join-Path $tmp 'checksums.txt')

    $expected = $null
    foreach ($line in Get-Content -LiteralPath (Join-Path $tmp 'checksums.txt')) {
        $parts = $line -split '\s+', 2
        if ($parts.Count -lt 2) { continue }
        $name = $parts[1].Trim().TrimStart('*')
        if ($name.StartsWith('./')) { $name = $name.Substring(2) }
        if ($name -eq $archive) { $expected = $parts[0].ToLowerInvariant(); break }
    }
    if (-not $expected) { throw "$archive not found in checksums.txt" }
    $actual = (Get-FileHash -Algorithm SHA256 -LiteralPath (Join-Path $tmp $archive)).Hash.ToLowerInvariant()
    if ($actual -ne $expected) {
        throw "Checksum mismatch for $archive (expected $expected, got $actual)"
    }

    $extract = Join-Path $tmp 'extract'
    Expand-Archive -LiteralPath (Join-Path $tmp $archive) -DestinationPath $extract
    New-Item -ItemType Directory -Path $installDir -Force | Out-Null
    $target = Join-Path $installDir 'hypercoop.exe'
    if (Test-Path -LiteralPath $target) {
        # A running exe cannot be overwritten but can be renamed.
        $old = "$target.old"
        Remove-Item -LiteralPath $old -Force -ErrorAction SilentlyContinue
        Move-Program $target $old
    }
    Move-Program (Join-Path $extract 'hypercoop.exe') $target
}
finally {
    Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
}

Write-Output "Installed hypercoop in $installDir"
$hint = 'hypercoop setup --global --target all && hypercoop init --global --target all'
$opencodeHint = 'hypercoop setup --global --target opencode && hypercoop init --global --target opencode'
$opencodeNote = $null
if (-not [string]::IsNullOrEmpty([Environment]::GetEnvironmentVariable('HYPERCOOP_SKIP_SETUP'))) {
    $status = 'Agent setup was skipped.'
} else {
    # Register the MCP server and install rules/skills/agents for every project.
    & $target setup --global --target all
    if ($LASTEXITCODE -eq 0) { & $target init --global --target all }
    if ($LASTEXITCODE -eq 0) {
        $status = 'hypercoop is set up globally. Start your agent in any project.'
        # OpenCode is not part of `all`; set it up only when it is installed or configured.
        if ((Get-Command opencode -ErrorAction SilentlyContinue) -or (Test-Path -LiteralPath (Join-Path $HOME '.config\opencode') -PathType Container)) {
            & $target setup --global --target opencode
            if ($LASTEXITCODE -eq 0) { & $target init --global --target opencode }
            if ($LASTEXITCODE -eq 0) {
                $opencodeNote = 'OpenCode is set up globally.'
            } else {
                [Console]::Error.WriteLine("OpenCode setup did not finish. Review the messages above, then run: $opencodeHint")
                [Console]::Error.WriteLine('Add --force to init to replace files that differ from this release.')
                $opencodeNote = 'OpenCode setup is incomplete.'
            }
        } else {
            $opencodeNote = 'OpenCode setup skipped: OpenCode not detected.'
        }
    } else {
        [Console]::Error.WriteLine("Global setup did not finish. Review the messages above, then run: $hint")
        [Console]::Error.WriteLine('Add --force to init to replace files that differ from this release.')
        $status = 'Global setup is incomplete.'
    }
}
if ($opencodeNote) { Write-Output $opencodeNote }
if (($env:PATH -split ';') -contains $installDir) {
    Write-Output "Ready: $status"
} else {
    Write-Output "Add $installDir to PATH. $status"
}
