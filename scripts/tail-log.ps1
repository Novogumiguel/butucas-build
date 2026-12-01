# Shows a log in its own window while the layer writes it, so a start whose
# output goes to a file (diag, preload, a named log file) still shows what it
# is doing. Started by Play-VIctory.cmd; VICTORY_LOG_WINDOW=0 leaves it out.
#
# The window follows one process: the first victory started after it (the
# preload or the game this start runs) and closes a few seconds after that
# process ends. Following any process of the name kept a preload's window
# open through the game after it, and the windows of several starts piled up.
param([Parameter(Mandatory)][string]$Path, [string]$Name = 'victory')
$Host.UI.RawUI.WindowTitle = "VIctory log: $Path"
$since = (Get-Date).AddSeconds(-2)
$pos = 0L
$mine = $null
$gone = 0
while ($true) {
    if (Test-Path -LiteralPath $Path) {
        try {
            $fs = [System.IO.File]::Open($Path, 'Open', 'Read', 'ReadWrite,Delete')
            try {
                # the run's redirection truncates the file it starts with
                if ($fs.Length -lt $pos) { $pos = 0 }
                if ($fs.Length -gt $pos) {
                    $fs.Position = $pos
                    $buf = New-Object byte[] ([Math]::Min(1MB, $fs.Length - $pos))
                    $n = $fs.Read($buf, 0, $buf.Length)
                    $pos += $n
                    [Console]::Out.Write([System.Text.Encoding]::UTF8.GetString($buf, 0, $n))
                    continue
                }
            } finally { $fs.Dispose() }
        } catch { }
    }
    if ($null -eq $mine) {
        $mine = Get-Process -Name $Name -ErrorAction SilentlyContinue |
            Where-Object { try { $_.StartTime -ge $since } catch { $false } } |
            Sort-Object StartTime | Select-Object -First 1
        if ($null -eq $mine -and ((Get-Date) - $since).TotalSeconds -gt 120) { break }
    } elseif ($mine.HasExited) {
        $gone++
        if ($gone -ge 12) { break }
    }
    Start-Sleep -Milliseconds 250
}
