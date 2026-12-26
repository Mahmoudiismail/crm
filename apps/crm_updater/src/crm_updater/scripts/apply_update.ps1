
param(
    [string]$LogPath,
    [string]$DownloadsDir,
    [int]$ParentPid,
    [string]$ReplacementMapPath,
    [Parameter(Mandatory = $true)]
    [string]$HostMetadataJson
)

$ErrorActionPreference = 'Stop'

function Get-Sha256Hash {
    param([string]$LiteralPath)

    $Algorithm = [System.Security.Cryptography.SHA256]::Create()
    try {
        $Stream = [System.IO.File]::OpenRead($LiteralPath)
        try {
            return [BitConverter]::ToString($Algorithm.ComputeHash($Stream)).Replace('-', '')
        } finally {
            $Stream.Dispose()
        }
    } finally {
        $Algorithm.Dispose()
    }
}

function Write-Log {
    param([string]$Message)
    $Timestamp = Get-Date -Format 'yyyy-MM-dd HH:mm:ss'
    $LogLine = "[$Timestamp] $Message"
    Write-Output $LogLine
    if ($LogPath) {
        try {
            Add-Content -LiteralPath $LogPath -Value $LogLine -ErrorAction Stop
        } catch {
            Write-Output "LOG WRITE FAILURE: Could not append to '$LogPath': $_"
        }
    }
}

$ScriptSessionId = [Guid]::NewGuid().ToString('N')
$ScriptProcessId = $PID
$UpdateFailed = $false
$ReplacementPhaseComplete = $false
$AppliedReplacements = New-Object 'System.Collections.Generic.List[object]'
$StartedProcesses = New-Object 'System.Collections.Generic.List[object]'
$StoppedTargetPaths = New-Object 'System.Collections.Generic.List[string]'
$RollbackFailed = $false

