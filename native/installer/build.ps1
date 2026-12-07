# Build release e installer NSIS in native\target\release\steroitor_v<versione>.
# NSIS: installato (winget install NSIS.NSIS), nel PATH o la copia scaricata a suo tempo dalla build Tauri della 1.x.
$ErrorActionPreference = 'Stop'
$native = Split-Path $PSScriptRoot
$version = (Select-String -Path "$native\Cargo.toml" -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
$makensis = @("${env:ProgramFiles(x86)}\NSIS\makensis.exe", "$env:ProgramFiles\NSIS\makensis.exe", "$env:LOCALAPPDATA\tauri\NSIS\makensis.exe", (Get-Command makensis -ErrorAction SilentlyContinue).Source) | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
if (-not $makensis) { throw 'makensis non trovato: installa NSIS (winget install NSIS.NSIS)' }

# Cartella di build separata: target\release\steroitor.exe è spesso bloccato da un'istanza aperta.
$env:CARGO_TARGET_DIR = "$native\target\installer-build"
cargo build --release --manifest-path "$native\Cargo.toml"
if ($LASTEXITCODE) { throw 'cargo build fallita' }

$out = "$native\target\release\steroitor_v$version"
New-Item -ItemType Directory -Force $out | Out-Null
Copy-Item "$env:CARGO_TARGET_DIR\release\steroitor.exe" $out
& $makensis /V2 "/DVERSION=$version" "/DEXE=$out\steroitor.exe" "/DOUT=$out\Steroitor_${version}_x64-setup.exe" "$PSScriptRoot\steroitor.nsi"
if ($LASTEXITCODE) { throw 'makensis fallito' }
Get-ChildItem $out
