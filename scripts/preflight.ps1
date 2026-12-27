#!/usr/bin/env pwsh
# Run the same quality gates CI enforces, before pushing.
#
# The terminal runner is a separate Cargo workspace, so it has its own
# formatting and lint commands. teshi-web is wasm32-only and must stay out of
# native workspace commands.
[CmdletBinding()]
param(
    [switch]$NoTests,
    [switch]$NoTerminal,
    [switch]$Terminal,
    [switch]$Force
)

$ErrorActionPreference = 'Stop'
Set-Location (Split-Path -Parent $PSScriptRoot)

# Git hooks export repository bindings. Quality gates must inspect this
# checkout on disk, not the caller's GIT_DIR or index lock.
foreach ($gitVar in @(
    'GIT_DIR', 'GIT_WORK_TREE', 'GIT_INDEX_FILE', 'GIT_COMMON_DIR', 'GIT_PREFIX',
    'CARGO', 'CARGO_TARGET_DIR', 'CARGO_MANIFEST_DIR', 'CARGO_MANIFEST_PATH',
    'RUSTC', 'RUSTUP_TOOLCHAIN', 'TESHI_LOCALE'
)) {
    Remove-Item "Env:$gitVar" -ErrorAction SilentlyContinue
}
$env:PYTHONUTF8 = '1'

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

function Test-PythonImports {
    param([Parameter(Mandatory)][string[]]$PythonCmd, [Parameter(Mandatory)][string]$Imports)
    $previousEap = $ErrorActionPreference
    $hasNativePref = Test-Path variable:PSNativeCommandUseErrorActionPreference
    if ($hasNativePref) {
        $previousNativePref = $PSNativeCommandUseErrorActionPreference
        $PSNativeCommandUseErrorActionPreference = $false
    }
    $ErrorActionPreference = 'Continue'
    try {
        $prefixArgs = if ($PythonCmd.Length -gt 1) { $PythonCmd[1..($PythonCmd.Length - 1)] } else { @() }
        & $PythonCmd[0] @($prefixArgs + @('-c', "import $Imports")) 2>$null
        return ($LASTEXITCODE -eq 0)
    }
    catch {
        return $false
    }
    finally {
        $ErrorActionPreference = $previousEap
        if ($hasNativePref) {
            $PSNativeCommandUseErrorActionPreference = $previousNativePref
        }
    }
}

