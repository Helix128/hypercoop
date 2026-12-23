# Fails when a copy of the program cannot replace itself with a published release while it runs.
param ([Parameter(Mandatory)] [string]$Program, [string]$Release = 'v2.0.1')
$ErrorActionPreference = 'Stop'
$dir = Join-Path ([IO.Path]::GetTempPath()) "hypercoop-update-$([Guid]::NewGuid())"
New-Item -ItemType Directory -Path $dir | Out-Null
try {
    $copy = Join-Path $dir 'hypercoop.exe'
    Copy-Item -LiteralPath $Program -Destination $copy
    $before = & $copy --version

    & $copy update --version v0.0.0
    if ($LASTEXITCODE -eq 0) { throw 'The update to a release that does not exist reported success.' }
    $kept = & $copy --version
    if ($kept -ne $before) { throw "A failed update left '$kept' in place of '$before'." }

    & $copy update --version $Release
    if ($LASTEXITCODE -ne 0) { throw "The update to $Release failed." }
    $after = & $copy --version
    if ($after -ne "hypercoop $($Release.TrimStart('v'))") { throw "The update to $Release left '$after'." }
}
finally {
    Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue
}
Write-Output "Updated from '$before' to '$after' in PowerShell $($PSVersionTable.PSVersion)."
