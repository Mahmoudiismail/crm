param(
    [string]$DashboardPath,
    [string]$OutputDir,
    [string]$MappingFile
)

$ErrorActionPreference = "Stop"

function ConvertTo-ExcelCompatiblePath {
    param([string]$Path)
    if ([string]::IsNullOrWhiteSpace($Path)) { return $Path }
    if ($Path.StartsWith('\\?\', [System.StringComparison]::OrdinalIgnoreCase)) { return $Path.Substring(4) }
    return $Path
}

$dashboardPath = ConvertTo-ExcelCompatiblePath $DashboardPath
$outDir = ConvertTo-ExcelCompatiblePath $OutputDir
$mappingFile = ConvertTo-ExcelCompatiblePath $MappingFile

if (-not (Test-Path -LiteralPath $outDir)) {
    New-Item -ItemType Directory -Path $outDir -Force | Out-Null
}

function Write-Log {
    param([string]$message)
    $timestamp = (Get-Date).ToString("HH:mm:ss.fff")
    Write-Output "TRACE: [$timestamp] $message"
}

if (-not ("OpdMatrixSlicer" -as [type])) {
    Add-Type -TypeDefinition @"
using System;
using System.Collections.Generic;

public static class OpdMatrixSlicer
{
    public static Array Slice(object sourceObj, IList<int> rowIndexes, int colCount)
    {
        int outRows = rowIndexes.Count;
        Array dest = Array.CreateInstance(
            typeof(object),
            new int[] { outRows, colCount },
            new int[] { 1, 1 }
        );

        Array src = sourceObj as Array;
        if (src != null && src.Rank == 2)
        {
            for (int i = 0; i < outRows; i++)
            {
                int srcRow = rowIndexes[i];
                int dstRow = i + 1;
                for (int c = 1; c <= colCount; c++)
                {
                    dest.SetValue(src.GetValue(srcRow, c), dstRow, c);
                }
            }
        }
        else
        {
            for (int i = 0; i < outRows; i++)
            {
                int dstRow = i + 1;
                for (int c = 1; c <= colCount; c++)
                {
                    dest.SetValue(sourceObj, dstRow, c);
                }
            }
        }
        return dest;
    }
}
"@
}

function Reset-OpdReportOnce {
    param(
        $Worksheet,
        [int]$HeaderRow,
        [int]$StartRow,
        [int]$LastRow,
        [int]$KeepLastCol
    )
    if ($Worksheet.AutoFilterMode) {
        try { $Worksheet.AutoFilterMode = $false } catch {}
    }

    # Resize any ListObject down to header + 1 empty row so its name and structure stay intact
    foreach ($lo in $Worksheet.ListObjects) {
        try {
            if ($lo.Range.Row -le $StartRow) {
                $loStartCol = $lo.Range.Column
                $loEndCol = [Math]::Max($KeepLastCol, ($lo.Range.Column + $lo.Range.Columns.Count - 1))
                $minRange = $Worksheet.Range(
                    $Worksheet.Cells.Item($HeaderRow, $loStartCol),
                    $Worksheet.Cells.Item($StartRow, $loEndCol)
                )
                $lo.Resize($minRange)
                [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($minRange)
            }
        } catch {
            Write-Log "  -> ListObject '$($lo.Name)' initial resize note: $_"
        }
    }

    $usedRange = $Worksheet.UsedRange
    $usedLastRow = $usedRange.Row + $usedRange.Rows.Count - 1
    $usedLastCol = $usedRange.Column + $usedRange.Columns.Count - 1

    $lastCellRow = 0
    $lastCellCol = 0
    try {
        $lastCell = $Worksheet.Cells.SpecialCells(11) # xlCellTypeLastCell
        if ($null -ne $lastCell) {
            $lastCellRow = $lastCell.Row
            $lastCellCol = $lastCell.Column
            [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($lastCell)
        }
    } catch {}

    # Clear the single remaining data row (keeps table alive) and delete everything below it
    $firstDataRow = $Worksheet.Range(
        $Worksheet.Cells.Item($StartRow, 1),
        $Worksheet.Cells.Item($StartRow, $KeepLastCol)
    )
    $firstDataRow.ClearContents()
    [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($firstDataRow)

    $deleteRowStart = $StartRow + 1
    $deleteRowEnd = [Math]::Max($LastRow, [Math]::Max($usedLastRow, $lastCellRow))
    if ($deleteRowEnd -ge $deleteRowStart) {
        $extraRows = $Worksheet.Range(
            $Worksheet.Cells.Item($deleteRowStart, 1),
            $Worksheet.Cells.Item($deleteRowEnd, 1)
        ).EntireRow
        $extraRows.Clear()
        $extraRows.Delete()
        [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($extraRows)
    }

    $deleteColStart = $KeepLastCol + 1
    $deleteColEnd = [Math]::Max($usedLastCol, $lastCellCol)
    if ($deleteColEnd -ge $deleteColStart) {
        $extraCols = $Worksheet.Range(
            $Worksheet.Cells.Item(1, $deleteColStart),
            $Worksheet.Cells.Item(1, $deleteColEnd)
        ).EntireColumn
        $extraCols.Clear()
        $extraCols.Delete()
        [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($extraCols)
    }

    $null = $Worksheet.UsedRange
    [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($usedRange)
}

$scriptTimer = [System.Diagnostics.Stopwatch]::StartNew()

Write-Log "Starting Excel COM Object..."
$comTimer = [System.Diagnostics.Stopwatch]::StartNew()
$Excel = New-Object -ComObject Excel.Application
$Excel.Visible = $false
$Excel.DisplayAlerts = $false
$Excel.ScreenUpdating = $false
$Excel.EnableEvents = $false
$Excel.AskToUpdateLinks = $false
$comTimer.Stop()
Write-Log "Excel COM Object launched in $($comTimer.ElapsedMilliseconds) ms"

$originalCalculation = $null
$processId = $null
$Workbook = $null
$Sheet = $null
$sourceRange = $null
$destinationRange = $null
$CoverSheet = $null
$opdTables = @()
$target = $null

try {
    try {
        [int]$handle = $Excel.Hwnd
        $processId = (Get-Process -Name "EXCEL" -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowHandle -eq $handle } | Select-Object -First 1).Id
    } catch {}
    if (-not $processId) {
        $processId = (Get-Process -Name "EXCEL" -ErrorAction SilentlyContinue | Sort-Object StartTime -Descending | Select-Object -First 1).Id
    }

    Write-Log "Loading chair mapping from $mappingFile..."
    $mappingJson = Get-Content -LiteralPath $mappingFile -Raw -Encoding UTF8 | ConvertFrom-Json
    $mappingHash = @{}
    foreach ($property in $mappingJson.PSObject.Properties) {
        $mappingHash[$property.Name.Trim().ToUpper()] = $property.Value.ToString().Trim()
    }
    Write-Log "Loaded $($mappingHash.Count) chair mapping rules"

    Write-Log "Opening master workbook (Read-Only) at: $dashboardPath"
    $openTimer = [System.Diagnostics.Stopwatch]::StartNew()
    $Workbook = $Excel.Workbooks.Open($dashboardPath, 0, $true) # UpdateLinks=0, ReadOnly=$true
    $openTimer.Stop()
    Write-Log "Master workbook opened in $($openTimer.ElapsedMilliseconds) ms"

    try {
        $originalCalculation = $Excel.Calculation
        $Excel.Calculation = -4135 # xlCalculationManual
        $Excel.CalculateBeforeSave = $false
    } catch {}

    foreach ($ws in $Workbook.Worksheets) {
        if ($ws.Name -eq "OPD Report") {
            $Sheet = $ws
            break
        }
    }
    if (-not $Sheet) {
        throw "Worksheet 'OPD Report' not found in $dashboardPath"
    }

    $headerRow = -1
    $deptCol = -1
    $headerValues = $Sheet.Range($Sheet.Cells.Item(1, 1), $Sheet.Cells.Item(20, 50)).Value2
    for ($r = 1; $r -le 20 -and $deptCol -eq -1; $r++) {
        for ($c = 1; $c -le 50; $c++) {
            $cellVal = [string]$headerValues[$r, $c]
            if ($cellVal -and $cellVal.Trim().ToUpper() -eq "DEPT") {
                $headerRow = $r
                $deptCol = $c
                break
            }
        }
    }
    if ($deptCol -eq -1) {
        throw "Could not find 'DEPT' column in 'OPD Report' sheet."
    }
    Write-Log "DEPT column found at index: $deptCol (Header Row: $headerRow)"

    $foundCell = $Sheet.Cells.Find("*", $Sheet.Cells.Item(1, 1), -4163, 2, 1, 2)
    if ($null -ne $foundCell) {
        $lastRow = $foundCell.Row
        [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($foundCell)
    } else {
        $lastRow = $Sheet.Cells.SpecialCells(11).Row
    }

    $foundColCell = $Sheet.Cells.Find("*", $Sheet.Cells.Item(1, 1), -4163, 2, 2, 2)
    if ($null -ne $foundColCell) {
        $actualLastCol = [Math]::Max($deptCol, $foundColCell.Column)
        [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($foundColCell)
    } else {
        $actualLastCol = $Sheet.UsedRange.Columns.Count
    }

    Write-Log "Total data rows in OPD Report: $lastRow (Actual last col: $actualLastCol)"

    $startRow = $headerRow + 1
    $usedColumnCount = $actualLastCol

    Write-Log "Reading OPD Report data once..."
    $readTimer = [System.Diagnostics.Stopwatch]::StartNew()
    $sourceRange = $Sheet.Range(
        $Sheet.Cells.Item($startRow, 1),
        $Sheet.Cells.Item($lastRow, $usedColumnCount)
    )
    $sourceValues = $sourceRange.Value2
    [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($sourceRange)
    $sourceRange = $null
    $readTimer.Stop()
    Write-Log "  -> Read source data in $($readTimer.ElapsedMilliseconds) ms"

    $targetRowsMap = @{}
    $rowCount = [Math]::Max(0, ($lastRow - $startRow + 1))
    $is2DArray = ($sourceValues -is [System.Array]) -and ($sourceValues.Rank -eq 2)

    for ($r = 1; $r -le $rowCount; $r++) {
        $val = if ($is2DArray) { [string]$sourceValues[$r, $deptCol] } else { [string]$sourceValues }
        if ([string]::IsNullOrWhiteSpace($val)) { continue }
        if ($val -ne $val.Trim()) { continue }

        $deptVal = $val.Trim().ToUpper()
        $targetChair = if ($mappingHash.ContainsKey($deptVal)) { $mappingHash[$deptVal] } else { "OTHERS" }

        if (-not $targetRowsMap.ContainsKey($targetChair)) {
            $targetRowsMap[$targetChair] = [System.Collections.Generic.List[int]]::new()
        }
        $targetRowsMap[$targetChair].Add($r)
    }

    if ($targetRowsMap.Count -eq 0) { throw "No department values found; no output files generated" }
    Write-Log "Grouped $rowCount source rows into $($targetRowsMap.Count) output groups"

    # Clean OPD Report once in memory (no temp file needed)
    $cleanTimer = [System.Diagnostics.Stopwatch]::StartNew()
    Reset-OpdReportOnce -Worksheet $Sheet -HeaderRow $headerRow -StartRow $startRow -LastRow $lastRow -KeepLastCol $usedColumnCount
    $cleanTimer.Stop()
    Write-Log "In-memory worksheet cleaned in $($cleanTimer.ElapsedMilliseconds) ms"

    # Cache table metadata on OPD Report once (preserving original table names)
    foreach ($lo in $Sheet.ListObjects) {
        if ($lo.Range.Row -le $startRow) {
            $opdTables += [PSCustomObject]@{
                Table    = $lo
                StartCol = $lo.Range.Column
                EndCol   = [Math]::Max($usedColumnCount, ($lo.Range.Column + $lo.Range.Columns.Count - 1))
            }
        }
    }

    # Ensure PivotCaches drop items from previous groups on refresh
    foreach ($pc in $Workbook.PivotCaches()) {
        try { $pc.MissingItemsLimit = 0 } catch {}
        try { [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($pc) } catch {}
    }

    # Activate Cover and hide tabs once; stays active for all SaveCopyAs calls
    foreach ($ws in $Workbook.Worksheets) {
        if ($ws.Name -eq "Cover") {
            $CoverSheet = $ws
            $Workbook.Activate()
            $CoverSheet.Activate()
            try {
                $Workbook.Windows.Item(1).DisplayWorkbookTabs = $false
            } catch {
                try { $Excel.ActiveWindow.DisplayWorkbookTabs = $false } catch {}
            }
            Write-Log "Activated Cover and hid worksheet tabs once for all outputs"
            break
        }
    }

    # Sort smallest -> largest so each write overwrites 100% of prior rows with zero row deletion
    $sortedTargets = $targetRowsMap.Keys | Sort-Object { $targetRowsMap[$_].Count }
    $currentTableLastRow = $startRow

    foreach ($target in $sortedTargets) {
        $deptTimer = [System.Diagnostics.Stopwatch]::StartNew()
        $sourceRowIndexes = $targetRowsMap[$target]
        $copiedRows = $sourceRowIndexes.Count
        if ($copiedRows -le 0) { continue }

        $finalLastRow = $startRow + $copiedRows - 1

        $transferTimer = [System.Diagnostics.Stopwatch]::StartNew()
        $outputValues = [OpdMatrixSlicer]::Slice($sourceValues, $sourceRowIndexes, $usedColumnCount)

        $destinationRange = $Sheet.Range(
            $Sheet.Cells.Item($startRow, 1),
            $Sheet.Cells.Item($finalLastRow, $usedColumnCount)
        )
        $destinationRange.Value2 = $outputValues
        [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($destinationRange)
        $destinationRange = $null

        if ($finalLastRow -ne $currentTableLastRow) {
            foreach ($tblInfo in $opdTables) {
                try {
                    $newTableRange = $Sheet.Range(
                        $Sheet.Cells.Item($headerRow, $tblInfo.StartCol),
                        $Sheet.Cells.Item($finalLastRow, $tblInfo.EndCol)
                    )
                    $tblInfo.Table.Resize($newTableRange)
                    [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($newTableRange)
                } catch {
                    Write-Log "  -> ListObject '$($tblInfo.Table.Name)' resize note: $_"
                }
            }
            $currentTableLastRow = $finalLastRow
        }
        $transferTimer.Stop()

        $refreshTimer = [System.Diagnostics.Stopwatch]::StartNew()
        $Workbook.RefreshAll()
        $Excel.CalculateUntilAsyncQueriesDone()
        $refreshTimer.Stop()

        $saveTimer = [System.Diagnostics.Stopwatch]::StartNew()
        $targetPath = Join-Path $outDir "${target}.xlsm"
        if (Test-Path -LiteralPath $targetPath) {
            Remove-Item -LiteralPath $targetPath -Force -ErrorAction SilentlyContinue
        }
        $Workbook.SaveCopyAs($targetPath)
        $saveTimer.Stop()

        $deptTimer.Stop()
        Write-Log "  => ${target} ($copiedRows rows): write=$($transferTimer.ElapsedMilliseconds)ms, refresh=$($refreshTimer.ElapsedMilliseconds)ms, save=$($saveTimer.ElapsedMilliseconds)ms, total=$($deptTimer.ElapsedMilliseconds)ms"
    }

    $Workbook.Close($false)
    $scriptTimer.Stop()
    Write-Log "SUCCESS: All $($targetRowsMap.Count) departments processed in $($scriptTimer.Elapsed.TotalSeconds) seconds!"

} catch {
    Write-Error "Failed to process dashboard (target: ${target}): $_"
    if ($Workbook) { try { $Workbook.Close($false) } catch {} }
    [System.Environment]::ExitCode = 1
} finally {
    Write-Log "Cleaning up Excel COM objects..."
    foreach ($tblInfo in $opdTables) {
        if ($tblInfo.Table) {
            try { [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($tblInfo.Table) } catch {}
        }
    }

    foreach ($comObj in @($CoverSheet, $destinationRange, $sourceRange, $Sheet, $Workbook)) {
        if ($comObj) {
            try { [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($comObj) } catch {}
        }
    }

    if ($Excel) {
        try {
            $Excel.ScreenUpdating = $true
            $Excel.EnableEvents = $true
            $Excel.DisplayAlerts = $true
            if ($null -ne $originalCalculation) {
                try { $Excel.Calculation = $originalCalculation } catch {}
            }
        } catch {}
        try { $Excel.Quit() } catch {}
        try { [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($Excel) } catch {}
        $Excel = $null
    }

    [System.GC]::Collect()
    [System.GC]::WaitForPendingFinalizers()

    if ($processId) {
        try {
            $proc = Get-Process -Id $processId -ErrorAction SilentlyContinue
            if ($proc -and $proc.ProcessName -eq "EXCEL") {
                $proc.Kill()
            }
        } catch {}
    }
}