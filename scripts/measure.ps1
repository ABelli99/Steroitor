# Misura i budget di ROADMAP.md sulla build release: RAM privata (WorkingSetPrivate dell'albero dei processi) e tempo
# fino alla finestra, con un file aperto e, con -Folder, con una cartella. La sessione dell'utente viene messa da parte
# e ripristinata: ogni misura parte senza progetti né tab.
# Uso: powershell -File scripts/measure.ps1 [-Exe percorso\steroitor.exe] [-Folder C:\repo] [-Runs 3] [-Settle 4]
param([string]$Exe = "", [string]$Folder = "", [int]$Runs = 3, [int]$Settle = 4)

$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot -Parent
if (-not $Exe) { $Exe = Join-Path $root "native\target\installer-build\release\steroitor.exe" }
if (-not (Test-Path $Exe)) { throw "Eseguibile non trovato: $Exe (compila con native\installer\build.ps1)" }
$file = Join-Path $root "README.md"
$session = "$env:APPDATA\it.overzoom.steroitor\native\session.json"
$backup = "$session.measure-bak"
if (Test-Path $session) { Copy-Item $session $backup -Force }

function Get-ProcessTree([int]$rootId) {
    $all = Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId
    $ids = @($rootId); $frontier = @($rootId)
    while ($frontier.Count) {
        $children = @($all | Where-Object { $frontier -contains $_.ParentProcessId } | ForEach-Object { [int]$_.ProcessId })
        $ids += $children; $frontier = $children
    }
    $ids
}

try {
    foreach ($run in 1..$Runs) {
        New-Item -ItemType Directory -Force (Split-Path $session) | Out-Null
        [IO.File]::WriteAllText($session, '{}', (New-Object Text.UTF8Encoding $false))
        $arguments = @('--new-instance')
        if ($Folder) { $arguments += "`"$Folder`"" }
        $arguments += "`"$file`""
        $watch = [Diagnostics.Stopwatch]::StartNew()
        $process = Start-Process $Exe -ArgumentList $arguments -PassThru
        while ($process.MainWindowHandle -eq 0 -and $watch.ElapsedMilliseconds -lt 10000) { Start-Sleep -Milliseconds 20; $process.Refresh() }
        $window = $watch.ElapsedMilliseconds
        Start-Sleep -Seconds $Settle
        $ids = Get-ProcessTree $process.Id
        $bytes = (Get-CimInstance Win32_PerfFormattedData_PerfProc_Process | Where-Object { $ids -contains [int]$_.IDProcess } | Measure-Object WorkingSetPrivate -Sum).Sum
        [pscustomobject]@{ Prova = $run; 'RAM privata (MB)' = [math]::Round($bytes / 1MB, 1); 'Finestra (ms)' = $window }
        $ids | ForEach-Object { Stop-Process -Id $_ -Force -ErrorAction SilentlyContinue }
        Start-Sleep -Seconds 1
    }
} finally {
    if (Test-Path $backup) { Move-Item $backup $session -Force } else { Remove-Item $session -ErrorAction SilentlyContinue }
}
