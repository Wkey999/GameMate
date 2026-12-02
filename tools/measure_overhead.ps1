# GameMate read-only game overhead benchmark sampler.
#
# Safety & performance boundary (aligned with AGENTS.md):
#   - Pure read-only process sampling via Get-Process; normal user rights suffice.
#   - No DLL injection, no render hooks, no save-file access, no game memory reads.
#   - Modes:
#       1) Sampling:  .\measure_overhead.ps1 -Scenario <s> -Workload <w> -DurationSec <n> -IntervalMs <n> -OutDir <dir>
#       2) Summary:   .\measure_overhead.ps1 -CompareDir <dir>
#
# CPU% is computed from the delta of TotalProcessorTime between two consecutive
# samples divided by (elapsed seconds * logical core count), which is far more
# accurate than the instantaneous Get-Process CPU percentage.

[CmdletBinding()]
param(
    [ValidateSet('game-only', 'game-with-mod', 'game-with-mod-and-GameMate')]
    [string]$Scenario = 'game-with-mod-and-GameMate',

    [ValidateSet('idle', 'active')]
    [string]$Workload = 'idle',

    [ValidateRange(1, [int]::MaxValue)]
    [int]$DurationSec = 30,

    [ValidateRange(100, [int]::MaxValue)]
    [int]$IntervalMs = 1000,

    [string]$GameProcess = 'eldenring',

    [string]$OutDir = (Join-Path $env:TEMP 'gamemate-bench'),

    # When set, the script switches to summary/compare mode over sampled JSON files.
    [string]$CompareDir = ''
)

Set-StrictMode -Version 3.0
$ErrorActionPreference = 'Stop'

$SuiteCpuLimitPct = 3.0
$SuiteProcessNames = @('GameMate', 'sensevoice-worker')

function ConvertTo-SortedSampleValues {
    param([System.Collections.Generic.List[double]]$Values)
    $arr = [double[]]$Values.ToArray()
    [array]::Sort($arr)
    return ,$arr
}

function Get-Percentile {
    param([double[]]$Sorted, [double]$Percentile)
    if ($Sorted.Count -eq 0) { return $null }
    $idx = [Math]::Ceiling($Sorted.Count * $Percentile) - 1
    if ($idx -lt 0) { $idx = 0 }
    if ($idx -ge $Sorted.Count) { $idx = $Sorted.Count - 1 }
    return [Math]::Round($Sorted[$idx], 3)
}

function Get-ValueStats {
    param(
        [System.Collections.Generic.List[double]]$Cpu,
        [System.Collections.Generic.List[double]]$WsMb,
        [System.Collections.Generic.List[double]]$PmMb
    )
    $sortedCpu = ConvertTo-SortedSampleValues $Cpu
    $avg = { param($list) if ($list.Count -gt 0) { [Math]::Round(($list | Measure-Object -Average).Average, 3) } else { $null } }
    return [ordered]@{
        samples          = $Cpu.Count
        avg_cpu_pct      = & $avg $Cpu
        p95_cpu_pct      = Get-Percentile $sortedCpu 0.95
        max_cpu_pct      = if ($Cpu.Count -gt 0) { [Math]::Round(($Cpu | Measure-Object -Maximum).Maximum, 3) } else { $null }
        avg_ws_mb        = & $avg $WsMb
        max_ws_mb        = if ($WsMb.Count -gt 0) { [Math]::Round(($WsMb | Measure-Object -Maximum).Maximum, 3) } else { $null }
        avg_private_mb   = & $avg $PmMb
    }
}

function Read-ProcessTotals {
    # Returns $null when the process is not running; otherwise summed totals.
    param([string]$Name)
    $procs = Get-Process -Name $Name -ErrorAction SilentlyContinue
    if (-not $procs -or @($procs).Count -eq 0) { return $null }
    $cpu = 0.0
    $ws = 0.0
    $pm = 0.0
    $hc = 0
    foreach ($p in @($procs)) {
        try { $cpu += $p.TotalProcessorTime.TotalSeconds } catch { }
        $ws += [double]$p.WorkingSet64
        $pm += [double]$p.PrivateMemorySize64
        $hc += $p.HandleCount
    }
    return [pscustomobject]@{
        CpuSeconds = $cpu
        WorkingSetBytes = $ws
        PrivateBytes = $pm
        Handles = $hc
    }
}

