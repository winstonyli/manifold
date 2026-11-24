# Check of lift.ps1's Log-Mark / Log-Since (from any directory): loads the two functions from lift.ps1 and reads a temp log.
$t = $null; $e = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile("$PWD\scripts\lift.ps1", [ref]$t, [ref]$e)
foreach ($fn in $ast.FindAll({ param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -in 'Log-Mark','Log-Since' }, $true)) { . ([scriptblock]::Create($fn.Extent.Text)) }
$f = Join-Path $env:TEMP 'logtail-check.log'; Remove-Item $f -EA 0
"missing: mark $(Log-Mark $f), lines $(@(Log-Since $f 0).Count)"
Set-Content -Encoding ascii $f "1 a`n2 b"
$m = Log-Mark $f; Add-Content -Encoding ascii $f "3 c`n4 d"
$s = @(Log-Since $f $m); "after mark: $($s -join '|') (want 3 c|4 d)"
$fs = [IO.File]::Open($f, 'Open', 'ReadWrite', 'ReadWrite'); try { "held open by a writer: $(@(Log-Since $f 0).Count) lines (want 4)" } finally { $fs.Dispose() }
"past end: $(@(Log-Since $f 1000).Count) (want 0)"
Remove-Item $f
