#requires -Version 5.1
# Run without elevation. Exercise Windows file sharing with a temporary file only.
$ErrorActionPreference = 'Stop'
$errors = $null
$ast = [Management.Automation.Language.Parser]::ParseFile(
    (Join-Path $PSScriptRoot 'Manage-Apo.ps1'), [ref] $null, [ref] $errors)
if ($errors) { throw $errors[0] }
foreach ($statement in $ast.EndBlock.Statements) {
    if ($statement -is [Management.Automation.Language.FunctionDefinitionAst] -and
        $statement.Name -in @('Complete-Removal', 'Stop-Action')) {
        . ([scriptblock]::Create($statement.Extent.Text))
    }
}

$bindingPath = 'Capture'
$registry = [pscustomobject] @{ Bound = $true }
$registry | Add-Member ScriptMethod DeleteSubKeyTree {
    param($path, $throwOnMissing)
    if ($path -ne $bindingPath -or [IO.File]::Exists($installedDll)) { throw 'Premature cleanup' }
    $this.Bound = $false
}
function Restart-AudioService {
    $script:restarts++
    if ($releaseOnRestart) { $handle.Dispose() }
}

foreach ($mode in 'Free', 'ReleaseOnRestart', 'StillLocked') {
    $installedDll = [IO.Path]::GetTempFileName()
    $registry.Bound = $true
    $restarts = 0
    $releaseOnRestart = $mode -eq 'ReleaseOnRestart'
    $handle = $null
    try {
        if ($mode -ne 'Free') { $handle = [IO.File]::OpenRead($installedDll) }
        try { Complete-Removal }
        catch {
            if ($mode -ne 'StillLocked' -or $_.Exception.Data['ApoExitCode'] -ne 10) { throw }
            if (-not $registry.Bound) { throw 'Lost the binding on failure' }
            $handle.Dispose()
            Complete-Removal
        }
        if ($registry.Bound -or $restarts -ne [int]($mode -ne 'Free')) { throw "Failed: $mode" }
        Write-Output "Passed: $mode"
    } finally {
        if ($handle) { $handle.Dispose() }
        [IO.File]::Delete($installedDll)
    }
}
