# Exercise the exact packaged GUI executable, without a console host wrapper,
# a machine-wide shortcut or a registry change. Only run in the CI scratch profile.
param([Parameter(Mandatory)][string]$Executable, [Parameter(Mandatory)][string]$Project)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'This desktop smoke test requires the isolated CI profile.' }

Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class ToskWindowProbe {
    [DllImport("shell32.dll", CharSet=CharSet.Unicode, ExactSpelling=true)]
    static extern uint ExtractIconExW(string file, int index, out IntPtr large, IntPtr small, uint count);
    [DllImport("user32.dll")] static extern bool DestroyIcon(IntPtr icon);
    public static void CheckIcons(string executable) {
        // Negative indexes select the exact resource IDs used by the shell.
        foreach (int id in new[] { 1, 2 }) {
            IntPtr icon;
            uint found = ExtractIconExW(executable, -id, out icon, IntPtr.Zero, 1);
            if (found != 1 || icon == IntPtr.Zero)
                throw new Exception("Missing or invalid ToskCAD icon resource " + id);
            DestroyIcon(icon);
        }
    }
    [DllImport("kernel32.dll")] public static extern bool FreeConsole();
    [DllImport("kernel32.dll", SetLastError=true)] static extern bool AttachConsole(uint id);
    public static void Check(uint id) {
        FreeConsole(); // Detach only this observer, never the application.
        if (AttachConsole(id)) {
            FreeConsole();
            throw new Exception("The application has a console");
        }
        int error = Marshal.GetLastWin32Error();
        if (error != 6) throw new Exception("Cannot verify console state: " + error);
    }
}
'@

[ToskWindowProbe]::CheckIcons($Executable)

function Test-DesktopLaunch([string]$Target, [switch]$OpenProject) {
    $launch = [System.Diagnostics.ProcessStartInfo]::new()
    $launch.FileName = $Target
    $launch.UseShellExecute = $true
    $launch.WorkingDirectory = $PWD.Path
    if ($OpenProject) { $launch.Arguments = '"' + $Project + '"' }
    $app = [System.Diagnostics.Process]::Start($launch)
    if (!$app) { throw "No process for $Target" }
    try {
        $limit = [DateTime]::UtcNow.AddSeconds(50)
        do {
            Start-Sleep -Milliseconds 250
            $app.Refresh()
            if ($app.HasExited) {
                $detail = Get-ChildItem -LiteralPath $env:TEMP -Filter 'toskcad-startup-*.log' |
                    ForEach-Object { Get-Content -LiteralPath $_.FullName -TotalCount 5 }
                throw "Desktop startup failed with exit code $($app.ExitCode) $detail"
            }
            if ([DateTime]::UtcNow -gt $limit) { throw "Desktop not ready for $Target (title $($app.MainWindowTitle), project $OpenProject)" }
            $ready = $app.MainWindowHandle -ne [IntPtr]::Zero -and $app.MainWindowTitle -like '*ToskCAD*' -and $app.Responding
            if ($OpenProject -and $ready) {
                $recent = Join-Path $env:LOCALAPPDATA 'ToskCAD\recent-projects.json'
                $ready = (Test-Path -LiteralPath $recent) -and
                    ((Get-Content -LiteralPath $recent -Raw -Encoding UTF8 | ConvertFrom-Json).projects.path -contains $Project)
            }
        } until ($ready)
        [ToskWindowProbe]::Check($app.Id)
        Write-Output "Responsive ToskCAD window without console for $Target (project $OpenProject)"
        if (!$app.CloseMainWindow() -or !$app.WaitForExit(15000) -or $app.ExitCode -ne 0) {
            throw "Desktop window failed to close normally for $Target"
        }
    } finally {
        if (!$app.HasExited) { $app.Kill(); $app.WaitForExit() }
        $app.Dispose()
    }
}

$shortcut = Join-Path $PWD.Path 'ToskCAD.lnk'
$link = (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut)
$link.TargetPath = $Executable
$link.WorkingDirectory = $PWD.Path
$link.Save()
Test-DesktopLaunch $Executable
Test-DesktopLaunch $shortcut
# Windows Open With passes the project as the one local file argument.
$copy = Join-Path $PWD.Path 'Open a drawing.tcd'
Copy-Item -LiteralPath $Project -Destination $copy
$Project = $copy
Test-DesktopLaunch $Executable -OpenProject
