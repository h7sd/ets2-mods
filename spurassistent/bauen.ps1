# Baut die DLL und legt sie mit der Einstellungsdatei in den Ordner "fertig".
# Mit -Testen laufen danach Einzeltests, Probelauf und Simulation (braucht das installierte Spiel, liest es nur).
param(
    [switch]$Testen,
    [int]$Fahrten = 500,
    [string]$Spiel = 'C:\Program Files (x86)\Steam\steamapps\common\Euro Truck Simulator 2',
    [string]$Ziel = (Join-Path $env:TEMP 'spurbau')
)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.Encoding]::UTF8
# Kurzer Ort zum Bauen, weil Windows bei langen Pfaden scheitert
$env:CARGO_TARGET_DIR = $Ziel
# Der Pfad deines Benutzerordners soll nicht in der DLL stehen
$env:RUSTFLAGS = "--remap-path-prefix=$PSScriptRoot=spurassistent --remap-path-prefix=$env:USERPROFILE=~"
$toml = Join-Path $PSScriptRoot 'Cargo.toml'

function Invoke-Schritt([scriptblock]$Befehl) {
    $ErrorActionPreference = 'Continue'
    & $Befehl
    if ($LASTEXITCODE -ne 0) { throw "Fehlgeschlagen: $Befehl" }
}

Invoke-Schritt { cargo build --release --manifest-path $toml }
$fertig = Join-Path $PSScriptRoot 'fertig'
New-Item -ItemType Directory -Force $fertig | Out-Null
Copy-Item (Join-Path $Ziel 'release\spurassistent.dll') $fertig -Force
Copy-Item (Join-Path $PSScriptRoot 'spurassistent.ini') $fertig -Force
Write-Host "Fertig: $fertig"

if ($Testen) {
    $ergebnisse = Join-Path $PSScriptRoot 'ergebnisse'
    New-Item -ItemType Directory -Force $ergebnisse | Out-Null
    Invoke-Schritt { cargo test --release --lib --manifest-path $toml }
    Invoke-Schritt {
        & "$Ziel\release\probelauf.exe" "$fertig\spurassistent.dll" $Spiel "$Ziel\probe" |
            ForEach-Object { Write-Host $_; $_ } | Set-Variable probe -Scope Script
    }
    [IO.File]::WriteAllLines((Join-Path $ergebnisse 'probelauf.txt'), [string[]]$script:probe)
    Invoke-Schritt { & "$Ziel\release\simulation.exe" $Spiel $ergebnisse $Fahrten }
}