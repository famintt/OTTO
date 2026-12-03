param([string]$procName = "ottox")
Add-Type @"
using System;
using System.Text;
using System.Collections.Generic;
using System.Runtime.InteropServices;
public class EW {
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr l);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  public static List<string> Dump(uint target) {
    var list = new List<string>();
    EnumWindows((h, l) => {
      uint pid; GetWindowThreadProcessId(h, out pid);
      if (pid == target) {
        var c = new StringBuilder(256); GetClassName(h, c, 256);
        var t = new StringBuilder(256); GetWindowText(h, t, 256);
        list.Add("hwnd=" + h + " class=" + c.ToString() + " visible=" + IsWindowVisible(h) + " title=" + t.ToString());
      }
      return true;
    }, IntPtr.Zero);
    return list;
  }
}
"@
foreach ($p in Get-Process -Name $procName -ErrorAction SilentlyContinue) {
  Write-Output ("PID " + $p.Id)
  [EW]::Dump([uint32]$p.Id) | ForEach-Object { Write-Output ("  " + $_) }
}
