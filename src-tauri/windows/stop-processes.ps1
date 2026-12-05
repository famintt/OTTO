param(
    [Parameter(Mandatory = $true)][string]$InstallDir,
    [Parameter(Mandatory = $true)][int]$CallerPid
)
$ErrorActionPreference = 'Stop'
try {
    # Compare complete paths, not wildcard patterns: install paths may contain [] or '.
    $root = [IO.Path]::GetFullPath($InstallDir).TrimEnd([char]'\') + '\'
    # Stop OTTO.exe first so its watchdog cannot respawn mihomo.exe or otter-client.exe
    # mid-cleanup, then stop mihomo.exe before its upstream otter-client.exe.
    $orderedNames = @('OTTO.exe', 'mihomo.exe', 'otter-client.exe')

    function Get-MatchingTargets {
        return @(Get-CimInstance Win32_Process | Where-Object {
            $_.ProcessId -ne $CallerPid -and $_.ProcessId -ne $PID -and
            $_.Name -in $orderedNames -and $_.ExecutablePath -and
            $_.ExecutablePath.StartsWith($root, [StringComparison]::OrdinalIgnoreCase)
        })
    }

    function Stop-VerifiedTarget {
        param([object]$Target)
        # Re-read the PID to avoid terminating a replacement process after a race.
        $current = Get-CimInstance Win32_Process -Filter "ProcessId = $($Target.ProcessId)"
        if (-not $current -or
            $current.ProcessId -eq $CallerPid -or $current.ProcessId -eq $PID -or
            -not $current.ExecutablePath -or
            $current.ExecutablePath -ne $Target.ExecutablePath -or
            -not $current.ExecutablePath.StartsWith($root, [StringComparison]::OrdinalIgnoreCase) -or
            $current.Name -ine $Target.Name -or
            $current.Name -notin $orderedNames) {
            return $false
        }
        $result = $null
        $invokeError = $null
        try {
            $result = Invoke-CimMethod -InputObject $current -MethodName Terminate
        } catch {
            $invokeError = $_
        }
        if ($invokeError -or ($null -eq $result) -or ($result.ReturnValue -ne 0)) {
            $still = Get-CimInstance Win32_Process -Filter "ProcessId = $($Target.ProcessId)"
            if ($still -and $still.ExecutablePath -eq $Target.ExecutablePath -and $still.Name -ieq $Target.Name) {
                if ($result -and $result.ReturnValue -ne 0) {
                    throw "Cannot stop $($current.Name) (PID $($current.ProcessId)), Windows error $($result.ReturnValue). Close OTTO with the same administrator privileges and retry."
                }
                if ($invokeError) {
                    throw $invokeError.Exception
                }
                throw "Cannot stop $($current.Name) (PID $($current.ProcessId)). Close OTTO with the same administrator privileges and retry."
            }
        }
        return $true
    }

    function Wait-TargetsExited {
        param([object[]]$Stopped, [int]$TimeoutMs = 500)
        if (-not $Stopped -or $Stopped.Count -eq 0) { return }
        $deadline = [DateTime]::UtcNow.AddMilliseconds($TimeoutMs)
        while ([DateTime]::UtcNow -lt $deadline) {
            $alive = $false
            foreach ($item in $Stopped) {
                $still = Get-CimInstance Win32_Process -Filter "ProcessId = $($item.ProcessId)"
                if ($still -and $still.ExecutablePath -eq $item.ExecutablePath -and $still.Name -ieq $item.Name) {
                    $alive = $true
                    break
                }
            }
            if (-not $alive) { return }
            Start-Sleep -Milliseconds 50
        }
    }

    for ($attempt = 0; $attempt -lt 3; $attempt++) {
        $targets = @(Get-MatchingTargets)
        if ($targets.Count -eq 0) { exit 0 }

        $ottoTargets = @($targets | Where-Object { $_.Name -ieq 'OTTO.exe' })
        if ($ottoTargets.Count -gt 0) {
            $stoppedOtto = @()
            foreach ($target in $ottoTargets) {
                if (Stop-VerifiedTarget -Target $target) {
                    $stoppedOtto += $target
                }
            }
            if ($stoppedOtto.Count -gt 0) {
                Wait-TargetsExited -Stopped $stoppedOtto -TimeoutMs 500
            }
            # Re-query after OTTO.exe exits so any core spawned right before termination is caught.
            $targets = @(Get-MatchingTargets)
            if ($targets.Count -eq 0) { exit 0 }
        }

        foreach ($childName in @('mihomo.exe', 'otter-client.exe')) {
            $phaseTargets = @($targets | Where-Object { $_.Name -ieq $childName })
            $stoppedPhase = @()
            foreach ($target in $phaseTargets) {
                if (Stop-VerifiedTarget -Target $target) {
                    $stoppedPhase += $target
                }
            }
            if ($stoppedPhase.Count -gt 0) {
                Wait-TargetsExited -Stopped $stoppedPhase -TimeoutMs 500
            }
        }
        Start-Sleep -Milliseconds 300
    }
    $remaining = @(Get-MatchingTargets)
    if ($remaining.Count -ne 0) { throw 'OTTO processes are still running. Close OTTO and retry.' }
    exit 0
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
}