function Assert-PinnedToolchain {
    if (-not (Test-Path 'rust-toolchain.toml')) {
        return
    }
    $match = Select-String -Path 'rust-toolchain.toml' -Pattern '^\s*channel\s*=\s*"([^"]+)"' | Select-Object -First 1
    if (-not $match) {
        return
    }
    $pinned = $match.Matches[0].Groups[1].Value.Trim()
    $previousEap = $ErrorActionPreference
    $hasNativePref = Test-Path variable:PSNativeCommandUseErrorActionPreference
    if ($hasNativePref) {
        $previousNativePref = $PSNativeCommandUseErrorActionPreference
        $PSNativeCommandUseErrorActionPreference = $false
    }
    $ErrorActionPreference = 'Continue'
    try {
        $rustcOut = (& rustc --version 2>$null | Out-String).Trim()
        $rustcExit = $LASTEXITCODE
    }
    catch {
        $rustcOut = ''
        $rustcExit = 1
    }
    finally {
        $ErrorActionPreference = $previousEap
        if ($hasNativePref) {
            $PSNativeCommandUseErrorActionPreference = $previousNativePref
        }
    }
    $active = if ($rustcExit -eq 0 -and $rustcOut) { ($rustcOut -split '\s+')[1] } else { '' }
    if (-not $active -or $active -ne $pinned) {
        $shown = if ($active) { $active } else { 'unavailable' }
        throw "preflight: active rustc ($shown) does not match pinned rust-toolchain.toml ($pinned). Run 'rustup toolchain install $pinned --component clippy --component rustfmt'."
    }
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

Assert-PinnedToolchain
[string[]]$pythonCmd = Resolve-Python
$preflightMode = if ($NoTests) { 'no-tests' } elseif ($NoTerminal) { 'no-terminal' } else { 'full' }
$tuiGateMode = if ($NoTests -or $NoTerminal) { 'never' } elseif ($Terminal) { 'always' } else { 'auto' }
$acpGateMode = if ($NoTests) { 'never' } else { 'auto' }

$checkArgs = @('check', '--mode', $preflightMode)
if ($Force -or $Terminal) {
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

# Fast contract, static lint, and partition gates catch regressions in seconds.
Invoke-Gate ($pythonCmd + @('scripts/check-feature-e2e-catalog.py'))
Invoke-Gate ($pythonCmd + @('scripts/check-ui-status-gates.py'))
Invoke-Gate ($pythonCmd + @('scripts/check-app-data-isolation.py'))
Invoke-Gate ($pythonCmd + @('scripts/check-daemon-session-gates.py'))
Invoke-Gate ($pythonCmd + @('scripts/check-acp-gates.py'))
Invoke-Gate ($pythonCmd + @('scripts/check-private-terms.py'))
Invoke-Gate ($pythonCmd + @('scripts/check-tui-runner-strings.py'))
Invoke-Gate ($pythonCmd + @('scripts/check-ci-preflight-parity.py'))
Invoke-Gate ($pythonCmd + @('scripts/run-ci-suite.py', 'check'))
Invoke-Gate ($pythonCmd + @('scripts/test-hosted-ui-transport.py'))
Invoke-Gate ($pythonCmd + @('scripts/test_release_package.py'))
Invoke-Gate ($pythonCmd + @('scripts/test_update_manifest.py'))
Invoke-Gate ($pythonCmd + @('scripts/test-release-workflow-contract.py'))
Invoke-Gate ($pythonCmd + @('scripts/test-nightly-workflow-contract.py'))
Invoke-Gate ($pythonCmd + @('scripts/test-browser-agent-package.py'))
Invoke-Gate ($pythonCmd + @('-m', 'unittest', 'discover', '-s', 'scripts/tests', '-p', 'test_ci_*.py'))

# Deterministic browser broker and WinApp contract tests (matching CI quality job).
Invoke-Gate ($pythonCmd + @('-m', 'unittest', 'discover', '-s', 'resources/tests', '-p', 'test_browser_agent_broker.py'))
Invoke-Gate ($pythonCmd + @('-m', 'unittest', 'discover', '-s', 'resources/tests', '-p', 'test_browser_service_http.py'))
Invoke-Gate ($pythonCmd + @('-m', 'unittest', 'discover', '-s', 'resources/tests', '-p', 'test_browser_service_agent_flow.py'))
if (Test-PythonImports -PythonCmd $pythonCmd -Imports 'PIL, websockets') {
    Invoke-Gate ($pythonCmd + @('-m', 'unittest', 'discover', '-s', 'resources/tests', '-p', 'test_winapp*.py'))
}
else {
    Write-Host ':: Skipping resources/tests/test_winapp*.py (optional deps Pillow/websockets not installed)'
}
if (Test-PythonImports -PythonCmd $pythonCmd -Imports 'playwright') {
    Invoke-Gate ($pythonCmd + @('-m', 'unittest', 'discover', '-s', 'resources/tests', '-p', 'test_browser_p2_privileged.py', '-k', 'setup_failure'))
}
else {
    Write-Host ':: Skipping resources/tests/test_browser_p2_privileged.py (optional dep playwright not installed)'
}
$nodeCmd = Get-Command node -ErrorAction SilentlyContinue
if ($nodeCmd) {
    Invoke-Gate @($nodeCmd.Source, '--test', 'extension/teshi-bridge/tests/protocol.test.mjs', 'extension/teshi-bridge/tests/network-capture.test.mjs')
}
else {
    Write-Host ':: Skipping extension/teshi-bridge Node tests (node not found on PATH)'
}

Invoke-Gate @('cargo', 'run', '--locked', '-p', 'teshi-cli', '--', 'check', '--all')

if (-not $NoTests) {
    Invoke-Gate @('cargo', 'test', '--workspace', '--exclude', 'teshi-web', '--locked')
    Invoke-Gate @('cargo', 'test', '--manifest-path', 'crates/teshi-tui-runner/Cargo.toml', '--locked')
}

# Run --all-features clippy and rustdoc after default-feature tests (matching CI).
Invoke-Gate @('cargo', 'clippy', '--workspace', '--exclude', 'teshi-web', '--locked', '--all-targets', '--all-features', '--', '-D', 'warnings')
Invoke-Gate @('cargo', 'clippy', '--manifest-path', 'crates/teshi-tui-runner/Cargo.toml', '--locked', '--all-targets', '--', '-D', 'warnings')
Invoke-Gate @('cargo', 'doc', '--workspace', '--exclude', 'teshi-web', '--locked', '--no-deps', '--document-private-items')

if ($tuiGateMode -ne 'never') {
    Invoke-Gate ($pythonCmd + @('scripts/run-local-tui-gate.py', '--mode', $tuiGateMode))
}

if ($acpGateMode -ne 'never') {
    $acpGateArgs = @('scripts/run-local-acp-gate.py', '--mode', $acpGateMode)
    if ($Force) {
        $acpGateArgs += '--force'
    }
    Invoke-Gate ($pythonCmd + $acpGateArgs)
}

$skipLiveAcp = @('1', 'true', 'yes', 'on') -contains ([string]$env:TESHI_ALLOW_SKIP_LIVE_ACP).Trim().ToLowerInvariant()
if ($acpGateMode -ne 'never' -and $skipLiveAcp) {
    Write-Host "preflight: note: TESHI_ALLOW_SKIP_LIVE_ACP set; skipping $preflightMode stamp update"
}
elseif ($startTree) {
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
