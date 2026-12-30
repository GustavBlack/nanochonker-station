<#
.SYNOPSIS
    Downloads and SHA-256-verifies Basalt v0.11.0 (Windows x64) and the
    Mistral NemoChonk Nano 95B (Basalt v0.11) pack for NanoChonker Station.
.PARAMETER InstallDir
    Target directory for the engine and weights. Defaults to
    "$env:LOCALAPPDATA\NanoChonkerStation".
.PARAMETER SkipEngine
    Skip downloading/extracting Basalt v0.11.0.
.PARAMETER SkipModel
    Skip downloading Mistral-5-Nano-Preview-MXFP4.basalt (~59.2 GB).
#>
param(
    [string]$InstallDir = (Join-Path $env:LOCALAPPDATA "NanoChonkerStation"),
    [switch]$SkipEngine,
    [switch]$SkipModel
)

$ErrorActionPreference = "Stop"

$BasaltVersion = "v0.11.0"
$BasaltUrl     = "https://github.com/jesdga95/basalt/releases/download/$BasaltVersion/basalt-$BasaltVersion-windows-x64.zip"
$BasaltSha256  = "9858b53058cb57808cb44b49049cc90360767dee3efe430eceeefa06fdb1db65"

$ModelName     = "Mistral-5-Nano-Preview-MXFP4.basalt"
$ModelUrl      = "https://huggingface.co/jesdga/Mistral-5-Nano-Basalt/resolve/3a5683425369909fd2b9cb48fb8793567c6e156b/$ModelName"
$ModelSha256   = "a4112e8130f4ac34979a4e3b41ef93327786e5cb85a8ccc64d8a25a653fcc200"
$ModelBytes    = 59214119810

$EngineRoot = Join-Path $InstallDir "engine"
$WeightsDir = Join-Path $InstallDir "weights"
New-Item -ItemType Directory -Force -Path $EngineRoot, $WeightsDir | Out-Null

function Verify-Hash([string]$Path, [string]$Expected) {
    Write-Host "Verifying SHA-256 of $Path ..."
    $actual = (Get-FileHash -Algorithm SHA256 -LiteralPath $Path).Hash.ToLowerInvariant()
    if ($actual -ne $Expected.ToLowerInvariant()) {
        throw "SHA-256 mismatch for $Path`n  Expected: $Expected`n  Actual:   $actual"
    }
    Write-Host "  SHA-256 OK ($actual)" -ForegroundColor Green
}

if (-not $SkipEngine) {
    $zipPath = Join-Path $InstallDir "basalt-$BasaltVersion-windows-x64.zip"
    $binPath = Join-Path $EngineRoot "basalt-$BasaltVersion-windows-x64\bin\basalt.exe"
    if (Test-Path $binPath) {
        Write-Host "Basalt $BasaltVersion already extracted at $binPath"
    } else {
        Write-Host "Downloading Basalt $BasaltVersion (Windows x64) ..."
        & curl.exe -fL -C - --retry 3 -o $zipPath $BasaltUrl
        if ($LASTEXITCODE -ne 0) { throw "Failed to download Basalt $BasaltVersion" }
        Verify-Hash $zipPath $BasaltSha256
        Write-Host "Extracting to $EngineRoot ..."
        Expand-Archive -Path $zipPath -DestinationPath $EngineRoot -Force
    }
    $engineDir = Join-Path $EngineRoot "basalt-$BasaltVersion-windows-x64"
    $venvPy = Join-Path $engineDir ".venv\Scripts\python.exe"
    if (!(Test-Path -LiteralPath $binPath)) { throw "Expected engine missing at $binPath" }
    if (Get-Command uv -ErrorAction SilentlyContinue) {
        Write-Host "Provisioning Basalt Python environment with uv sync --frozen ..."
        Push-Location $engineDir
        try {
            & uv sync --frozen
            if ($LASTEXITCODE -ne 0) { throw "uv sync --frozen failed" }
        } finally {
            Pop-Location
        }
    } else {
        throw "uv not found on PATH. Install uv (https://docs.astral.sh/uv/) and rerun setup."
    }
    if (!(Test-Path -LiteralPath $venvPy)) { throw "Python environment missing at $venvPy" }
}

if (-not $SkipModel) {
    $modelPath = Join-Path $WeightsDir $ModelName
    if (Test-Path -LiteralPath $modelPath) {
        Verify-Hash $modelPath $ModelSha256
    } else {
        $partial = "$modelPath.part"
        Write-Host "Downloading $ModelName (59.2 GB, resumable) ..."
        if (!(Test-Path -LiteralPath $partial) -or (Get-Item -LiteralPath $partial).Length -ne $ModelBytes) {
            & curl.exe -fL -C - --retry 3 -o $partial $ModelUrl
            if ($LASTEXITCODE -ne 0) { throw "Failed to download $ModelName" }
        }
        $len = (Get-Item -LiteralPath $partial).Length
        if ($len -ne $ModelBytes) {
            throw "Unexpected file size for $modelPath ($len bytes; expected $ModelBytes bytes)"
        }
        Verify-Hash $partial $ModelSha256
        Move-Item -LiteralPath $partial -Destination $modelPath
    }
}

Write-Host ""
Write-Host "Setup complete!" -ForegroundColor Green
Write-Host "  Engine: $(Join-Path $EngineRoot "basalt-$BasaltVersion-windows-x64\bin\basalt.exe")"
Write-Host "  Model:  $(Join-Path $WeightsDir $ModelName)"
Write-Host "Launch NanoChonker Station and verify both paths in Settings."
