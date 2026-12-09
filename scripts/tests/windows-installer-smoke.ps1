param(
    [Parameter(Mandatory = $true)]
    [string]$InstallerPath
)

$ErrorActionPreference = "Stop"

function Get-PeSubsystem([string]$Path) {
    $stream = [System.IO.File]::OpenRead($Path)
    $reader = [System.IO.BinaryReader]::new($stream)
    try {
        $stream.Position = 0x3c
        $peOffset = $reader.ReadInt32()
        if ($peOffset -lt 0 -or $peOffset + 92 -gt $stream.Length) {
            throw "Invalid PE header in $Path"
        }
        $stream.Position = $peOffset + 24 + 68
        return $reader.ReadUInt16()
    }
    finally {
        $reader.Dispose()
        $stream.Dispose()
    }
}

$InstallerPath = (Resolve-Path -LiteralPath $InstallerPath).Path
$installDir = Join-Path $env:TEMP ("jarvis-installer-smoke-" + [guid]::NewGuid().ToString("N"))
$appDataDir = Join-Path $env:TEMP ("jarvis-appdata-smoke-" + [guid]::NewGuid().ToString("N"))
$sentinel = Join-Path (Join-Path $appDataDir "JARVIS") "preserve-on-uninstall.txt"
$previousAppData = $env:APPDATA
$app = $null

try {
    New-Item -ItemType Directory -Path (Split-Path -Parent $sentinel) -Force | Out-Null
    Set-Content -LiteralPath $sentinel -Value "user data must survive uninstall"

    Add-Type -AssemblyName System.Drawing
    if ($null -eq [System.Drawing.Icon]::ExtractAssociatedIcon($InstallerPath)) {
        throw "The NSIS setup executable has no usable icon."
    }

    $setup = Start-Process -FilePath $InstallerPath -ArgumentList @("/S", "/D=$installDir") -Wait -PassThru
    if ($setup.ExitCode -ne 0) {
        throw "Per-user silent installation failed with exit code $($setup.ExitCode)."
    }

    $appExe = Join-Path $installDir "jarvis-desktop.exe"
    $uninstaller = Join-Path $installDir "uninstall.exe"
    if (!(Test-Path -LiteralPath $appExe) -or !(Test-Path -LiteralPath $uninstaller)) {
        throw "The installed app or its uninstaller is missing."
    }
    if ((Get-PeSubsystem $appExe) -ne 2) {
        throw "The packaged desktop executable is not a Windows GUI application."
    }
    if ($null -eq [System.Drawing.Icon]::ExtractAssociatedIcon($uninstaller)) {
        throw "The uninstaller has no usable icon."
    }

    $env:APPDATA = $appDataDir
    $app = Start-Process -FilePath $appExe -PassThru
    Start-Sleep -Seconds 3
    $app.Refresh()
    if ($app.HasExited) {
        throw "The installed desktop app exited during the launch smoke test."
    }

    $remove = Start-Process -FilePath $uninstaller -ArgumentList "/S" -Wait -PassThru
    if ($remove.ExitCode -ne 0) {
        throw "Per-user silent uninstallation failed with exit code $($remove.ExitCode)."
    }
    # The NSIS uninstaller can return before it has finished deleting files, so wait for the
    # removal (at most 30 seconds) and then require it: the checks below are not relaxed.
    $deadline = (Get-Date).AddSeconds(30)
    while ((Get-Date) -lt $deadline) {
        $appRunning = [bool](Get-Process -Id $app.Id -ErrorAction SilentlyContinue)
        if (-not $appRunning -and -not (Test-Path -LiteralPath $installDir)) { break }
        Start-Sleep -Milliseconds 500
    }
    if (Get-Process -Id $app.Id -ErrorAction SilentlyContinue) {
        throw "The desktop app remained running after uninstallation."
    }
    if (Test-Path -LiteralPath $installDir) {
        $left = (Get-ChildItem -LiteralPath $installDir -Recurse -Force -ErrorAction SilentlyContinue | ForEach-Object { $_.FullName }) -join "; "
        Write-Output "Left in the application directory after 30 s: $left"
        throw "The per-user application directory remained after uninstallation."
    }
    if (!(Test-Path -LiteralPath $sentinel)) {
        throw "Uninstallation removed user data from APPDATA."
    }

    Write-Output "PASS: per-user install/uninstall, setup and uninstaller icons, GUI subsystem, app shutdown, and APPDATA preservation."
}
finally {
    $env:APPDATA = $previousAppData
    if ($app -and (Get-Process -Id $app.Id -ErrorAction SilentlyContinue)) {
        Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue
    }
    if (Test-Path -LiteralPath $installDir) {
        Get-CimInstance Win32_Process |
            Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith($installDir, [System.StringComparison]::OrdinalIgnoreCase) } |
            ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
        Remove-Item -LiteralPath $installDir -Recurse -Force
    }
    if (Test-Path -LiteralPath $appDataDir) {
        Remove-Item -LiteralPath $appDataDir -Recurse -Force
    }
}
