[CmdletBinding()]
param([string]$Installer, [switch]$RenderTest, [switch]$KeepArtifacts)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
if (-not $Installer) {
    $version = ([xml](Get-Content (Join-Path $root 'src\FocusPocus.UI\FocusPocus.UI.csproj') -Raw)).Project.PropertyGroup.Version
    $Installer = Join-Path $root "dist\FocusPocus-Setup-$version.exe"
}
$testRoot = Join-Path ([IO.Path]::GetTempPath()) ('FocusPocus-Verification-' + [Guid]::NewGuid().ToString('N'))
$installDir = Join-Path $testRoot 'FocusPocus prueba instalación'
New-Item -ItemType Directory -Path $testRoot | Out-Null
$previousLog = $env:FOCUSPOCUS_SETUP_LOG
$env:FOCUSPOCUS_SETUP_LOG = Join-Path $testRoot 'setup-error.log'
$verified = $false

function Run-Hidden([string]$Program, [string[]]$Arguments) {
    $process = Start-Process -FilePath $Program -ArgumentList $Arguments -WindowStyle Hidden -PassThru
    if (-not $process.WaitForExit(60000)) { throw "Timed out: $Program" }
    if ($process.ExitCode -ne 0) {
        $detail = if (Test-Path -LiteralPath $env:FOCUSPOCUS_SETUP_LOG) { Get-Content -LiteralPath $env:FOCUSPOCUS_SETUP_LOG -Raw } else { '' }
        throw "Program exited with $($process.ExitCode): $Program $detail"
    }
}

try {
    $arguments = @('--silent', '--no-registration', '--no-launch', '--target', ('"' + $installDir + '"'))
    Run-Hidden -Program $Installer -Arguments $arguments
    foreach ($file in @('FocusPocus.exe', 'FocusPocus.Engine.exe', 'Uninstall.exe', 'coreclr.dll', 'hostfxr.dll', 'Microsoft.ui.xaml.dll')) {
        if (-not (Test-Path -LiteralPath (Join-Path $installDir $file))) { throw "Missing installed file: $file" }
    }
    $record = Get-Content -LiteralPath (Join-Path $installDir '.focuspocus-install.json') -Raw | ConvertFrom-Json
    if ($record.registered) { throw 'The isolated test unexpectedly enabled Windows registration.' }
    $engineHash = (Get-FileHash -LiteralPath (Join-Path $installDir 'FocusPocus.Engine.exe')).Hash
    $sourceHash = (Get-FileHash -LiteralPath (Join-Path $root 'target\release\focuspocus-engine.exe')).Hash
    if ($engineHash -ne $sourceHash) { throw 'The installer did not include the current Rust engine.' }
    Set-Content -LiteralPath (Join-Path $installDir 'user-file.txt') -Value 'preserve me'
    Run-Hidden -Program $Installer -Arguments $arguments
    if ((Get-Content -LiteralPath (Join-Path $installDir 'user-file.txt') -Raw).Trim() -ne 'preserve me') { throw 'An upgrade removed user data.' }
    $record = Get-Content -LiteralPath (Join-Path $installDir '.focuspocus-install.json') -Raw | ConvertFrom-Json
    if ($RenderTest) {
        $report = Join-Path $testRoot 'render.json'
        Run-Hidden -Program (Join-Path $installDir 'FocusPocus.Engine.exe') -Arguments @('--self-test', ('"' + $report + '"'))
        $render = Get-Content -LiteralPath $report -Raw | ConvertFrom-Json
        if ($render.frames -lt 5 -or $render.render_errors -ne 0 -or $render.idle_frame_timer -or -not $render.idle_frames_unchanged -or -not $render.click_through -or -not $render.hooks_installed) { throw "Rendering regression: $(ConvertTo-Json $render -Compress)" }
        Write-Host "Native rendering verified: $($render.frames) frames, no errors, no idle frame timer."
    }
    Run-Hidden -Program (Join-Path $installDir 'Uninstall.exe') -Arguments @('--silent')
    $deadline = [DateTime]::UtcNow.AddSeconds(15)
    while ((Test-Path -LiteralPath (Join-Path $installDir '.focuspocus-install.json')) -and [DateTime]::UtcNow -lt $deadline) { Start-Sleep -Milliseconds 100 }
    if (Test-Path -LiteralPath (Join-Path $installDir '.focuspocus-install.json')) { throw 'Uninstall did not finish.' }
    if (Test-Path -LiteralPath (Join-Path $installDir 'FocusPocus.Engine.exe')) { throw 'Uninstall left the engine behind.' }
    if (-not (Test-Path -LiteralPath (Join-Path $installDir 'user-file.txt'))) { throw 'Uninstall removed user data.' }
    Write-Host 'Verified: isolated installation, bundled runtimes, Rust payload, upgrade, and uninstall with user-file preservation.'
    $verified = $true
    if ($KeepArtifacts) { Write-Host "Evidence directory: $testRoot" }
} finally {
    if ($null -eq $previousLog) { Remove-Item Env:\FOCUSPOCUS_SETUP_LOG -ErrorAction SilentlyContinue }
    else { $env:FOCUSPOCUS_SETUP_LOG = $previousLog }
    if ($verified -and -not $KeepArtifacts) {
        $resolved = [IO.Path]::GetFullPath($testRoot)
        $allowed = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\') + '\'
        if (-not $resolved.StartsWith($allowed, [StringComparison]::OrdinalIgnoreCase) -or
            [IO.Path]::GetFileName($resolved) -notmatch '^FocusPocus-Verification-[a-f0-9]{32}$') {
            throw 'Refusing to remove an unexpected verification directory.'
        }
        $helper = Join-Path $allowed "FocusPocus-Uninstall-$($record.id).exe"
        Get-Process -Name 'FocusPocus-Uninstall-*' -ErrorAction SilentlyContinue |
            Where-Object { $_.Path -eq $helper } | ForEach-Object { $_.WaitForExit(5000) | Out-Null }
        if (Test-Path -LiteralPath $helper) { Remove-Item -LiteralPath $helper -Force }
        Remove-Item -LiteralPath $resolved -Recurse -Force
    } elseif (-not $verified) { Write-Host "Failure evidence: $testRoot" }
}