if (-not [string]::IsNullOrWhiteSpace($CompareDir)) {
    # ------------------------------------------------------------------ summary
    if (-not (Test-Path -LiteralPath $CompareDir)) {
        Write-Error "CompareDir not found: $CompareDir"
        exit 1
    }
    $jsonFiles = Get-ChildItem -LiteralPath $CompareDir -Filter '*.json' -File -ErrorAction SilentlyContinue | Sort-Object Name
    if (-not $jsonFiles -or @($jsonFiles).Count -eq 0) {
        Write-Error "No sampled *.json files found under: $CompareDir"
        exit 1
    }

    $rows = @()
    foreach ($file in $jsonFiles) {
        try {
            $doc = Get-Content -LiteralPath $file.FullName -Raw -Encoding UTF8 | ConvertFrom-Json
        } catch {
            Write-Warning "Skip unreadable sample file: $($file.Name)"
            continue
        }
        $suite = $doc.suite.gamemate_suite
        $game = $doc.processes.$GameProcess
        $rows += [pscustomobject]@{
            Scenario = $doc.meta.scenario
            Workload = $doc.meta.workload
            Samples = $suite.samples
            SuiteAvgCpuPct = $suite.avg_cpu_pct
            SuiteP95CpuPct = $suite.p95_cpu_pct
            SuiteMaxCpuPct = $suite.max_cpu_pct
            SuiteAvgWsMb = $suite.avg_ws_mb
            GameMaxWsMb = if ($game) { $game.max_ws_mb } else { $null }
            Verdict = $doc.thresholds.verdict
        }
    }

    $groups = $rows | Group-Object -Property Scenario, Workload
    $lines = @()
    $lines += '# GameMate 本地开销采样对比（Scenario x Workload）'
    $lines += ''
    $lines += '| Scenario | Workload | Samples | Suite Avg CPU% | Suite P95 CPU% | Suite Max CPU% | Suite Avg WS(MB) | Game Max WS(MB) | 判定 |'
    $lines += '| --- | --- | --- | --- | --- | --- | --- | --- | --- |'
    foreach ($g in $groups) {
        # Average multiple runs of the same scenario+workload combination.
        $cpuVals = @($g.Group | ForEach-Object { $_.SuiteAvgCpuPct } | Where-Object { $null -ne $_ })
        $p95Vals = @($g.Group | ForEach-Object { $_.SuiteP95CpuPct } | Where-Object { $null -ne $_ })
        $maxVals = @($g.Group | ForEach-Object { $_.SuiteMaxCpuPct } | Where-Object { $null -ne $_ })
        $wsVals = @($g.Group | ForEach-Object { $_.SuiteAvgWsMb } | Where-Object { $null -ne $_ })
        $gameWsVals = @($g.Group | ForEach-Object { $_.GameMaxWsMb } | Where-Object { $null -ne $_ })
        $sampleTotal = ($g.Group | Measure-Object -Property Samples -Sum).Sum
        $verdicts = @($g.Group | ForEach-Object { $_.Verdict }) -join '/'
        $avgOf = { param($vals) if ($vals.Count -gt 0) { [Math]::Round(($vals | Measure-Object -Average).Average, 3) } else { 'n/a' } }
        $maxOf = { param($vals) if ($vals.Count -gt 0) { [Math]::Round(($vals | Measure-Object -Maximum).Maximum, 3) } else { 'n/a' } }
        $lines += ('| {0} | {1} | {2} | {3} | {4} | {5} | {6} | {7} | {8} |' -f `
            $g.Group[0].Scenario, $g.Group[0].Workload, $sampleTotal,
            (& $avgOf $cpuVals), (& $avgOf $p95Vals), (& $maxOf $maxVals),
            (& $avgOf $wsVals), (& $maxOf $gameWsVals), $verdicts)
    }
    $lines += ''
    $lines += ('判定门槛：GameMate 套件伴随平均 CPU <= {0}% 为 PASS；VRAM 为只读采样 N/A；FPS 与卡顿需实机对照记录。' -f $SuiteCpuLimitPct)
    $summary = $lines -join [Environment]::NewLine
    Write-Output $summary
    $summaryPath = Join-Path $CompareDir 'comparison-summary.md'
    $summary | Out-File -LiteralPath $summaryPath -Encoding utf8
    Write-Output ("comparison-summary written: {0}" -f $summaryPath)
    exit 0
}

# ---------------------------------------------------------------------- sample
if ($DurationSec -lt 1) { $DurationSec = 1 }
if ($IntervalMs -lt 100) { $IntervalMs = 100 }

if (-not (Test-Path -LiteralPath $OutDir)) {
    New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
}

$coreCount = [Environment]::ProcessorCount
$allNames = @($SuiteProcessNames) + @($GameProcess) | Select-Object -Unique

# state per process name: previous totals + timestamp (for CPU% delta)
$prevState = @{}
foreach ($name in $allNames) {
    $prevState[$name] = $null
}

$samples = @{}
foreach ($name in $allNames) {
    $samples[$name] = @{
        Cpu = [System.Collections.Generic.List[double]]::new()
        WsMb = [System.Collections.Generic.List[double]]::new()
        PmMb = [System.Collections.Generic.List[double]]::new()
        Ticks = 0
        MissingTicks = 0
    }
}
$suiteCpu = [System.Collections.Generic.List[double]]::new()
$suiteWsMb = [System.Collections.Generic.List[double]]::new()
$suitePmMb = [System.Collections.Generic.List[double]]::new()

Write-Output ("Sampling scenario={0} workload={1} for {2}s every {3}ms (cores={4}) ..." -f $Scenario, $Workload, $DurationSec, $IntervalMs, $coreCount)
$deadline = (Get-Date).AddSeconds($DurationSec)

while ((Get-Date) -lt $deadline) {
    $tickStart = Get-Date
    $suiteDelta = 0.0
    $suiteHasDelta = $false
    $suiteWs = 0.0
    $suitePm = 0.0
    $suiteFound = $false

    foreach ($name in $allNames) {
        $totals = Read-ProcessTotals -Name $name
        $prev = $prevState[$name]
        $isSuite = $SuiteProcessNames -contains $name

        if ($null -eq $totals) {
            $samples[$name].MissingTicks++
            if ($isSuite) { $suiteFound = $suiteFound -or ($null -ne $prev) }
            $prevState[$name] = $null
            continue
        }

        $wsMb = [Math]::Round($totals.WorkingSetBytes / 1MB, 3)
        $pmMb = [Math]::Round($totals.PrivateBytes / 1MB, 3)
        if ($isSuite) {
            $suiteWs += $wsMb
            $suitePm += $pmMb
            $suiteFound = $true
        }

        if ($null -ne $prev) {
            $elapsedSec = ($tickStart - $prev.Time).TotalSeconds
            if ($elapsedSec -gt 0) {
                $cpuPct = ($totals.CpuSeconds - $prev.CpuSeconds) / ($elapsedSec * $coreCount) * 100.0
                if ($cpuPct -lt 0) { $cpuPct = 0.0 }
                if ($cpuPct -gt 100 * $coreCount) { $cpuPct = 100 * $coreCount }
                $cpuPct = [Math]::Round($cpuPct, 3)
                $samples[$name].Cpu.Add($cpuPct) | Out-Null
                $samples[$name].WsMb.Add($wsMb) | Out-Null
                $samples[$name].PmMb.Add($pmMb) | Out-Null
                $samples[$name].Ticks++
                if ($isSuite) {
                    $suiteDelta += ($totals.CpuSeconds - $prev.CpuSeconds)
                    $suiteHasDelta = $true
                }
            }
        }
        $prevState[$name] = [pscustomobject]@{ CpuSeconds = $totals.CpuSeconds; Time = $tickStart }
    }

    if ($suiteHasDelta) {
        $elapsedTotal = 0.0
        $counted = 0
        foreach ($name in $SuiteProcessNames) {
            if ($null -ne $prevState[$name]) {
                $elapsedTotal += ((Get-Date) - $prevState[$name].Time).TotalSeconds
                $counted++
            }
        }
        if ($counted -gt 0 -and $elapsedTotal -gt 0) {
            $suitePct = $suiteDelta / (($elapsedTotal / $counted) * $coreCount) * 100.0
            if ($suitePct -lt 0) { $suitePct = 0.0 }
            $suiteCpu.Add([Math]::Round($suitePct, 3)) | Out-Null
            $suiteWsMb.Add([Math]::Round($suiteWs, 3)) | Out-Null
            $suitePmMb.Add([Math]::Round($suitePm, 3)) | Out-Null
        }
    }

    $sleepMs = $IntervalMs - [int]((Get-Date) - $tickStart).TotalMilliseconds
    if ($sleepMs -gt 0) { Start-Sleep -Milliseconds $sleepMs }
}

# ------------------------------------------------------------- report & output
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$processStats = [ordered]@{}
foreach ($name in $allNames) {
    $s = $samples[$name]
    if ($s.Cpu.Count -gt 0) {
        $stats = Get-ValueStats $s.Cpu $s.WsMb $s.PmMb
        $stats.status = 'ok'
        $processStats[$name] = $stats
    } else {
        $processStats[$name] = [ordered]@{
            samples = 0
            avg_cpu_pct = $null
            p95_cpu_pct = $null
            max_cpu_pct = $null
            avg_ws_mb = $null
            max_ws_mb = $null
            avg_private_mb = $null
            status = 'not_running'
        }
    }
}

$suiteStats = if ($suiteCpu.Count -gt 0) { Get-ValueStats $suiteCpu $suiteWsMb $suitePmMb } else {
    [ordered]@{
        samples = 0
        avg_cpu_pct = $null
        p95_cpu_pct = $null
        max_cpu_pct = $null
        avg_ws_mb = $null
        max_ws_mb = $null
        avg_private_mb = $null
        status = 'not_running'
    }
}

$verdict = 'N/A'
if ($suiteStats.samples -gt 0 -and $null -ne $suiteStats.avg_cpu_pct) {
    $verdict = if ($suiteStats.avg_cpu_pct -le $SuiteCpuLimitPct) { 'PASS' } else { 'FAIL' }
}

$doc = [ordered]@{
    meta = [ordered]@{
        tool = 'tools/measure_overhead.ps1 (read-only process sampling)'
        scenario = $Scenario
        workload = $Workload
        started_at = (Get-Date -Format 'o')
        duration_sec = $DurationSec
        interval_ms = $IntervalMs
        game_process = $GameProcess
        suite_processes = $SuiteProcessNames
        logical_cores = $coreCount
        os = $([System.Environment]::OSVersion.VersionString)
        ps_version = $PSVersionTable.PSVersion.ToString()
        read_only = $true
    }
    processes = $processStats
    suite = [ordered]@{ gamemate_suite = $suiteStats }
    thresholds = [ordered]@{
        gamemate_suite_avg_cpu_pct_limit = $SuiteCpuLimitPct
        gamemate_suite_avg_cpu_pct = $suiteStats.avg_cpu_pct
        verdict = $verdict
        vram = 'N/A（只读采样，不读取 GPU 指标；本地语音架构标称 0 MB VRAM）'
        fps = 'manual：请在相同场景下分阶段实机记录游戏 FPS 对比（见 docs/performance-acceptance.md）'
    }
}

$jsonPath = Join-Path $OutDir ('{0}-{1}-{2}.json' -f $Scenario, $Workload, $stamp)
$mdPath = [System.IO.Path]::ChangeExtension($jsonPath, '.md')

$doc | ConvertTo-Json -Depth 6 | Out-File -LiteralPath $jsonPath -Encoding utf8

$md = @()
$md += ('# 开销采样报告：{0} / {1}' -f $Scenario, $Workload)
$md += ''
$md += ('- 时间：{0}；时长 {1}s；采样间隔 {2}ms；逻辑核 {3}' -f $doc.meta.started_at, $DurationSec, $IntervalMs, $coreCount)
$md += '- 方式：只读进程采样（TotalProcessorTime 差值法），不注入、不挂钩、不读存档。'
$md += ''
$md += '| 进程 | 样本 | Avg CPU% | P95 CPU% | Max CPU% | Avg WS(MB) | Max WS(MB) | Avg Private(MB) | 状态 |'
$md += '| --- | --- | --- | --- | --- | --- | --- | --- | --- |'
foreach ($name in $allNames) {
    $p = $processStats[$name]
    $fmt = { param($v) if ($null -eq $v) { 'n/a' } else { $v } }
    $md += ('| {0} | {1} | {2} | {3} | {4} | {5} | {6} | {7} | {8} |' -f `
        $name, $p.samples, (& $fmt $p.avg_cpu_pct), (& $fmt $p.p95_cpu_pct), (& $fmt $p.max_cpu_pct),
        (& $fmt $p.avg_ws_mb), (& $fmt $p.max_ws_mb), (& $fmt $p.avg_private_mb), $p.status)
}
$sf = { param($v) if ($null -eq $v) { 'n/a' } else { $v } }
$md += ('| GameMateSuite(GameMate+sensevoice-worker) | {0} | {1} | {2} | {3} | {4} | {5} | {6} | {7} |' -f `
    $suiteStats.samples, (& $sf $suiteStats.avg_cpu_pct), (& $sf $suiteStats.p95_cpu_pct), (& $sf $suiteStats.max_cpu_pct),
    (& $sf $suiteStats.avg_ws_mb), (& $sf $suiteStats.max_ws_mb), (& $sf $suiteStats.avg_private_mb), $suiteStats.status)
$md += ''
$md += ('达标判定：套件平均 CPU {0}% / 门槛 {1}% => **{2}**；VRAM：{3}' -f (& $sf $suiteStats.avg_cpu_pct), $SuiteCpuLimitPct, $verdict, $doc.thresholds.vram)
$md += ('FPS 与卡顿：{0}' -f $doc.thresholds.fps)
$md | Out-File -LiteralPath $mdPath -Encoding utf8

Write-Output ("sample written: {0}" -f $jsonPath)
Write-Output ("report written: {0}" -f $mdPath)
Write-Output ("verdict: {0} (suite avg cpu = {1}%)" -f $verdict, (& $sf $suiteStats.avg_cpu_pct))
exit 0
