[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [ValidateSet("Run", "Collect", "Analyze")]
    [string]$Action,

    [string]$ExecutablePath = (Join-Path $PSScriptRoot "..\..\..\target\release\yasweb.exe"),
    [string]$ConfigPath = "",
    [string[]]$Arguments = @(),
    [string]$OutputRoot = (Join-Path $PSScriptRoot "diagnostics"),
    [string]$RunDirectory = ""
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

function Get-LatestRunDirectory {
    if (-not (Test-Path -LiteralPath $OutputRoot)) {
        throw "Diagnostics directory does not exist: $OutputRoot"
    }
    $latest = Get-ChildItem -LiteralPath $OutputRoot -Directory |
        Sort-Object LastWriteTimeUtc -Descending |
        Select-Object -First 1
    if ($null -eq $latest) { throw "No diagnostic run directories were found." }
    return $latest.FullName
}

function Export-DiagnosticBundle {
    param([Parameter(Mandatory = $true)][string]$Directory)
    $zipPath = "$Directory.zip"
    if (Test-Path -LiteralPath $zipPath) { Remove-Item -LiteralPath $zipPath -Force }
    Compress-Archive -Path (Join-Path $Directory "*") -DestinationPath $zipPath -Force
    Write-Host "Diagnostic bundle: $zipPath"
    return $zipPath
}

function Invoke-DiagnosticRun {
    $exe = (Resolve-Path -LiteralPath $ExecutablePath).Path
    $exeDirectory = Split-Path -Parent $exe
    if ([string]::IsNullOrWhiteSpace($ConfigPath)) {
        $ConfigPath = Join-Path $exeDirectory "yasweb_config.json"
    }
    $config = (Resolve-Path -LiteralPath $ConfigPath).Path

    $stamp = Get-Date -Format "yyyyMMdd_HHmmss_fff"
    $runDirectory = Join-Path $OutputRoot $stamp
    New-Item -ItemType Directory -Path $runDirectory -Force | Out-Null

    $startedUtc = [DateTime]::UtcNow
    $logPath = Join-Path $exeDirectory "yasweb.log"
    $logStartOffset = if (Test-Path -LiteralPath $logPath) {
        (Get-Item -LiteralPath $logPath).Length
    } else { 0L }

    # Use a temporary config copy to force maximum file and console verbosity without
    # modifying the user's real configuration. The temporary copy is deleted afterwards.
    $tempConfig = Join-Path ([IO.Path]::GetTempPath()) ("yasweb-diagnostics-" + [Guid]::NewGuid().ToString("N") + ".json")
    try {
        $configObject = Get-Content -LiteralPath $config -Raw | ConvertFrom-Json
        $configObject | Add-Member -NotePropertyName log_file_level -NotePropertyValue "TRACE" -Force
        $configObject | Add-Member -NotePropertyName log_stdout_level -NotePropertyValue "TRACE" -Force
        $configObject | Add-Member -NotePropertyName save_html_diagnostics -NotePropertyValue $true -Force
        $tempConfigJson = $configObject | ConvertTo-Json -Depth 100
        [IO.File]::WriteAllText($tempConfig, $tempConfigJson, ([System.Text.UTF8Encoding]::new($false)))

        $runArgs = @("--config", $tempConfig) + $Arguments
        $stdoutPath = Join-Path $runDirectory "console.log"
        Push-Location $exeDirectory
        try {
            & $exe @runArgs *> $stdoutPath
            $exitCode = $LASTEXITCODE
        } finally {
            Pop-Location
        }
    } finally {
        if (Test-Path -LiteralPath $tempConfig) {
            Remove-Item -LiteralPath $tempConfig -Force
        }
    }

    $endedUtc = [DateTime]::UtcNow
    if (Test-Path -LiteralPath $logPath) {
        $source = [IO.File]::Open($logPath, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::ReadWrite)
        try {
            if ($source.Length -ge $logStartOffset) {
                [void]$source.Seek($logStartOffset, [IO.SeekOrigin]::Begin)
                $destination = [IO.File]::Create(Join-Path $runDirectory "yasweb.log")
                try { $source.CopyTo($destination) } finally { $destination.Dispose() }
            } else {
                Copy-Item -LiteralPath $logPath -Destination (Join-Path $runDirectory "yasweb.log") -Force
            }
        } finally {
            $source.Dispose()
        }
    }

    $htmlSource = Join-Path $exeDirectory "debug_html"
    if (Test-Path -LiteralPath $htmlSource) {
        $htmlDestination = Join-Path $runDirectory "debug_html"
        New-Item -ItemType Directory -Path $htmlDestination -Force | Out-Null
        Get-ChildItem -LiteralPath $htmlSource -File -Recurse |
            Where-Object { $_.LastWriteTimeUtc -ge $startedUtc } |
            ForEach-Object {
                $relative = $_.FullName.Substring($htmlSource.Length).TrimStart('\')
                $destination = Join-Path $htmlDestination $relative
                New-Item -ItemType Directory -Path (Split-Path -Parent $destination) -Force | Out-Null
                Copy-Item -LiteralPath $_.FullName -Destination $destination -Force
            }
    }

    [ordered]@{
        run_id = $stamp
        started_utc = $startedUtc.ToString("o")
        ended_utc = $endedUtc.ToString("o")
        elapsed_seconds = [Math]::Round(($endedUtc - $startedUtc).TotalSeconds, 3)
        exit_code = $exitCode
        executable = $exe
        config_source = $config
        file_log_level = "TRACE"
        console_log_level = "TRACE"
        html_diagnostics = $true
        arguments = @($Arguments | ForEach-Object {
            if ($_ -match '^--[^=]+
        note = "Review report data and HTML snapshots for sensitive business or patient information before sharing."
    } | ConvertTo-Json -Depth 20 | Set-Content -LiteralPath (Join-Path $runDirectory "run.json") -Encoding UTF8

    $summaryPath = Join-Path $runDirectory "summary.txt"
    Write-DiagnosticSummary -Directory $runDirectory -OutputPath $summaryPath
    [void](Export-DiagnosticBundle -Directory $runDirectory)
    Write-Host "Run exit code: $exitCode"
    Write-Host "Run directory: $runDirectory"
}

function Write-DiagnosticSummary {
    param(
        [Parameter(Mandatory = $true)][string]$Directory,
        [string]$OutputPath = (Join-Path $Directory "summary.txt")
    )
    $files = Get-ChildItem -LiteralPath $Directory -File -Recurse |
        Where-Object { $_.Extension -in @(".log", ".txt") }
    $patterns = @(
        "YASWEB HTTP REQUEST",
        "YASWEB HTTP RESPONSE",
        "YASWEB BROWSER NETWORK REQUEST",
        "YASWEB BROWSER NETWORK RESPONSE",
        "YASWEB BROWSER NETWORK RESPONSE BODY",
        "YASWEB.*FAILED",
        "ERROR",
        "WARN",
        "validation"
    )
    $matches = foreach ($file in $files) {
        Select-String -LiteralPath $file.FullName -Pattern $patterns -CaseSensitive:$false |
            ForEach-Object {
                "{0}:{1}: {2}" -f $file.Name, $_.LineNumber, $_.Line.Trim()
            }
    }
    @(
        "YASWEB DIAGNOSTIC SUMMARY"
        "Directory: $Directory"
        "Generated: $([DateTime]::Now.ToString('o'))"
        "Files:"
        ($files | ForEach-Object { " - {0} ({1} bytes)" -f $_.Name, $_.Length })
        ""
        "Important TRACE / WARN / ERROR entries:"
        $matches
    ) | Set-Content -LiteralPath $OutputPath -Encoding UTF8
    Write-Host "Summary written: $OutputPath"
}

switch ($Action) {
    "Run" {
        Invoke-DiagnosticRun
    }
    "Collect" {
        if ([string]::IsNullOrWhiteSpace($RunDirectory)) {
            $RunDirectory = Get-LatestRunDirectory
        }
        if (-not (Test-Path -LiteralPath $RunDirectory)) {
            throw "Run directory does not exist: $RunDirectory"
        }
        Write-DiagnosticSummary -Directory $RunDirectory
        [void](Export-DiagnosticBundle -Directory $RunDirectory)
    }
    "Analyze" {
        if ([string]::IsNullOrWhiteSpace($RunDirectory)) {
            $RunDirectory = Get-LatestRunDirectory
        }
        if (-not (Test-Path -LiteralPath $RunDirectory)) {
            throw "Run directory does not exist: $RunDirectory"
        }
        Write-DiagnosticSummary -Directory $RunDirectory
    }
}
) { $_ } else { '[ARG_VALUE_REDACTED]' }
        })
        note = "Review report data and HTML snapshots for sensitive business or patient information before sharing."
    } | ConvertTo-Json -Depth 20 | Set-Content -LiteralPath (Join-Path $runDirectory "run.json") -Encoding UTF8

    $summaryPath = Join-Path $runDirectory "summary.txt"
    Write-DiagnosticSummary -Directory $runDirectory -OutputPath $summaryPath
    [void](Export-DiagnosticBundle -Directory $runDirectory)
    Write-Host "Run exit code: $exitCode"
    Write-Host "Run directory: $runDirectory"
}

