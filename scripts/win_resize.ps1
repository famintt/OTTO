param([int]$width = 1280, [int]$height = 1180, [string]$procName = "OTTO")
Add-Type @"
using System;
using System.Runtime.InteropServices;
public class WinApi {
  [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr hWnd, int x, int y, int nWidth, int nHeight, bool repaint);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
}
"@
$p = Get-Process -Name $procName -ErrorAction SilentlyContinue | Select-Object -First 1
if (-not $p) { Write-Output "NO_PROCESS"; exit 1 }
$hwnd = $p.MainWindowHandle
if ($hwnd -eq 0) { Write-Output "NO_WINDOW"; exit 1 }
[void][WinApi]::SetForegroundWindow($hwnd)
Start-Sleep -Milliseconds 300
[void][WinApi]::MoveWindow($hwnd, 60, 40, $width, $height, $true)
Start-Sleep -Milliseconds 700
Write-Output ("RESIZED pid=" + $p.Id + " size=" + $width + "x" + $height)
