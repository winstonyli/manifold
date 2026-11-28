# g2: window drag lag and popup open time of the production build, one build per launch (-Build main=<exe>,branch=<exe>,
# A B B A by -Order; no toggle file). Per launch: $Trials palette opens timed as in Check-frame, and two blocks of 8
# window moves timed with K.Drag (lag = page minus title bar). Placement is read from the app (EXPORTSTATE
# `native`) and the OS (GetWindowRect of `native.hwnd`).
function Check-place {
    $s = Get-State; $hw = Get-LiftedHost $s
    if (-not (Test-PageWindow $hw)) { throw "place: the probe shows $([K]::At($pt)), not $(if ($hw) { 'the lifted host' } else { 'the app' })" }
    Wait-Until { [K]::Foreground($h) } 10 'app foreground'
    if ($hw) {
        # The host sits on the pane: its rect is the app's client origin plus the lift's `origin_px`, at the lift's size.
        $o = [K]::ClientOrigin($h); $hr = [K]::Bounds($hw)
        $dx0 = $hr.L - ($o.X + [int]$s.native.origin_px[0]); $dy0 = $hr.T - ($o.Y + [int]$s.native.origin_px[1])
        "$name host $hw at $($hr.L),$($hr.T) ($($hr.R - $hr.L)x$($hr.B - $hr.T)); off the pane origin by $dx0,$dy0 px; ppp $($s.native.ppp)"
    } else { "${name}: not lifted (the page is the app's own quad)" }
    # Geometry for the drag: the marker's left edge on the probe row, the pane top on the probe column.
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
    $c = Get-PopupCentre
    "popup centre $($c.X),$($c.Y)"
    $lag = @(); $open = @(); $miss = 0
    $sw = New-Object System.Diagnostics.Stopwatch
    foreach ($block in 1..2) {
        Wait-Until { Test-PageWindow $hw } 5 'page window'
        [void](Wait-Still { [K]::Pixel($pt) } 0.3 3 'page still')
        $d = [K]::Drag($h, $yBar, $pt.Y, ($wr.L + 10), ($wr.R - $dx - 10), $px0, ($L + 59), $dx, 8)
        $lg = @(foreach ($k in 0..7) { $d[2][$k] - $d[1][$k] })
        $lag += $lg
        foreach ($k in 1..$Trials) {
            Wait-Until { Test-PageWindow $hw } 5 'page window'
            [void](Wait-Still { [K]::Pixel($c) } 0.2 3 'black before the key')
            $sw.Restart(); [K]::Chord([byte[]]@(0x11), [byte]0x4B)
            while ([K]::Pixel($c) -eq 0 -and $sw.ElapsedMilliseconds -lt 1000) { }
            $ms = $sw.Elapsed.TotalMilliseconds
            if ($ms -ge 1000) { $miss++ } else { $open += $ms }
            [K]::Chord([byte[]]@(), [byte]0x1B)
            Wait-Until { [K]::Pixel($c) -eq 0 } 3 'popup closed'
        }
        '  {0} block {1}: drag lag {2}' -f $name, $block, (($lg | ForEach-Object { '{0:N1}' -f $_ }) -join ' ')
    }
    "$name popup misses (none in 1 s): $miss"
    Add-Result 'drag lag' $lag; Add-Result 'popup' $open
    @(Stats "$name drag lag" $lag; Stats "$name popup" $open) | Format-Table | Out-String | Write-Output
    "per-trial popup ${name}: " + (($open | ForEach-Object { '{0:N1}' -f $_ }) -join ' ')
}
# g3: steals. The foreground is polled by this script (K.Watch, a busy poll of GetForegroundWindow), never read from a
# host log. Two real page clicks with the app in front, released at once and held 80 ms (the foreground changes are
# printed, not judged); then,
# with a topmost form of ours in front, three clicks posted to the app's queue: anything else taking the foreground
# in 800 ms is a steal. Emits $false per steal and a final $true when there is none.
function Check-steal {
    $s = Get-State; $hw = Get-LiftedHost $s
    $nm = { param($w) if ($w -eq $h) { 'app' } elseif ($hw -and $w -eq $hw) { 'host' } elseif ($form -and $w -eq $form.Handle) { 'form' } else { "other($w '$([K]::Title($w))')" } }
    $fmt = { param($t) (($t -split ' ') | ForEach-Object { if ($_ -match '^(.*ms->)?(\d+)$') { $Matches[1] + (& $nm ([IntPtr][long]$Matches[2])) } else { $_ } }) -join ' ' }
    $form = $null
    "steal: $name app $h, host $hw"
    Wait-Until { [K]::Foreground($h) } 10 'app foreground'
    Start-Sleep -Milliseconds 300
    # Two real page clicks, timed from the press: one released at once (a script's click), one held 80 ms (a person's).
    # Before t1 a click edge read as a chord's started the 250 ms hold, whose round trip showed as two more changes
    # (runs chord5); with the hold gone a click settles in two.
    foreach ($hold in 0, 80) {
        Wait-Until { [K]::Foreground($h) } 10 'app foreground'
        Start-Sleep -Milliseconds 300
        $a = [K]::ClickWatch($pt, $hold, 600)
        "  real page click held $hold ms: $(& $fmt $a)"
        Start-Sleep -Milliseconds 300
        [void][K]::Foreground($h)
    }
    Add-Type -AssemblyName System.Windows.Forms, System.Drawing
    $form = New-Object System.Windows.Forms.Form
    $form.FormBorderStyle = 'None'; $form.StartPosition = 'Manual'; $form.ShowInTaskbar = $false
    $form.BackColor = [System.Drawing.Color]::Magenta; $form.TopMost = $true; $wr = [K]::Bounds($h); [K]::NoTopmost($h)
    $form.Location = New-Object System.Drawing.Point($wr.L, $wr.T); $form.Size = New-Object System.Drawing.Size(240, 160)
    $steals = 0
    try {
        $form.Show(); [System.Windows.Forms.Application]::DoEvents()
        foreach ($k in 1..3) {
            Wait-Until { [System.Windows.Forms.Application]::DoEvents(); [K]::Foreground($form.Handle) } 10 'form foreground'
            Start-Sleep -Milliseconds 300
            [K]::PostClick($h, $pt); $b = [K]::Watch(800); [System.Windows.Forms.Application]::DoEvents()
            $held = ($b -eq "$($form.Handle)")
            if (-not $held) { $steals++; $false }
            "  other window in front, posted click $k`: $(& $fmt $b)$(if (-not $held) { '  <== STEAL' })"
        }
    } finally { $form.Close(); $form.Dispose() }
    Wait-Until { [K]::Foreground($h) } 10 'app foreground after'
    if ($steals -eq 0) { $true }
}
function Check-placesteal { Check-place; Check-steal }
