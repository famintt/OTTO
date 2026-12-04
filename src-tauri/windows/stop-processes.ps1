param(
    [Parameter(Mandatory = $true)][string]$InstallDir,
    [Parameter(Mandatory = $true)][int]$CallerPid
)
$ErrorActionPreference = 'Stop'
try {
    # Compare complete paths, not wildcard patterns: install paths may contain [] or '.
    $root = [IO.Path]::GetFullPath($InstallDir).TrimEnd([char]'\') + '\'
    $names = @('OTTO.exe', 'otter-client.exe', 'mihomo.exe')
    for ($attempt = 0; $attempt -lt 3; $attempt++) {
        $targets = @(Get-CimInstance Win32_Process | Where-Object {
            $_.ProcessId -ne $CallerPid -and $_.ProcessId -ne $PID -and
            $_.Name -in $names -and $_.ExecutablePath -and
            $_.ExecutablePath.StartsWith($root, [StringComparison]::OrdinalIgnoreCase)
        })
        if ($targets.Count -eq 0) { exit 0 }
        foreach ($target in $targets) {
            # Re-read the PID to avoid terminating a replacement process after a race.
            $current = Get-CimInstance Win32_Process -Filter "ProcessId = $($target.ProcessId)"
            if ($current -and $current.ExecutablePath -eq $target.ExecutablePath -and $current.Name -in $names) {
                $result = Invoke-CimMethod -InputObject $current -MethodName Terminate
                if ($result.ReturnValue -ne 0) {
                    throw "Cannot stop $($current.Name) (PID $($current.ProcessId)), Windows error $($result.ReturnValue). Close OTTO with the same administrator privileges and retry."
                }
            }
        }
        Start-Sleep -Milliseconds 300
    }
    $remaining = @(Get-CimInstance Win32_Process | Where-Object {
        $_.ProcessId -ne $CallerPid -and $_.ProcessId -ne $PID -and
        $_.Name -in $names -and $_.ExecutablePath -and
        $_.ExecutablePath.StartsWith($root, [StringComparison]::OrdinalIgnoreCase)
    })
    if ($remaining.Count -ne 0) { throw 'OTTO processes are still running. Close OTTO and retry.' }
    exit 0
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
}
