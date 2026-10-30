[CmdletBinding()]
param([switch]$SkipTests)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$root = Split-Path -Parent $PSScriptRoot
$env:DOTNET_CLI_TELEMETRY_OPTOUT = '1'
$env:CARGO_TERM_COLOR = 'never'
$cargo = Get-Command cargo -ErrorAction SilentlyContinue
if (-not $cargo) {
    $cargoPath = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
    if (-not (Test-Path -LiteralPath $cargoPath)) { throw 'Install Rust from https://rustup.rs first.' }
} else { $cargoPath = $cargo.Source }
if (-not (Get-Command dotnet -ErrorAction SilentlyContinue)) { throw '.NET 8 SDK is required to build the settings interface.' }

function Invoke-Cargo([string[]]$Arguments) {
    & $cargoPath @Arguments
    if ($LASTEXITCODE -ne 0) { throw "cargo $($Arguments -join ' ') failed ($LASTEXITCODE)." }
}

$project = Join-Path $root 'src\FocusPocus.UI\FocusPocus.UI.csproj'
$version = ([xml](Get-Content -LiteralPath $project -Raw)).Project.PropertyGroup.Version
$publishRoot = Join-Path $root 'publish'
$publishDir = Join-Path $publishRoot "FocusPocus-$version-win-x64"
$distDir = Join-Path $root 'dist'
$payload = Join-Path $publishRoot "FocusPocus-payload-$version.zip"
$previousPayload = $env:FOCUSPOCUS_PAYLOAD
Push-Location $root
try {
    Remove-Item Env:\FOCUSPOCUS_PAYLOAD -ErrorAction SilentlyContinue
    if (-not $SkipTests) {
        Invoke-Cargo -Arguments @('test', '--workspace', '--locked')
        & dotnet run --project (Join-Path $root 'tests\FocusPocus.Settings.Tests') -c Release
        if ($LASTEXITCODE -ne 0) { throw 'Managed settings tests failed.' }
    }
    Invoke-Cargo -Arguments @('build', '--release', '--locked', '-p', 'focuspocus-engine')
    Invoke-Cargo -Arguments @('build', '--release', '--locked', '-p', 'focuspocus-setup', '--bin', 'focuspocus-uninstall')
    New-Item -ItemType Directory -Path $publishRoot, $distDir -Force | Out-Null
    if (Test-Path -LiteralPath $publishDir) {
        $resolved = [IO.Path]::GetFullPath($publishDir)
        $allowed = [IO.Path]::GetFullPath($publishRoot) + [IO.Path]::DirectorySeparatorChar
        if (-not $resolved.StartsWith($allowed, [StringComparison]::OrdinalIgnoreCase) -or
            -not (Test-Path -LiteralPath (Join-Path $resolved '.focuspocus-publish.json'))) {
            throw "Refusing to clean an unrecognized build directory: $resolved"
        }
        Remove-Item -LiteralPath $resolved -Recurse -Force
    }
    New-Item -ItemType Directory -Path $publishDir | Out-Null
    @{ Product = 'FocusPocus'; Version = $version } | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $publishDir '.focuspocus-publish.json') -Encoding UTF8
    # Bundle .NET and the Windows App SDK: users need no separate runtime download.
    & dotnet publish $project -c Release -r win-x64 --self-contained true -o $publishDir
    if ($LASTEXITCODE -ne 0) { throw "WinUI publish failed ($LASTEXITCODE)." }
    Copy-Item -LiteralPath (Join-Path $root 'target\release\focuspocus-engine.exe') -Destination (Join-Path $publishDir 'FocusPocus.Engine.exe')
    Copy-Item -LiteralPath (Join-Path $root 'target\release\focuspocus-uninstall.exe') -Destination (Join-Path $publishDir 'Uninstall.exe')
    Copy-Item -LiteralPath (Join-Path $root 'LICENSE') -Destination $publishDir
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    if (Test-Path -LiteralPath $payload) { Remove-Item -LiteralPath $payload -Force }
    [IO.Compression.ZipFile]::CreateFromDirectory($publishDir, $payload, [IO.Compression.CompressionLevel]::Optimal, $false)
    $env:FOCUSPOCUS_PAYLOAD = $payload
    Invoke-Cargo -Arguments @('build', '--release', '--locked', '-p', 'focuspocus-setup', '--bin', 'focuspocus-setup')
    $installer = Join-Path $distDir "FocusPocus-Setup-$version.exe"
    Copy-Item -LiteralPath (Join-Path $root 'target\release\focuspocus-setup.exe') -Destination $installer -Force
    $hash = (Get-FileHash -LiteralPath $installer -Algorithm SHA256).Hash.ToLowerInvariant()
    "$hash  $([IO.Path]::GetFileName($installer))" | Set-Content -LiteralPath "$installer.sha256" -Encoding ASCII
    Write-Host "Built $installer ($([Math]::Round((Get-Item -LiteralPath $installer).Length / 1MB, 1)) MiB)"
} finally {
    if ($null -eq $previousPayload) { Remove-Item Env:\FOCUSPOCUS_PAYLOAD -ErrorAction SilentlyContinue }
    else { $env:FOCUSPOCUS_PAYLOAD = $previousPayload }
    Pop-Location
}
