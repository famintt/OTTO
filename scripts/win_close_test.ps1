param([string]$procName = "ottox")
Add-Type @"
using System;
using System.Runtime.InteropServices;
public class CW {
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
}
"@
$p = Get-Process -Name $procName -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowHandle -ne 0 } | Select-Object -First 1
if (-not $p) { Write-Output "NO_WINDOW"; exit 1 }
$h = $p.MainWindowHandle
Write-Output ("BEFORE visible=" + [CW]::IsWindowVisible($h))
[void][CW]::PostMessage($h, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero)
Start-Sleep -Milliseconds 1500
$a = Get-Process -Id $p.Id -ErrorAction SilentlyContinue
Write-Output ("AFTER alive=" + [bool]$a)
if ($a) {
  $h2 = $a.MainWindowHandle
  if ($h2 -ne 0) { Write-Output ("AFTER visible=" + [CW]::IsWindowVisible($h2)) } else { Write-Output "AFTER handle=0 (hidden from taskbar)" }
}
