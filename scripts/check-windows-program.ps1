# Fails when the program needs a Visual C++ runtime file, which a clean Windows does not have.
param ([Parameter(Mandatory)] [string]$Program)
$ErrorActionPreference = 'Stop'
$text = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes((Convert-Path -LiteralPath $Program)))
$found = [regex]::Matches($text, '(?i)(vcruntime|msvcp|msvcr|concrt|vccorlib|vcomp)\d\w*\.dll') | ForEach-Object Value | Sort-Object -Unique
if ($found) { throw "$Program needs $($found -join ', ')." }
Write-Output "$Program needs no Visual C++ runtime."
