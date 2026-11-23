# g2: placement and region applied by the app (today's spike) against by the host (SpikePlace over the pipe), switched by
# a file, A B B A in one launch. Per block: 8 window moves timed as in Check-behave (lag = page minus title bar), then
# $Trials Ctrl+K opens timed to the first changed pixel at the popup's centre, as in Check-frame.
function Check-place {
    $hw = [K]::AtHwnd($pt)
    if ([K]::Title($hw) -ne 'manifold-webview2-host') { throw "place: the probe shows $([K]::At($pt)), not a lifted host" }
    $via = Join-Path $env:TEMP 'manifold-lift.viahost'; $llog = Join-Path $env:TEMP 'manifold-lift.log'
    Remove-Item $via -EA 0
    Wait-Until { [K]::Foreground($h) } 10 'app foreground'
    # Geometry for the drag (Check-behave): the marker's left edge on the probe row, the pane top on the probe column.
    $wr = [K]::Bounds($h)
    $row = [K]::Row($pt.Y, $wr.L, $pt.X); $i = $row.Count - 1
    while ($i -gt 0 -and $row[$i] -eq 0) { $i-- }
    $isMark = { param($p) $p -ne 0 -and ($p -band 0x00FF00) -eq 0 }
    if (-not (& $isMark $row[$i])) { throw "place: no marker left of the probe (pixel $('{0:X6}' -f $row[$i]))" }
    while ($i -gt 0 -and (& $isMark $row[$i - 1])) { $i-- }
    $L = $wr.L + $i
    $col = [K]::Col($pt.X, $wr.T, $pt.Y); $j = $col.Count - 1
    while ($j -gt 0 -and $col[$j - 1] -eq 0) { $j-- }
    $T = $wr.T + $j; $yBar = $T - 6; $dx = 40; $px0 = [math]::Max($L - 20, $wr.L + 10)
    "place: pane left $L top $T; bar row $yBar; step $dx px"
    # The popup's centre (Check-frame).
    $n0 = @(Get-Content $llog -EA 0).Count
    [K]::Chord([byte[]]@(0x11), [byte]0x4B)
    Wait-Until { @(Get-Content $llog -EA 0 | Select-Object -Skip $n0 | Where-Object { $_ -match 'holes [1-9]' }).Count -gt 0 } 5 'a hole after Ctrl+K'
    [void](Wait-Still { @(Get-Content $llog -EA 0).Count } 0.7 5 'holes settled')
    $x0 = -1e9; $y0 = -1e9; $x1 = 1e9; $y1 = 1e9
    foreach ($ln in @(Get-Content $llog | Select-Object -Skip $n0 | Where-Object { $_ -match 'holes 1 ok \d+ screen \[\[' })) {
        [void]($ln -match 'screen \[\[(-?\d+), (-?\d+), (-?\d+), (-?\d+)\]')
        $x0 = [math]::Max($x0, [int]$Matches[1]); $y0 = [math]::Max($y0, [int]$Matches[2]); $x1 = [math]::Min($x1, [int]$Matches[3]); $y1 = [math]::Min($y1, [int]$Matches[4])
    }
    if ($x1 -le $x0 -or $y1 -le $y0) { throw 'place: the logged holes do not overlap' }
    $c = New-Object K+POINT; $c.X = [int](($x0 + $x1) / 2); $c.Y = [int](($y0 + $y1) / 2)
    if ([K]::Pixel($c) -eq 0) { throw 'place: the popup centre is black while open' }
    [K]::Chord([byte[]]@(), [byte]0x1B)
    Wait-Until { [K]::Pixel($c) -eq 0 } 3 'popup closed'
    "popup centre $($c.X),$($c.Y)"
    $lag = @{ app = @(); host = @() }; $open = @{ app = @(); host = @() }; $miss = @{ app = 0; host = 0 }
    $sw = New-Object System.Diagnostics.Stopwatch
    try {
        foreach ($arm in 'app', 'host', 'host', 'app') {
            $n1 = @(Get-Content $llog -EA 0).Count
            $want = if ($arm -eq 'host') { 'via True' } else { 'via False' }
            if ($arm -eq 'host') { New-Item -ItemType File -Force $via | Out-Null } else { Remove-Item $via -EA 0 }
            $switched = Try-Until { @(Get-Content $llog -EA 0 | Select-Object -Skip $n1 | Where-Object { $_ -match $want }).Count -gt 0 } 3
            Wait-Until { [K]::Foreground($h) } 10 'app foreground'
            Wait-Until { [K]::AtHwnd($pt) -eq $hw } 5 "$arm lifted"
            [void](Wait-Still { [K]::Pixel($pt) } 0.3 3 'page still')
            $d = [K]::Drag($h, $yBar, $pt.Y, ($wr.L + 10), ($wr.R - $dx - 10), $px0, ($L + 59), $dx, 8)
            $lg = @(foreach ($k in 0..7) { $d[2][$k] - $d[1][$k] })
            $lag[$arm] += $lg
            foreach ($k in 1..$Trials) {
                Wait-Until { [K]::AtHwnd($pt) -eq $hw } 5 "$arm lifted"
                [void](Wait-Still { [K]::Pixel($c) } 0.2 3 'black before the key')
                $sw.Restart(); [K]::Chord([byte[]]@(0x11), [byte]0x4B)
                while ([K]::Pixel($c) -eq 0 -and $sw.ElapsedMilliseconds -lt 1000) { }
                $ms = $sw.Elapsed.TotalMilliseconds
                if ($ms -ge 1000) { $miss[$arm]++ } else { $open[$arm] += $ms }
                [K]::Chord([byte[]]@(), [byte]0x1B)
                Wait-Until { [K]::Pixel($c) -eq 0 } 3 'popup closed'
            }
            '  {0} block (switch logged {1}): drag lag {2}' -f $arm, $switched, (($lg | ForEach-Object { '{0:N1}' -f $_ }) -join ' ')
        }
    } finally { Remove-Item $via -EA 0 }
    "popup misses (none in 1 s): app $($miss.app), host $($miss.host)"
    @(Stats 'drag lag, app places' $lag.app; Stats 'drag lag, host places' $lag.host; Stats 'popup, app cuts' $open.app; Stats 'popup, host cuts' $open.host) | Format-Table | Out-String | Write-Output
    'per-trial popup app: ' + (($open.app | ForEach-Object { '{0:N1}' -f $_ }) -join ' ')
    'per-trial popup host: ' + (($open.host | ForEach-Object { '{0:N1}' -f $_ }) -join ' ')
    'via log lines: ' + (@(Get-Content $llog | Where-Object { $_ -match 'via (True|False)|via host' }) | Select-Object -Last 6 | ForEach-Object { $_ -replace '^.*?\} ', '' }) -join ' | '
}
# g3: who activates the host. The host logs WM_ACTIVATE, WM_SETFOCUS and friends (stacks on gaining) to
# %TEMP%\manifold-host-focus.log. One real page click with the app in the foreground, then, with another window in the
# foreground, three clicks posted to the app's queue: does the host take the foreground from that window?
function Check-steal {
    $hw = [K]::AtHwnd($pt)
    $flog = Join-Path $env:TEMP 'manifold-host-focus.log'
    $nm = { param($w) if ($w -eq $h) { 'app' } elseif ($w -eq $hw) { 'host' } elseif ($form -and $w -eq $form.Handle) { 'form' } else { "other($w '$([K]::Title($w))')" } }
    $fmt = { param($s) (($s -split ' ') | ForEach-Object { if ($_ -match '^(.*ms->)?(\d+)$') { $Matches[1] + (& $nm ([IntPtr][long]$Matches[2])) } else { $_ } }) -join ' ' }
    $form = $null
    $f0 = @(Get-Content $flog -EA 0).Count
    "steal: app $h, host $hw"
    Wait-Until { [K]::Foreground($h) } 10 'app foreground'
    Start-Sleep -Milliseconds 300
    $fa = @(Get-Content $flog -EA 0).Count
    [K]::Click($pt); $a = [K]::Watch(400)
    "  app in front, real page click: $(& $fmt $a)"
    'host log for that click:'
    Get-Content $flog -EA 0 | Select-Object -Skip $fa | ForEach-Object { "    $_" }
    Add-Type -AssemblyName System.Windows.Forms, System.Drawing
    $form = New-Object System.Windows.Forms.Form
    $form.FormBorderStyle = 'None'; $form.StartPosition = 'Manual'; $form.ShowInTaskbar = $false
    $form.BackColor = [System.Drawing.Color]::Magenta; $form.TopMost = $true; $wr = [K]::Bounds($h); [K]::NoTopmost($h)
    $form.Location = New-Object System.Drawing.Point($wr.L, $wr.T); $form.Size = New-Object System.Drawing.Size(240, 160)
    try {
        $form.Show(); [System.Windows.Forms.Application]::DoEvents()
        foreach ($k in 1..3) {
            Wait-Until { [System.Windows.Forms.Application]::DoEvents(); [K]::Foreground($form.Handle) } 10 'form foreground'
            Start-Sleep -Milliseconds 300
            $fb = @(Get-Content $flog -EA 0).Count
            [K]::PostClick($h, $pt); $b = [K]::Watch(800); [System.Windows.Forms.Application]::DoEvents()
            "  other window in front, posted click $k`: $(& $fmt $b)"
            Get-Content $flog -EA 0 | Select-Object -Skip $fb | ForEach-Object { "    $_" }
        }
    } finally { $form.Close(); $form.Dispose() }
    Wait-Until { [K]::Foreground($h) } 10 'app foreground after'
    "host log lines this check: $(@(Get-Content $flog -EA 0).Count - $f0)"
}
function Check-placesteal { Check-place; Check-steal }
