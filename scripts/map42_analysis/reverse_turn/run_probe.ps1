# 使い方: run_probe.ps1 -Out <dir> -Turns 12,11 -Seeds 1..12 -Label sk -Env @{OPENWARS_V4_SURE_KILL='1'}
param(
    [string]$Out,
    [int[]]$Turns,
    [int[]]$Seeds,
    [string]$Label,
    [hashtable]$Env = @{},
    [switch]$Trace
)
$root = 'd:\kakizaki\My_Documents\Program\openmahjong\openwars'
Set-Location $root
$s = (Resolve-Path '.tmp/annihilation').Path
New-Item -ItemType Directory -Force $Out | Out-Null
$env:PROBE_LOG = Join-Path $s 'human-branch/p2start.json'
$env:PROBE_WARMUP = '0'
$env:OPENWARS_V4_CAPTURE_COMPLETION_FIRST = '1'; $env:OPENWARS_UNIFIED_PRODUCTION = '1'
$env:OPENWARS_V4_FORCE_LINE_HOLD = '1'; $env:OPENWARS_PRODUCTION_BLOCK_TRIAL = '1'
$env:OPENWARS_V4_HOLD_HOME_CAPTURES_ONLY = '1'; $env:OPENWARS_V4_CAPTURE_NEAREST_FRONT_FIRST = '1'
$env:OPENWARS_V4_KEY_TERRAIN_PLAN = '1'
$env:OPENWARS_FORCED_PURCHASES = Join-Path $s 'purchases.json'
$env:OPENWARS_FORCED_PLAYER = '2'
foreach ($k in 'OPENWARS_TRACE_FOLLOW_UP','OPENWARS_TRACE_SOFTENING','OPENWARS_TRACE_SURE_KILL','OPENWARS_V4_FOLLOW_UP_ORDER','OPENWARS_V4_SURE_KILL') {
    Remove-Item "Env:$k" -ErrorAction SilentlyContinue
}
foreach ($k in $Env.Keys) { Set-Item "Env:$k" $Env[$k] }
if ($Trace) { $env:OPENWARS_TRACE_SURE_KILL = '1'; $env:OPENWARS_TRACE_SOFTENING = '1' }
foreach ($t in $Turns) { foreach ($seed in $Seeds) {
    $env:PROBE_TURN = "$t"; $env:PROBE_SEED = "$seed"
    $lines = cargo test --offline --release -p engine --test v4_turn_probe -- --ignored --nocapture --exact v4_turn_probe 2>&1 | ForEach-Object { "$_" }
    $lines | Where-Object { $_ -like 'PROBE *' } | Set-Content (Join-Path $Out "t$t-s$seed-$Label.txt")
    if ($Trace) { $lines | Where-Object { $_ -like 'TRACE_*' } | Set-Content (Join-Path $Out "t$t-s$seed-$Label-trace.txt") }
}}
