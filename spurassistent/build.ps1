# Builds the DLL and puts it into the folder "dist" together with the settings file.
# With -Test it then runs the unit tests, the test run and the simulation (needs the installed game, only reads it).
param(
    [switch]$Test,
    [int]$Trips = 500,
    [string]$Game = 'C:\Program Files (x86)\Steam\steamapps\common\Euro Truck Simulator 2',
    [string]$Target = (Join-Path $env:TEMP 'lanebuild')
)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.Encoding]::UTF8
# A short place to build in, because Windows fails with long paths
$env:CARGO_TARGET_DIR = $Target
# The path of your user folder should not end up in the DLL
$env:RUSTFLAGS = "--remap-path-prefix=$PSScriptRoot=spurassistent --remap-path-prefix=$env:USERPROFILE=~"
$toml = Join-Path $PSScriptRoot 'Cargo.toml'

function Invoke-Step([scriptblock]$Command) {
    $ErrorActionPreference = 'Continue'
    & $Command
    if ($LASTEXITCODE -ne 0) { throw "Failed: $Command" }
}

Invoke-Step { cargo build --release --manifest-path $toml }
$dist = Join-Path $PSScriptRoot 'dist'
New-Item -ItemType Directory -Force $dist | Out-Null
Copy-Item (Join-Path $Target 'release\spurassistent.dll') $dist -Force
Copy-Item (Join-Path $PSScriptRoot 'spurassistent.ini') $dist -Force
Write-Host "Done: $dist"

if ($Test) {
    $results = Join-Path $PSScriptRoot 'results'
    New-Item -ItemType Directory -Force $results | Out-Null
    Invoke-Step { cargo test --release --lib --manifest-path $toml }
    Invoke-Step {
        & "$Target\release\test_run.exe" "$dist\spurassistent.dll" $Game "$Target\work" |
            ForEach-Object { Write-Host $_; $_ } | Set-Variable run -Scope Script
    }
    [IO.File]::WriteAllLines((Join-Path $results 'test_run.txt'), [string[]]$script:run)
    Invoke-Step { & "$Target\release\simulation.exe" $Game $results $Trips }
}