function Write-DiagnosticSummary {
    param(
        [Parameter(Mandatory = $true)][string]$Directory,
        [string]$OutputPath = (Join-Path $Directory "summary.txt")
    )
    $files = Get-ChildItem -LiteralPath $Directory -File -Recurse |
        Where-Object { $_.Extension -in @(".log", ".txt") }
    $patterns = @(
        "YASWEB HTTP REQUEST",
        "YASWEB HTTP RESPONSE",
        "YASWEB BROWSER NETWORK REQUEST",
        "YASWEB BROWSER NETWORK RESPONSE",
        "YASWEB BROWSER NETWORK RESPONSE BODY",
        "YASWEB.*FAILED",
        "ERROR",
        "WARN",
        "validation"
    )
    $matches = foreach ($file in $files) {
        Select-String -LiteralPath $file.FullName -Pattern $patterns -CaseSensitive:$false |
            ForEach-Object {
                "{0}:{1}: {2}" -f $file.Name, $_.LineNumber, $_.Line.Trim()
            }
    }
    @(
        "YASWEB DIAGNOSTIC SUMMARY"
        "Directory: $Directory"
        "Generated: $([DateTime]::Now.ToString('o'))"
        "Files:"
        ($files | ForEach-Object { " - {0} ({1} bytes)" -f $_.Name, $_.Length })
        ""
        "Important TRACE / WARN / ERROR entries:"
        $matches
    ) | Set-Content -LiteralPath $OutputPath -Encoding UTF8
    Write-Host "Summary written: $OutputPath"
}

switch ($Action) {
    "Run" {
        Invoke-DiagnosticRun
    }
    "Collect" {
        if ([string]::IsNullOrWhiteSpace($RunDirectory)) {
            $RunDirectory = Get-LatestRunDirectory
        }
        if (-not (Test-Path -LiteralPath $RunDirectory)) {
            throw "Run directory does not exist: $RunDirectory"
        }
        Write-DiagnosticSummary -Directory $RunDirectory
        [void](Export-DiagnosticBundle -Directory $RunDirectory)
    }
    "Analyze" {
        if ([string]::IsNullOrWhiteSpace($RunDirectory)) {
            $RunDirectory = Get-LatestRunDirectory
        }
        if (-not (Test-Path -LiteralPath $RunDirectory)) {
            throw "Run directory does not exist: $RunDirectory"
        }
        Write-DiagnosticSummary -Directory $RunDirectory
    }
}
