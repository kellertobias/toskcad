# Optional per-user registration for the Windows ZIP. Run again if you move it.
[CmdletBinding(SupportsShouldProcess)]
param()
$ErrorActionPreference = 'Stop'
$executable = Join-Path $PSScriptRoot 'toskcad.exe'
if (!(Test-Path -LiteralPath $executable -PathType Leaf)) {
    throw 'Extract the ZIP and run register-tcd.ps1 beside toskcad.exe.'
}
if (!$PSCmdlet.ShouldProcess($executable, 'Register .tcd files for this Windows user')) { return }

if (-not ('ToskAssociation' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class ToskAssociation {
    [DllImport("shell32.dll")]
    public static extern void SHChangeNotify(uint eventId, uint flags, IntPtr item1, IntPtr item2);
}
'@
}

$classes = 'HKEY_CURRENT_USER\Software\Classes'
$progId = 'ToskCAD.Project'
$choice = 'HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\.tcd\UserChoice'
$selected = [Microsoft.Win32.Registry]::GetValue($choice, 'ProgId', '')
$existing = [Microsoft.Win32.Registry]::GetValue('HKEY_CLASSES_ROOT\.tcd', '', '')

[Microsoft.Win32.Registry]::SetValue("$classes\$progId", '', 'ToskCAD Project')
[Microsoft.Win32.Registry]::SetValue("$classes\$progId\DefaultIcon", '', ('"{0}",-2' -f $executable))
[Microsoft.Win32.Registry]::SetValue("$classes\$progId\shell\open\command", '', ('"{0}" "%1"' -f $executable))
[Microsoft.Win32.Registry]::SetValue("$classes\.tcd\OpenWithProgids", $progId, '')
if (!$selected -and !$existing) {
    [Microsoft.Win32.Registry]::SetValue("$classes\.tcd", '', $progId)
}
[ToskAssociation]::SHChangeNotify(0x08000000, 0, [IntPtr]::Zero, [IntPtr]::Zero)
Write-Output 'Registered ToskCAD for .tcd files. Change existing defaults in Settings > Apps > Default apps.'
