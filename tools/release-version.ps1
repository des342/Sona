# Выбирает следующий стабильный выпуск. Сеть и изменение файлов здесь не нужны.
[CmdletBinding()]
param(
    [string]$Requested,
    [string[]]$Published = @(),
    [string]$Manifest = (Join-Path $PSScriptRoot '..\Cargo.toml')
)
$ErrorActionPreference = 'Stop'
$pattern = '^v?(0|[1-9][0-9]{0,4})\.(0|[1-9][0-9]{0,4})\.(0|[1-9][0-9]{0,4})$'
$base = Select-String -LiteralPath $Manifest -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
if (-not $base) { throw 'Cargo.toml has no base version.' }
$initial = [version]$base.Matches[0].Groups[1].Value
$latest = $null
foreach ($tag in $Published) {
    if ($tag -cmatch $pattern) {
        $other = [version]$tag.TrimStart('v')
        if ($null -eq $latest -or $other -gt $latest) { $latest = $other }
    }
}
if ([string]::IsNullOrWhiteSpace($Requested)) {
    if ($null -eq $latest -or $initial -gt $latest) {
        $Requested = $initial.ToString(3)
    } else {
        $Requested = "$($latest.Major).$($latest.Minor).$($latest.Build + 1)"
    }
}
if ($Requested -cnotmatch $pattern) { throw 'Use a stable version such as 1.2.3.' }
$next = [version]$Requested.TrimStart('v')
if ($next.Major -gt 65535 -or $next.Minor -gt 65535 -or $next.Build -gt 65535) {
    throw 'Windows version components must not exceed 65535.'
}
if ($next -lt $initial) { throw "Minimum version: $initial." }
if ($null -ne $latest -and $next -le $latest) { throw "Choose a version newer than $latest." }
$next.ToString(3)
