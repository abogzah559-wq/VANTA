# CPU of the app over time after it starts (#663): tells AMD's start-up burst
# (#515: a driver thread takes a whole core for ~30–120 s after a process
# starts rendering) from a steady cost. A 20 s window right after start only
# ever measures the burst.
#
#   pwsh -File tools\measure-startup-cpu.ps1 -Exe "$env:ProgramFiles\3zT Rig\3zt-rig.exe"
#   pwsh -File tools\measure-startup-cpu.ps1 -Exe .\target\release\3zt-rig.exe -Layer normal
#   pwsh -File tools\measure-startup-cpu.ps1 -Exe .\target\release\3zt-rig.exe -Floating -At 15,60,120
#
# Stops every running 3zt-rig.exe / 3zt-rig-wallpaper.exe first (the
# installed app included), sets the window layer (default: the desktop
# wallpaper), floating panels and no overlay, starts -Exe, and prints the CPU
# of 3zt-rig and 3zt-rig-wallpaper (% of one core) over a 20 s window
# starting at each of -At seconds after start. Then stops them and puts your
# settings back; a copy stays next to them (.measure-backup-<pid>) if that
# fails. A window the PC slept in is reported as invalid and ends the run.
# See tools/README.md.
param(
    [Parameter(Mandatory)][string]$Exe,
    [string]$Layer = 'wallpaper',
    [switch]$Floating,
    # Strings: `pwsh -File` passes `-At 15,60` as one string "15,60".
    [string[]]$At = @('15', '60', '120', '180', '240'),
    [int]$Window = 20
)
$times = @($At -split ',' | ForEach-Object { [int]$_ })

$settingsPath = Join-Path $env:APPDATA 'com.3zt.rig\3zt-rig-settings.json'
$orig = [IO.File]::ReadAllBytes($settingsPath)
# One backup per run: another run's clean-up must not delete this one's.
$backup = "$settingsPath.measure-backup-$PID"
[IO.File]::WriteAllBytes($backup, $orig)

function Stop-TztRig {
    Get-Process 3zt-rig, 3zt-rig-wallpaper -ErrorAction SilentlyContinue |
        ForEach-Object { Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue }
}

try {
    Stop-TztRig
    Start-Sleep 2
    $s = [Text.Encoding]::UTF8.GetString($orig) | ConvertFrom-Json
    $s | Add-Member windowLayer $Layer -Force
    $s | Add-Member floatingMode ([bool]$Floating) -Force
    $s | Add-Member overlayEnabled $false -Force
    [IO.File]::WriteAllText($settingsPath, ($s | ConvertTo-Json -Depth 20))

    "$Exe — layer $Layer, floating $([bool]$Floating)"
    $start = Get-Date
    Start-Process $Exe | Out-Null
    foreach ($t in $times) {
        $wait = $t - ((Get-Date) - $start).TotalSeconds
        if ($wait -gt 0) { Start-Sleep -Seconds $wait }
        $procs = @(Get-Process 3zt-rig, 3zt-rig-wallpaper -ErrorAction SilentlyContinue)
        $t0 = @{}
        $procs | ForEach-Object { $t0[$_.Id] = $_.TotalProcessorTime }
        $w0 = Get-Date
        Start-Sleep -Seconds $Window
        # The PC slept (or the script stalled) inside the window: the CPU time
        # no longer covers it, and every later window is off too.
        $took = ((Get-Date) - $w0).TotalSeconds
        if ($took -gt $Window + 5) {
            '{0,4}-{1,-4}s: invalid — the window took {2:N0} s (the PC slept?); stopping' -f $t, ($t + $Window), $took
            break
        }
        $cpu = $procs | ForEach-Object {
            $_.Refresh()
            if ($_.HasExited) { "$($_.ProcessName) exited" } else {
                '{0} {1:N1} %' -f $_.ProcessName, (($_.TotalProcessorTime - $t0[$_.Id]).TotalMilliseconds / ($Window * 10))
            }
        }
        '{0,4}-{1,-4}s: {2}' -f $t, ($t + $Window), ($cpu -join ', ')
    }
} finally {
    Stop-TztRig
    [IO.File]::WriteAllBytes($settingsPath, $orig)
    if ((Get-FileHash $settingsPath).Hash -eq (Get-FileHash $backup).Hash) {
        Remove-Item $backup
    } else {
        Write-Warning "Settings not restored — copy $backup back to $settingsPath"
    }
}
