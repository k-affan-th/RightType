# RightType installer — portable per-user install.
# Usage:  powershell -ExecutionPolicy Bypass -File install.ps1 [-Autostart] [-Exe path\to\righttype.exe] [-LauncherExe path\to\righttype-launcher.exe]

param(
    [switch]$Autostart,
    [string]$Exe = (Join-Path $PSScriptRoot "..\target\release\righttype.exe"),
    [string]$LauncherExe = ""
)

$ErrorActionPreference = "Stop"
$dest = Join-Path $env:LOCALAPPDATA "RightType"
$src = if (Test-Path -LiteralPath $Exe) { $Exe } else { Join-Path $PSScriptRoot "righttype.exe" }
if (-not (Test-Path -LiteralPath $src)) { throw "righttype.exe not found at $src" }

$launcherName = "righttype พรเ้ะะัยำ ฑรเ้ะธัยำ อมัีรร่แย ไรท์ไทป์.exe"
$srcDir = Split-Path -LiteralPath $src -Parent
$launcherCandidates = @()
if (-not [string]::IsNullOrWhiteSpace($LauncherExe)) {
    $launcherCandidates += $LauncherExe
}
$launcherCandidates += @(
    (Join-Path $srcDir $launcherName),
    (Join-Path $srcDir "righttype-launcher.exe"),
    (Join-Path $PSScriptRoot $launcherName),
    (Join-Path $PSScriptRoot "righttype-launcher.exe")
)
$launcherSrc = $launcherCandidates | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1

New-Item -ItemType Directory -Force -Path $dest | Out-Null
$destExe = Join-Path $dest "righttype.exe"
Copy-Item -LiteralPath $src -Destination $destExe -Force

$shortcutTarget = $destExe
if ($launcherSrc) {
    $destLauncher = Join-Path $dest $launcherName
    Copy-Item -LiteralPath $launcherSrc -Destination $destLauncher -Force
    $shortcutTarget = $destLauncher
}

# Start Menu shortcut (IShellLinkW + IPersistFile so Unicode target paths survive on any Windows locale)
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
using System.Runtime.InteropServices.ComTypes;
using System.Text;

public static class RightTypeShellLink {
    [ComImport]
    [Guid("00021401-0000-0000-C000-000000000046")]
    private class ShellLink {}

    [ComImport]
    [InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    [Guid("000214F9-0000-0000-C000-000000000046")]
    private interface IShellLinkW {
        void GetPath([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder pszFile, int cchMaxPath, IntPtr pfd, int fFlags);
        void GetIDList(out IntPtr ppidl);
        void SetIDList(IntPtr pidl);
        void GetDescription([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder pszName, int cchMaxName);
        void SetDescription([MarshalAs(UnmanagedType.LPWStr)] string pszName);
        void GetWorkingDirectory([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder pszDir, int cchMaxPath);
        void SetWorkingDirectory([MarshalAs(UnmanagedType.LPWStr)] string pszDir);
        void GetArguments([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder pszArgs, int cchMaxPath);
        void SetArguments([MarshalAs(UnmanagedType.LPWStr)] string pszArgs);
        void GetHotkey(out short pwHotkey);
        void SetHotkey(short wHotkey);
        void GetShowCmd(out int piShowCmd);
        void SetShowCmd(int iShowCmd);
        void GetIconLocation([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder pszIconPath, int cchIconPath, out int piIcon);
        void SetIconLocation([MarshalAs(UnmanagedType.LPWStr)] string pszIconPath, int iIcon);
        void SetRelativePath([MarshalAs(UnmanagedType.LPWStr)] string pszPathRel, int dwReserved);
        void Resolve(IntPtr hwnd, int fFlags);
        void SetPath([MarshalAs(UnmanagedType.LPWStr)] string pszFile);
    }

    public static void SaveShortcut(string shortcutPath, string targetPath, string workingDir, string iconPath, int iconIndex, string description) {
        var link = (IShellLinkW)new ShellLink();
        link.SetPath(targetPath);
        link.SetWorkingDirectory(workingDir);
        link.SetIconLocation(iconPath, iconIndex);
        link.SetDescription(description);
        var file = (IPersistFile)link;
        file.Save(shortcutPath, true);
    }
}
"@

$sm = [Environment]::GetFolderPath("Programs")
[RightTypeShellLink]::SaveShortcut(
    (Join-Path $sm "RightType.lnk"),
    $shortcutTarget,
    $dest,
    $destExe,
    0,
    "Fix wrong-keyboard-layout Thai/English typing"
)

# Optional launch-at-login
if ($Autostart) {
    Set-ItemProperty -Path "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run" `
        -Name "RightType" -Value $destExe
}

Write-Host "Installed to $dest"
Write-Host "Start Menu shortcut: RightType"
if ($Autostart) { Write-Host "Autostart: enabled (HKCU Run)" }
Write-Host "Launch it from the Start Menu — look for the tray icon."
