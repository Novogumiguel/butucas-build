# The memory check shared by setup.ps1 and the panel (dot-sourced; the caller defines T). Today the game keeps about 19 GB of RAM in use
# and 21 GB committed (RAM plus the paging file); the goal is a 16 GB PC with no paging, and it is not reached (docs/findings.md,
# "claude/ram-32" and "claude/ram-title"). Change the numbers here when a cut lands.
$script:NeedRamGb = 20
$script:NeedCommitGb = 24
$script:GoalRamGb = 16
# @{ ok; text } for this PC: total RAM, RAM plus paging file, and the memory free now (free plus what Windows can take back at once).
function Get-MemoryCheck {
    $os = Get-CimInstance Win32_OperatingSystem
    $ramGb = [math]::Round($os.TotalVisibleMemorySize / 1MB, 1); $commitGb = [math]::Round($os.TotalVirtualMemorySize / 1MB, 1)
    $freeGb = $null
    try { $freeGb = [math]::Round((Get-CimInstance Win32_PerfFormattedData_PerfOS_Memory -ErrorAction Stop).AvailableMBytes / 1024, 1) } catch { }
    $need = $script:NeedRamGb; $needC = $script:NeedCommitGb; $goal = $script:GoalRamGb
    $now = if ($null -ne $freeGb) { T " Livre agora: $freeGb GB." " Free now: $freeGb GB." } else { '' }
    $head = T "Este PC tem $ramGb GB de RAM e $commitGb GB de RAM mais arquivo de paginacao." "This PC has $ramGb GB of RAM and $commitGb GB of RAM plus paging file."
    $why = T "Hoje o jogo usa cerca de $need GB de RAM e $needC GB de memoria virtual. A meta e rodar em $goal GB sem usar o disco como memoria, e ainda nao foi alcancada. Com menos memoria o Windows manda partes do jogo para o disco e ele trava." "Today the game uses about $need GB of RAM and $needC GB of virtual memory. The goal is to run on $goal GB without using the disk as memory, and it is not reached yet. With less memory Windows moves parts of the game to disk and it stutters."
    $fix = T ' Feche o navegador e outros programas e deixe o arquivo de paginacao em automatico.' ' Close the browser and other programs and leave the paging file on automatic.'
    if ($ramGb -lt $need -or $commitGb -lt $needC) { return @{ ok = $false; text = "$head $why$now$fix" } }
    if ($null -ne $freeGb -and $freeGb -lt $need) {
        $top = @(Get-Process | Where-Object { $_.ProcessName -notin 'victory', 'System', 'Idle', 'Memory Compression', 'Registry' } | Sort-Object WorkingSet64 -Descending | Select-Object -First 3 |
            ForEach-Object { $_.ProcessName + ' ' + [math]::Round($_.WorkingSet64 / 1GB, 1) + ' GB' }) -join ', '
        return @{ ok = $false; text = (T "Memoria livre agora: $freeGb GB de $ramGb GB; o jogo precisa de uns $need GB livres e, com menos, o Windows usa o disco como memoria e o jogo trava. Feche o navegador e outros programas. Maiores agora: $top." "Free memory now: $freeGb GB of $ramGb GB; the game needs about $need GB free and, with less, Windows pages to disk and the game stutters. Close the browser and other programs. Biggest now: $top.") }
    }
    @{ ok = $true; text = $head }
}