try {
    Write-Log "DETACHED SCRIPT BOOTSTRAP: apply_update.ps1 started; pid=$ScriptProcessId; log_path=$LogPath"
    $HostMetadata = $HostMetadataJson | ConvertFrom-Json
    if ([string]::IsNullOrWhiteSpace($HostMetadata.build_commit) -or
        $HostMetadata.build_commit -notmatch '^(?i:[0-9a-f]{40}|[0-9a-f]{64})$') {
        throw "Detached updater did not receive a valid full host build commit."
    }
    Write-Log "Host build metadata parsed successfully."
    Write-Log "============================================================"
    Write-Log "LOG SESSION START"
    Write-Log "app_name = crm_updater"
    Write-Log "build_commit = $($HostMetadata.build_commit)"
    Write-Log "build_time_utc = $($HostMetadata.build_time_utc)"
    Write-Log "build_profile = $($HostMetadata.build_profile)"
    Write-Log "build_target = $($HostMetadata.build_target)"
    Write-Log "build_dirty = $($HostMetadata.build_dirty)"
    Write-Log "parent_process_id = $($HostMetadata.process_id)"
    Write-Log "parent_session_id = $($HostMetadata.session_id)"
    Write-Log "script_name = apply_update.ps1"
    Write-Log "script_process_id = $ScriptProcessId"
    Write-Log "script_session_id = $ScriptSessionId"
    Write-Log "log_start_utc = $([DateTime]::UtcNow.ToString('o'))"
    Write-Log "============================================================"
    Write-Log "Detached update process started."
    Write-Log "Downloads directory resolved to: $DownloadsDir"
    Write-Log "Waiting for original updater process (PID: $ParentPid) to exit..."

    $TimeoutSeconds = 30
    $WaitCount = 0
    while ((Get-Process -Id $ParentPid -ErrorAction SilentlyContinue) -and ($WaitCount -lt $TimeoutSeconds)) {
        Start-Sleep -Seconds 1
        $WaitCount++
    }

    if (Get-Process -Id $ParentPid -ErrorAction SilentlyContinue) {
        Write-Log "FAILURE: Original updater process (PID: $ParentPid) failed to terminate after $TimeoutSeconds seconds."
        throw "Original updater termination timeout"
    } else {
        Write-Log "Original updater process terminated successfully."
    }

    if (-not (Test-Path -LiteralPath $ReplacementMapPath -PathType Leaf)) {
        throw "Replacement map file is missing."
    }
    $Config = Get-Content -LiteralPath $ReplacementMapPath -Raw | ConvertFrom-Json

    # Validate the entire replacement set before stopping any application.
    if (-not $Config.file_replacements -or @($Config.file_replacements).Count -eq 0) {
        throw "Update contains no file replacements."
    }
    foreach ($Item in $Config.file_replacements) {
        if ([string]::IsNullOrWhiteSpace($Item.source_path) -or
            [string]::IsNullOrWhiteSpace($Item.destination_path)) {
            throw "Update contains a replacement with an empty source or destination path."
        }
        if (-not (Test-Path -LiteralPath $Item.source_path -PathType Leaf)) {
            throw "Required update source file is missing: $($Item.source_path)"
        }
        if (Test-Path -LiteralPath $Item.destination_path -PathType Leaf) {
            try {
                $CurrentBuildOutput = & $Item.destination_path --build-info 2>&1
                if ($LASTEXITCODE -eq 0) {
                    $CurrentBuildInfo = ($CurrentBuildOutput -join [Environment]::NewLine) | ConvertFrom-Json
                    Write-Log "Current executable '$($Item.destination_path)' embeds commit '$($CurrentBuildInfo.build_commit)'."
                } else {
                    Write-Log "Current executable '$($Item.destination_path)' does not expose build metadata (pre-metadata build or unsupported executable)."
                }
            } catch {
                Write-Log "Current executable build metadata probe failed for '$($Item.destination_path)': $_"
            }
        }
        $SourceBuildOutput = & $Item.source_path --build-info 2>&1
        if ($LASTEXITCODE -ne 0) {
            throw "Cannot read embedded build metadata from update source: $($Item.source_path)"
        }
        try {
            $SourceBuildInfo = ($SourceBuildOutput -join [Environment]::NewLine) | ConvertFrom-Json
        } catch {
            throw "Update source returned invalid build metadata: $($Item.source_path)"
        }
        if ([string]::IsNullOrWhiteSpace($SourceBuildInfo.build_commit) -or
            $SourceBuildInfo.build_commit -notmatch '^(?i:[0-9a-f]{40}|[0-9a-f]{64})$') {
            throw "Update source returned an invalid full build commit: $($Item.source_path)"
        }
        $Item | Add-Member -NotePropertyName expected_build_commit -NotePropertyValue $SourceBuildInfo.build_commit -Force
        Write-Log "Update source '$($Item.source_path)' embeds commit $($SourceBuildInfo.build_commit)."
        $DestinationDirectory = [System.IO.Path]::GetDirectoryName($Item.destination_path)
        if ([string]::IsNullOrWhiteSpace($DestinationDirectory) -or
            -not (Test-Path -LiteralPath $DestinationDirectory -PathType Container)) {
            throw "Destination directory does not exist: $DestinationDirectory"
        }
    }

    if ($Config.apps_to_stop) {
        foreach ($App in $Config.apps_to_stop) {
            $ProcessName = $App.process_name
            $TargetPaths = @($App.target_paths)

            $Processes = Get-Process -Name $ProcessName -ErrorAction SilentlyContinue
            if ($Processes) {
                foreach ($Proc in $Processes) {
                    $ProcPath = $null
                    $PathError = $null

                    try {
                        $ProcPath = $Proc.Path
                    } catch {
                        $PathError = $_
                    }

                    if ([string]::IsNullOrWhiteSpace($ProcPath)) {
                        try {
                            $ProcPath = $Proc.MainModule.FileName
                        } catch {
                            if (-not $PathError) {
                                $PathError = $_
                            } else {
                                $PathError = "$PathError | $_"
                            }
                        }
                    }

                    if ([string]::IsNullOrWhiteSpace($ProcPath)) {
                        Write-Log "FAILURE: Cannot safely inspect process path for process ID $($Proc.Id) ($ProcessName). Error: $PathError"
                        throw "Unsafe process targeting: Cannot inspect process path."
                    }

                    $IsTargetMatch = $false
                    foreach ($tp in $TargetPaths) {
                        if ([string]::Equals($ProcPath.Trim(), $tp.Trim(), [System.StringComparison]::OrdinalIgnoreCase)) {
                            $IsTargetMatch = $true
                            break
                        }
                    }

                    if ($IsTargetMatch) {
                        Write-Log "Target process '$ProcessName' (PID: $($Proc.Id)) matches one of the target paths. Stopping..."

                        try {
                            Stop-Process -Id $Proc.Id -Force -ErrorAction Stop
                        } catch {
                            Write-Log "FAILURE: Stop-Process failed for process '$ProcessName' (PID: $($Proc.Id)). Error: $_"
                            throw "Process termination error"
                        }

                        $WaitCount = 0
                        while ((Get-Process -Id $Proc.Id -ErrorAction SilentlyContinue) -and ($WaitCount -lt $TimeoutSeconds)) {
                            Start-Sleep -Seconds 1
                            $WaitCount++
                        }

                        if (Get-Process -Id $Proc.Id -ErrorAction SilentlyContinue) {
                            Write-Log "FAILURE: Process '$ProcessName' (PID: $($Proc.Id)) failed to terminate after $TimeoutSeconds seconds."
                            throw "Process termination timeout"
                        } else {
                            [void]$StoppedTargetPaths.Add($ProcPath)
                        Write-Log "Process '$ProcessName' (PID: $($Proc.Id)) terminated successfully."
                        }
                    } else {
                        Write-Log "Process '$ProcessName' (PID: $($Proc.Id)) is running at a different path ($ProcPath). Skipping termination."
                    }
                }
            } else {
                Write-Log "Target process '$ProcessName' is not running. No stop required."
            }
        }
    }

    # Stage every replacement beside its destination, verify it, then replace files.
    # Keep backups until every replacement has succeeded so a partial update can roll back.
    if ($Config.file_replacements) {
        foreach ($Item in $Config.file_replacements) {
            $SrcPath = $Item.source_path
            $DstPath = $Item.destination_path
            $DestinationDirectory = [System.IO.Path]::GetDirectoryName($DstPath)
            $FileName = [System.IO.Path]::GetFileName($DstPath)
            $UniqueSuffix = [Guid]::NewGuid().ToString('N')
            $StagedPath = Join-Path $DestinationDirectory ".$FileName.update-$UniqueSuffix.tmp"
            $BackupPath = Join-Path $DestinationDirectory ".$FileName.update-$UniqueSuffix.bak"
            $HadOriginal = Test-Path -LiteralPath $DstPath -PathType Leaf
            $BackupCreated = $false

            try {
                Write-Log "Staging '$SrcPath' for '$DstPath'..."
                Copy-Item -LiteralPath $SrcPath -Destination $StagedPath -ErrorAction Stop
                $SrcHash = (Get-Sha256Hash -LiteralPath $SrcPath)
                $StagedHash = (Get-Sha256Hash -LiteralPath $StagedPath)
                if ($SrcHash -ne $StagedHash) {
                    throw "Staged file verification failed for '$DstPath'"
                }

                if ($HadOriginal) {
                    Move-Item -LiteralPath $DstPath -Destination $BackupPath -ErrorAction Stop
                    $BackupCreated = $true
                }

                # Record rollback information before moving the staged file into place.
                $AppliedReplacements.Add([PSCustomObject]@{
                    Destination = $DstPath
                    Backup = $BackupPath
                    HadOriginal = $HadOriginal
                })

                Move-Item -LiteralPath $StagedPath -Destination $DstPath -ErrorAction Stop
                $DestinationHash = (Get-Sha256Hash -LiteralPath $DstPath)
                if ($SrcHash -ne $DestinationHash) {
                    throw "Destination verification failed for '$DstPath'"
                }
                $InstalledBuildOutput = & $DstPath --build-info 2>&1
                if ($LASTEXITCODE -ne 0) {
                    throw "Installed executable did not return embedded build metadata: '$DstPath'"
                }
                try {
                    $InstalledBuildInfo = ($InstalledBuildOutput -join [Environment]::NewLine) | ConvertFrom-Json
                } catch {
                    throw "Installed executable returned invalid build metadata: '$DstPath'"
                }
                if ($InstalledBuildInfo.build_commit -ne $Item.expected_build_commit) {
                    throw "Installed build commit mismatch for '$DstPath': expected $($Item.expected_build_commit), received $($InstalledBuildInfo.build_commit)"
                }
                Write-Log "Verified installed build commit '$($InstalledBuildInfo.build_commit)' for '$DstPath'."
                Write-Log "Successfully replaced '$DstPath' and verified SHA-256 hash."
            } catch {
                if ($BackupCreated -and (Test-Path -LiteralPath $BackupPath -PathType Leaf)) {
                    if (Test-Path -LiteralPath $DstPath) {
                        Remove-Item -LiteralPath $DstPath -Force -ErrorAction SilentlyContinue
                    }
                    Move-Item -LiteralPath $BackupPath -Destination $DstPath -ErrorAction SilentlyContinue
                }
                throw
            } finally {
                if (Test-Path -LiteralPath $StagedPath) {
                    Remove-Item -LiteralPath $StagedPath -Force -ErrorAction SilentlyContinue
                }
            }
        }
    }

    # Keep every original executable backup until all requested restarts succeed.

    if ($Config.restart_apps) {
        foreach ($App in $Config.restart_apps) {
            $DstPath = $App.destination_path
            $WorkDir = $App.working_directory
            $Autostart = $App.autostart
            $RestartArgs = @($App.restart_args)

            if ($Autostart) {
                if (Test-Path -LiteralPath $DstPath) {
                    Write-Log "Autostart is enabled. Starting '$DstPath'..."
                    if ($RestartArgs -and $RestartArgs.Count -gt 0) {
                        $StartedProcess = Start-Process -FilePath $DstPath -WorkingDirectory $WorkDir -ArgumentList $RestartArgs -PassThru -ErrorAction Stop
                    } else {
                        $StartedProcess = Start-Process -FilePath $DstPath -WorkingDirectory $WorkDir -PassThru -ErrorAction Stop
                    }
                    if (-not $StartedProcess -or $StartedProcess.Id -le 0) {
                        throw "Start-Process did not return a valid process for '$DstPath'."
                    }
                    [void]$StartedProcesses.Add($StartedProcess)
                    Write-Log "Started '$DstPath' successfully; process_id=$($StartedProcess.Id)."
                } else {
                    throw "Updated executable is missing and cannot be restarted: '$DstPath'."
                }
            } else {
                Write-Log "Autostart is disabled for '$DstPath'. Leaving it stopped."
            }
        }
    }

    # A successful restart is the commit point for the update. Until here,
    # any failure must stop new processes and restore every original binary.
    $ReplacementPhaseComplete = $true

    # Backups are retained until all requested processes have started.
    foreach ($Applied in $AppliedReplacements) {
        if ($Applied.HadOriginal -and (Test-Path -LiteralPath $Applied.Backup -PathType Leaf)) {
            try {
                Remove-Item -LiteralPath $Applied.Backup -Force -ErrorAction Stop
            } catch {
                Write-Log "WARNING: Update succeeded, but backup cleanup failed for '$($Applied.Backup)': $_"
            }
        }
    }

    if ($Config.file_replacements) {
        foreach ($Item in $Config.file_replacements) {
            $SrcPath = $Item.source_path
            if (Test-Path -LiteralPath $SrcPath) {
                try {
                    Remove-Item -LiteralPath $SrcPath -Force -ErrorAction Stop
                    Write-Log "Cleaned up source file '$SrcPath'."
                } catch {
                    Write-Log "WARNING: Update succeeded, but source cleanup failed for '$SrcPath': $_"
                }
            }
        }
    }

    Write-Log "SUCCESS: Update completed successfully."
} catch {
    Write-Log "FAILURE: An error occurred during the update process: $_"

    # If any replacement or restart failed, stop newly launched binaries before
    # restoring files. A running process can keep the new executable locked.
    if (-not $ReplacementPhaseComplete) {
        for ($Index = $StartedProcesses.Count - 1; $Index -ge 0; $Index--) {
            $StartedProcess = $StartedProcesses[$Index]
            try {
                if (Get-Process -Id $StartedProcess.Id -ErrorAction SilentlyContinue) {
                    Stop-Process -Id $StartedProcess.Id -Force -ErrorAction Stop
                    $StopWaitCount = 0
                    while ((Get-Process -Id $StartedProcess.Id -ErrorAction SilentlyContinue) -and ($StopWaitCount -lt $TimeoutSeconds)) {
                        Start-Sleep -Seconds 1
                        $StopWaitCount++
                    }
                    if (Get-Process -Id $StartedProcess.Id -ErrorAction SilentlyContinue) {
                        throw "New process $($StartedProcess.Id) did not terminate before rollback."
                    }
                    Write-Log "Stopped newly started process $($StartedProcess.Id) before rollback."
                }
            } catch {
                Write-Log "ROLLBACK WARNING: Could not stop newly started process $($StartedProcess.Id): $_"
                $RollbackFailed = $true
            }
        }
    }

    # Restore every previously replaced file in reverse order.
    if (-not $ReplacementPhaseComplete) {
        if ($AppliedReplacements) {
            for ($Index = $AppliedReplacements.Count - 1; $Index -ge 0; $Index--) {
                $Applied = $AppliedReplacements[$Index]
                try {
                    if ($Applied.HadOriginal -and (Test-Path -LiteralPath $Applied.Backup -PathType Leaf)) {
                        if (Test-Path -LiteralPath $Applied.Destination) {
                            Remove-Item -LiteralPath $Applied.Destination -Force -ErrorAction Stop
                        }
                        Move-Item -LiteralPath $Applied.Backup -Destination $Applied.Destination -ErrorAction Stop
                        Write-Log "Rollback restored '$($Applied.Destination)'."
                    } elseif (-not $Applied.HadOriginal -and (Test-Path -LiteralPath $Applied.Destination)) {
                        Remove-Item -LiteralPath $Applied.Destination -Force -ErrorAction Stop
                        Write-Log "Rollback removed newly created '$($Applied.Destination)'."
                    }
                } catch {
                    Write-Log "ROLLBACK FAILURE for '$($Applied.Destination)': $_"
                    $RollbackFailed = $true
                }
            }
        }
        # Restore the original run state for applications that were running
        # before the update, regardless of their normal autostart setting.
        if ($Config -and $Config.restart_apps) {
            foreach ($App in $Config.restart_apps) {
                $WasRunning = $false
                foreach ($StoppedPath in $StoppedTargetPaths) {
                    if ([string]::Equals(
                        $StoppedPath.Trim(),
                        ([string]$App.destination_path).Trim(),
                        [System.StringComparison]::OrdinalIgnoreCase
                    )) {
                        $WasRunning = $true
                        break
                    }
                }
                if ($WasRunning -and (Test-Path -LiteralPath $App.destination_path -PathType Leaf)) {
                    try {
                        $RollbackArgs = @($App.restart_args)
                        if ($RollbackArgs -and $RollbackArgs.Count -gt 0) {
                            $RestoredProcess = Start-Process -FilePath $App.destination_path -WorkingDirectory $App.working_directory -ArgumentList $RollbackArgs -PassThru -ErrorAction Stop
                        } else {
                            $RestoredProcess = Start-Process -FilePath $App.destination_path -WorkingDirectory $App.working_directory -PassThru -ErrorAction Stop
                        }
                        if (-not $RestoredProcess -or $RestoredProcess.Id -le 0) {
                            throw "Start-Process did not return a valid process."
                        }
                        Write-Log "Rollback restarted original executable '$($App.destination_path)' with process_id=$($RestoredProcess.Id)."
                    } catch {
                        Write-Log "ROLLBACK FAILURE: Could not restart original executable '$($App.destination_path)': $_"
                        $RollbackFailed = $true
                    }
                }
            }
        }
    }

    if ($RollbackFailed) {
        Write-Log "ROLLBACK FAILURE: One or more processes or files could not be fully restored."
    }
    $UpdateFailed = $true
} finally {
    if (Test-Path -LiteralPath $ReplacementMapPath) {
        Remove-Item -LiteralPath $ReplacementMapPath -Force -ErrorAction SilentlyContinue
    }
    if ($UpdateFailed) {
        exit 1
    }
}
