param([string]$Setup)

$ErrorActionPreference = 'Stop'

Start-Process -Wait $Setup -ArgumentList '/S'

$app = "$env:LOCALAPPDATA\Synapse"
$synapse = "$app\synapse.exe"

foreach ($file in 'synapse.exe', 'busybox.exe', 'busybox-LICENSE.txt', 'busybox-NOTICE.txt') {
    if (-not (Test-Path "$app\$file")) { throw "$file was not installed" }
}

$env:PATH = "$env:SystemRoot\System32;$env:SystemRoot"
$env:SYNAPSE_SERVER = 'http://127.0.0.1:7878'

function Wait-Until([string]$Name, [scriptblock]$Check) {
    $deadline = (Get-Date).AddSeconds(60)

    while ((Get-Date) -lt $deadline) {
        $ErrorActionPreference = 'Continue'
        $value = & $Check

        if ($value) { return $value }

        Start-Sleep -Milliseconds 500
    }

    throw "$Name did not happen in time"
}

$server = Start-Process -PassThru -NoNewWindow $synapse -ArgumentList 'server', '--bind', '127.0.0.1:7878'
$env:SYNAPSE_PASSWORD = 'check-password'
$env:SYNAPSE_TOKEN = Wait-Until 'the admin token' {
    (& $synapse token --email check@example.com 2>$null) | Select-String 'admin token\s+(\S+)' | ForEach-Object { $_.Matches[0].Groups[1].Value }
}
$agent = Start-Process -PassThru -NoNewWindow $synapse -ArgumentList 'agent', '--concurrency', '2'
Wait-Until 'the agent joining' { (& $synapse nodes 2>$null) | Select-String '\s(online|busy)\s' } | Out-Null

function Expect([string]$Name, [int]$Code, [string]$Pattern, [string[]]$Arguments) {
    $output = (& $synapse @Arguments 2>&1 | Out-String)
    $exit = $LASTEXITCODE
    Write-Host "--- $Name (exit $exit)`n$output"

    if ($exit -ne $Code -or $output -notmatch $Pattern) { throw "$Name failed" }
}

$ErrorActionPreference = 'Continue'

try {
    Expect 'workflow' 0 '(?s)shard 1/2.*a-b-.*1 2 3 done.*workflow succeeded' @('workflow', "$PSScriptRoot\linux.yml")
    Expect 'variable' 0 'os=Windows_NT' @('run', 'echo os=$OS')
    Expect 'exit code' 1 'exit code 7' @('run', 'exit 7')
    Expect 'timeout' 1 'TimedOut' @('run', '--timeout-secs', '2', 'sleep 1234 | cat')
    Expect 'cmd' 0 'os=Windows_NT' @('run', '--shell', 'cmd', 'echo os=%OS%')

    if (Get-CimInstance Win32_Process -Filter "Name='busybox.exe'") { throw 'the timeout left processes behind' }
}
finally {
    Stop-Process -Force $agent, $server
}
