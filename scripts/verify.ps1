Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
# Check exit codes ourselves, including expected failures from validate --strict / doctor.
$PSNativeCommandUseErrorActionPreference = $false

function Invoke-Checked {
    param (
        [string]$Program,
        [string[]]$Arguments,
        [int]$ExpectedExitCode = 0
    )

    & $Program @Arguments
    if ($LASTEXITCODE -ne $ExpectedExitCode) {
        throw "$Program $Arguments returned $LASTEXITCODE. Expected $ExpectedExitCode."
    }
}

Push-Location -LiteralPath (Join-Path $PSScriptRoot '..')
try {
    Invoke-Checked cargo @('fmt', '--check')
    Invoke-Checked cargo @('clippy', '--all-targets', '--', '-D', 'warnings')
    Invoke-Checked cargo @('test', '--locked', '--no-fail-fast')
    Invoke-Checked cargo @('install', '--locked', '--path', '.')

    $hypercoop = (Get-Command hypercoop -CommandType Application -ErrorAction Stop).Source
    $smoke = Join-Path ([IO.Path]::GetTempPath()) "hypercoop-smoke-$([Guid]::NewGuid())"
    try {
        New-Item -ItemType Directory -Path $smoke | Out-Null
        Push-Location -LiteralPath $smoke
        try {
            Invoke-Checked git @('init')
            Invoke-Checked git @('config', 'user.name', 'Smoke Test')
            Invoke-Checked git @('config', 'user.email', 'smoke@example.com')
            Invoke-Checked $hypercoop @('init', '--target', 'all')
            Invoke-Checked $hypercoop @('status')
            Invoke-Checked $hypercoop @('setup', '--target', 'codex', '--dry-run')
            if (Test-Path -LiteralPath '.codex/config.toml') {
                throw 'Setup --dry-run wrote a file.'
            }
            $previousHome = [Environment]::GetEnvironmentVariable('HYPERCOOP_HOME')
            try {
                [Environment]::SetEnvironmentVariable('HYPERCOOP_HOME', (Join-Path $smoke 'home'))
                Invoke-Checked $hypercoop @('doctor') -ExpectedExitCode 1
            }
            finally {
                [Environment]::SetEnvironmentVariable('HYPERCOOP_HOME', $previousHome)
            }
            Invoke-Checked $hypercoop @('validate') -ExpectedExitCode 1

            @'
## Objective
Smoke test Hypercoop v0.2 parallel workflow.
## Scope
Two independent file tasks.
## Out of Scope
Network operations.
## User Stories
As a user, I want two tasks to run in parallel worktrees.
## Edge Cases
Not applicable: deterministic smoke test.
## Acceptance Criteria
- AC-001: File a.txt exists.
- AC-002: File b.txt exists.
'@ | Set-Content -LiteralPath 'docs/PRD.md' -Encoding utf8

            @'
## Stack
Plain text artifacts in Git.
## Directory Structure
src/
## Data Model
Not applicable: no structured state beyond files.
## API/CLI Contracts
Not applicable: smoke test.
'@ | Set-Content -LiteralPath 'docs/ARCHITECTURE.md' -Encoding utf8

            @'
## Tasks
- [ ] T001: Create a.txt | depends: - | accepts: AC-001 | files: src/a.txt
- [ ] T002: Create b.txt | depends: - | accepts: AC-002 | files: src/b.txt
'@ | Set-Content -LiteralPath 'docs/TASKS.md' -Encoding utf8

            Invoke-Checked git @('add', '.')
            Invoke-Checked git @('commit', '-m', 'initial contracts')

            Invoke-Checked $hypercoop @('validate') -ExpectedExitCode 0
            Invoke-Checked $hypercoop @('validate', '--strict') -ExpectedExitCode 1
            Invoke-Checked $hypercoop @('ready', '--json')

            $report = Invoke-Checked $hypercoop @('init', '--target', 'all')
            $report | Write-Output
            if (($report -join "`n") -notmatch 'created: 0 \| unchanged: [1-9]\d* \| updated: 0 \| preserved: 4\s*$') {
                throw 'The second initialization was not idempotent.'
            }
        }
        finally {
            Pop-Location
        }
    }
    finally {
        if (Test-Path -LiteralPath $smoke) {
            Remove-Item -LiteralPath $smoke -Recurse -Force
        }
    }
}
finally {
    Pop-Location
}
