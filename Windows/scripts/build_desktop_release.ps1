param(
    [string]$OutputDirectory,
    [switch]$Offline
)

$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$distribution = if ($OutputDirectory) {
    $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory)
} else {
    Join-Path $repo 'dist'
}

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    $cargoBin = Join-Path $env:USERPROFILE '.cargo/bin'
    if (Test-Path -LiteralPath (Join-Path $cargoBin 'cargo.exe')) {
        $env:Path = "$cargoBin;$env:Path"
    }
}
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    throw 'Install Rust with the x86_64-pc-windows-msvc toolchain.'
}

$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio/Installer/vswhere.exe'
if (-not (Test-Path -LiteralPath $vswhere)) {
    throw 'Install Visual Studio Build Tools with Desktop development with C++ and a Windows SDK.'
}
$visualStudio = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (-not $visualStudio) {
    throw 'Visual Studio x64 C++ Build Tools were not found.'
}
$vcvars = Join-Path $visualStudio 'VC/Auxiliary/Build/vcvars64.bat'
$buildDir = Join-Path $repo 'target/desktop-release'
$cargoCommand = 'cargo build --locked --release --target x86_64-pc-windows-msvc --package tacklume --bin Tacklume --features desktop-release --target-dir target/desktop-release'
if ($Offline) {
    $cargoCommand += ' --offline'
}

$previousTacklumeBuildDate = $env:TACKLUME_BUILD_DATE
$env:TACKLUME_BUILD_DATE = Get-Date -Format 'yyyy-MM-dd'
Push-Location $repo
try {
    cmd.exe /d /s /c "call `"$vcvars`" >nul && $cargoCommand"
    if ($LASTEXITCODE -ne 0) {
        throw "Tacklume build failed (exit $LASTEXITCODE)."
    }
    New-Item -ItemType Directory -Force -Path $distribution | Out-Null
    $exe = Join-Path $distribution 'Tacklume.exe'
    Copy-Item -LiteralPath (Join-Path $buildDir 'x86_64-pc-windows-msvc/release/Tacklume.exe') -Destination $exe -Force
    Get-Item -LiteralPath $exe
} finally {
    Pop-Location
    $env:TACKLUME_BUILD_DATE = $previousTacklumeBuildDate
}
