#!/usr/bin/env pwsh
# Run the same quality gates CI enforces, before pushing.
#
# The terminal runner is a separate Cargo workspace, so it has its own
# formatting and lint commands. teshi-web is wasm32-only and must stay out of
# native workspace commands.
[CmdletBinding()]
param(
    [switch]$NoTests,
    [switch]$Force
)

$ErrorActionPreference = 'Stop'
Set-Location (Split-Path -Parent $PSScriptRoot)

# Git hooks export repository bindings. Quality gates must inspect this
# checkout on disk, not the caller's GIT_DIR or index lock.
foreach ($gitVar in @('GIT_DIR', 'GIT_WORK_TREE', 'GIT_INDEX_FILE', 'GIT_COMMON_DIR', 'GIT_PREFIX')) {
    Remove-Item "Env:$gitVar" -ErrorAction SilentlyContinue
}

function Invoke-Gate {
    param([Parameter(Mandatory)][string[]]$Command)
    Write-Host ":: $($Command -join ' ')"
    & $Command[0] @($Command[1..($Command.Length - 1)])
    if ($LASTEXITCODE -ne 0) {
        throw "gate failed: $($Command -join ' ')"
    }
}

function Resolve-Python {
    foreach ($candidate in @('python', 'python3')) {
        $cmd = Get-Command $candidate -ErrorAction SilentlyContinue
        if ($cmd) {
            & $cmd.Source -c 'import sys' 2>$null
            if ($LASTEXITCODE -eq 0) {
                return @($cmd.Source)
            }
        }
    }
    $py = Get-Command py -ErrorAction SilentlyContinue
    if ($py) {
        return @($py.Source, '-3')
    }
    throw 'preflight: python not found on PATH'
}

function Invoke-StampCommand {
    param([Parameter(Mandatory)][string[]]$StampArgs)
    $previousEap = $ErrorActionPreference
    $hasNativePref = Test-Path variable:PSNativeCommandUseErrorActionPreference
    if ($hasNativePref) {
        $previousNativePref = $PSNativeCommandUseErrorActionPreference
        $PSNativeCommandUseErrorActionPreference = $false
    }
    $ErrorActionPreference = 'Continue'
    try {
        $cmd = $pythonCmd + @('scripts/preflight_stamp.py') + $StampArgs
        $output = & $cmd[0] @($cmd[1..($cmd.Length - 1)]) 2>$null
        $exitCode = $LASTEXITCODE
        return @{
            ExitCode = $exitCode
            Output   = (($output | Out-String).Trim())
        }
    }
    catch {
        return @{
            ExitCode = 1
            Output   = ''
        }
    }
    finally {
        $ErrorActionPreference = $previousEap
        if ($hasNativePref) {
            $PSNativeCommandUseErrorActionPreference = $previousNativePref
        }
    }
}

[string[]]$pythonCmd = Resolve-Python
$preflightMode = if ($NoTests) { 'no-tests' } else { 'full' }

$checkArgs = @('check', '--mode', $preflightMode)
if ($Force) {
    $checkArgs += '--force'
}
$checkResult = Invoke-StampCommand $checkArgs
if ($checkResult.ExitCode -eq 0) {
    if ($checkResult.Output) {
        Write-Host $checkResult.Output
    }
    exit 0
}

$treeResult = Invoke-StampCommand @('tree')
$startTree = if ($treeResult.ExitCode -eq 0) { $treeResult.Output } else { '' }

Invoke-Gate @('cargo', 'fmt', '--all', '--check')
Invoke-Gate @('cargo', 'fmt', '--manifest-path', 'crates/teshi-tui-runner/Cargo.toml', '--check')

# Fast contract and partition gates catch catalog/CI regressions in seconds.
Invoke-Gate ($pythonCmd + @('scripts/check-feature-e2e-catalog.py'))
Invoke-Gate ($pythonCmd + @('scripts/check-ui-status-gates.py'))
Invoke-Gate ($pythonCmd + @('scripts/check-daemon-session-gates.py'))
Invoke-Gate ($pythonCmd + @('scripts/run-ci-suite.py', 'check'))
Invoke-Gate ($pythonCmd + @('scripts/test-hosted-ui-transport.py'))
Invoke-Gate ($pythonCmd + @('scripts/test_update_manifest.py'))
Invoke-Gate ($pythonCmd + @('scripts/test-release-workflow-contract.py'))
Invoke-Gate ($pythonCmd + @('scripts/test-nightly-workflow-contract.py'))
Invoke-Gate ($pythonCmd + @('scripts/test-browser-agent-package.py'))
Invoke-Gate ($pythonCmd + @('-m', 'unittest', 'discover', '-s', 'scripts/tests', '-p', 'test_ci_*.py'))

if (-not $NoTests) {
    Invoke-Gate @('cargo', 'test', '--workspace', '--exclude', 'teshi-web', '--locked')
    Invoke-Gate @('cargo', 'test', '--manifest-path', 'crates/teshi-tui-runner/Cargo.toml', '--locked')
}

# Run --all-features clippy after default-feature tests (matching CI) to avoid feature-flip rebuilds.
Invoke-Gate @('cargo', 'clippy', '--workspace', '--exclude', 'teshi-web', '--locked', '--all-targets', '--all-features', '--', '-D', 'warnings')
Invoke-Gate @('cargo', 'clippy', '--manifest-path', 'crates/teshi-tui-runner/Cargo.toml', '--locked', '--all-targets', '--', '-D', 'warnings')

if ($startTree) {
    $recordResult = Invoke-StampCommand @('record', '--mode', $preflightMode, '--expected-tree', $startTree)
    if ($recordResult.Output) {
        Write-Host $recordResult.Output
    }
}
else {
    Write-Host 'preflight: note: start tree snapshot unavailable; skipping stamp update'
}

Write-Host 'preflight: OK'
exit 0
