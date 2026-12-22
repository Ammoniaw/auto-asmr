#requires -Version 5.1
# Exercise the real selector, installation, status and rollback without touching HKLM or audio.
$ErrorActionPreference = 'Stop'
$Target = 'Render'
$DllPath = $PSCommandPath
$errors = $null
$ast = [Management.Automation.Language.Parser]::ParseFile(
    (Join-Path $PSScriptRoot 'Manage-Apo.ps1'), [ref] $null, [ref] $errors)
if ($errors) { throw $errors[0] }
foreach ($statement in $ast.EndBlock.Statements) {
    # Skip the entry point, which opens the machine registry and dispatches the action.
    if ($statement -is [Management.Automation.Language.TryStatementAst]) { break }
    . ([scriptblock]::Create($statement.Extent.Text))
}

class TestKey {
    [hashtable] $Values = @{}
    [string[]] GetValueNames() { return @($this.Values.Keys) }
    [object] GetValue($name) { return $this.Values[$name] }
    [object] GetValue($name, $fallback) {
        if ($this.Values.ContainsKey($name)) { return $this.Values[$name] }
        return $fallback
    }
    [string] GetValueKind($name) {
        if ($this.Values[$name] -is [string[]]) { return 'MultiString' }
        if ($this.Values[$name] -is [string]) { return 'String' }
        return 'DWord'
    }
    [void] SetValue($name, $value, $kind) {
        if ($kind -eq 'MultiString' -and $value -isnot [string[]]) { throw 'Expected string[]' }
        $this.Values[$name] = $value
    }
    [void] DeleteValue($name, $required) { $this.Values.Remove($name) }
    [void] Dispose() {}
    [void] Flush() {}
}

class TestRegistry {
    [hashtable] $Keys = @{}
    [TestKey] OpenSubKey($path) { return $this.Keys[$path] }
    [TestKey] OpenSubKey($path, $write) { return $this.Keys[$path] }
    [TestKey] CreateSubKey($path) {
        if (!$this.Keys[$path]) { $this.Keys[$path] = [TestKey]::new() }
        return $this.Keys[$path]
    }
    [void] DeleteSubKeyTree($path, $required) { $this.Keys.Remove($path) }
}

function Open-EffectSlot($Path) { $registry.OpenSubKey($Path) }
function Get-Config { '()' }
function Get-SourceDll { $DllPath }
function Set-Live($Config) {}
function Get-ControllerStatus {}
function Refresh-ControllerHeartbeat {}
function Get-RuntimeEffect($Id) {
    # Simulate the verification probe only while our component is in the MFX chain.
    $list = Get-RegistryValue $devices[$Id].FxPath $compositeMfx
    if ($failProbe -and $list -contains $clsid) { throw 'Simulated probe error' }
    return [pscustomobject] @{ Effect = $list -contains $clsid }
}
function Register-Apo {
    $registry.CreateSubKey("$comPath\InprocServer32").SetValue('', $installedDll, 'String')
    $registry.CreateSubKey($registrationPath).SetValue('Flags', 14, 'DWord')
    if ($driverChange) { & $driverChange }
}
function Restart-AudioService { throw 'Unexpected service restart' }
function Get-Endpoint($Id, $Role) { $devices[$Id] }
function Get-DefaultEndpoint { $devices[$defaultId] }
function New-TestDevice($Id) {
    $devices[$Id] = [pscustomobject] @{
        Id = $Id
        Active = $true
        FxPath = "Fx-$Id"
        DriverNode = 'driver'
        Combined = $false
        InboxA2dp = $false
    }
    return $registry.CreateSubKey("Fx-$Id").Values
}
function Assert-Equal($Actual, $Expected) {
    if (($Actual -join '|') -cne ($Expected -join '|')) {
        throw "Expected [$Expected], got [$Actual] at $($MyInvocation.Line)"
    }
}
function Assert-Conflict($Reason) {
    $status = Get-Status $device
    Assert-Equal $status.State 'Conflict'
    Assert-Equal $status.ConflictReason $Reason
    try { Get-PlaybackSlot $device; throw 'Unexpected compatible slot' }
    catch {
        if ($_.Exception.Data['ApoExitCode'] -ne 4 -or $_.Exception.Data['ApoConflictReason'] -ne $Reason) { throw }
    }
}
function Install-TestSlot($Expected) {
    Assert-Equal (Get-Status $device).State 'NotInstalled'
    Install-Binding $device -Playback
    Assert-Equal (Get-RegistryValue $bindingPath 'PlaybackSlot') $Expected
    Assert-Equal (Get-Status $device).State 'Ready'
}

$registry = [TestRegistry]::new()
$devices = @{}
$fx = New-TestDevice 'primary'
$device = $devices.primary
$first = '{10000000-0000-0000-0000-000000000001}'
$second = '{10000000-0000-0000-0000-000000000002}'
$installFolder = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString())
$installedDll = Join-Path $installFolder 'test.dll'
try {
    Install-TestSlot 'ScalarEfx'
    Assert-Equal $fx[$scalarEfx] $clsid
    Remove-Binding
    Assert-Equal $fx.Count 0

    $fx[$scalarEfx] = $first
    Install-TestSlot 'CompositeMfx'
    Assert-Equal $fx[$compositeMfx] @($clsid)
    Assert-Equal $fx[$mfxModes] $defaultModes
    Assert-Equal $fx.ContainsKey($efxModes) $false
    Remove-Binding
    Assert-Equal $fx.Count 1
    Assert-Equal $fx[$scalarEfx] $first

    # A driver can supply the same modes we planned to add. Rollback must not remove them.
    $driverChange = { $script:fx[$mfxModes] = [string[]] $defaultModes }
    try { Install-Binding $device -Playback; throw 'Missed concurrent mode change' }
    catch { if ($_.Exception.Data['ApoExitCode'] -ne 13) { throw } }
    $driverChange = $null
    Assert-Equal $fx[$mfxModes] $defaultModes
    Assert-Equal $fx.ContainsKey($compositeMfx) $false

    $fx[$compositeMfx] = [string[]] @($second)
    $fx[$mfxModes] = [string[]] @($defaultModes[0])
    Install-TestSlot 'CompositeMfx'
    Assert-Equal $fx[$compositeMfx] @($second, $clsid)
    Remove-Binding
    Assert-Equal $fx[$compositeMfx] @($second)
    Assert-Equal $fx[$mfxModes] $defaultModes[0]
    $fx.Clear()

    $fx[$compositeEfx] = [string[]] @($first)
    $fx[$efxModes] = [string[]] @($defaultModes[0])
    Install-TestSlot 'CompositeEfx'
    Assert-Equal $fx[$compositeEfx] @($first, $clsid)
    $fx[$compositeEfx] = [string[]] ($fx[$compositeEfx] + $second)
    Remove-Binding
    Assert-Equal $fx[$compositeEfx] @($first, $second)
    Assert-Equal $fx[$efxModes] $defaultModes[0]
    $driverChange = { $script:fx[$compositeEfx] = [string[]] @($second) }
    try { Install-Binding $device -Playback; throw 'Missed concurrent driver change' }
    catch { if ($_.Exception.Data['ApoExitCode'] -ne 13) { throw } }
    $driverChange = $null
    Assert-Equal $fx[$compositeEfx] @($second)
    Assert-Equal (Test-RegistryKey $bindingPath) $false
    Assert-Equal (Test-Path -LiteralPath $installedDll) $false

    $fx[$scalarEfx] = $first
    Assert-Conflict 'MalformedEfx'
    $fx.Remove($scalarEfx)
    $fx[$compositeEfx] = [string[]] @('bad')
    Assert-Conflict 'MalformedEfx'
    $fx[$compositeEfx] = [string[]] @($clsid)
    Assert-Conflict 'ExistingRegistration'
    $fx.Clear()
    $fx[$scalarEfx] = $first
    $fx[$scalarMfx] = $second
    Assert-Conflict 'ExistingEfx'
    $fx.Remove($scalarMfx)
    $fx[$compositeMfx] = [string[]] @($second)
    Assert-Conflict 'ExistingEfx'
    $fx[$mfxModes] = [string[]] @($defaultModes[0], $second)
    Assert-Conflict 'ExistingEfx'
    $fx.Remove($compositeMfx)
    $fx.Remove($mfxModes)
    $fx[$efxModes] = [string[]] @($second)
    Assert-Conflict 'UnsupportedEfxModes'
    $fx.Clear()
    $fx[$legacyLfx] = $first
    Assert-Conflict 'LegacyEffects'
    $fx.Clear()

    $device.Combined = $true
    $fx[$scalarSfx] = $inboxWmSfx
    $fx[$scalarMfx] = $first
    $fx[$mfxModes] = [string[]] @($defaultModes[0])
    Assert-Conflict 'UnsupportedWmMfx'
    $fx[$scalarMfx] = $inboxWmMfx
    Install-TestSlot 'ScalarMfx'
    Assert-Equal $fx[$scalarMfx] $clsid
    Assert-Equal (Get-RegistryValue $settingsPath 'RenderChildClsid') $inboxWmMfx

    $other = New-TestDevice 'other'
    $ExpectedEndpointId = 'other'
    $defaultId = 'other'
    Assert-Equal (Get-Status $devices.other).State 'DefaultChanged'
    $other[$disableSysFx] = 1
    Assert-Equal (Get-Status $devices.other).State 'EnhancementsDisabled'
    $other.Clear()
    $other[$legacyLfx] = $first
    Assert-Equal (Get-Status $devices.other).ConflictReason 'LegacyEffects'
    try { Start-Playback $devices.other; throw 'Switched to an incompatible endpoint' }
    catch { if ($_.Exception.Data['ApoConflictReason'] -ne 'LegacyEffects') { throw } }
    Assert-Equal (Get-Status $device).State 'Ready'
    $other.Clear()
    $other[$scalarEfx] = $first
    Start-Playback $devices.other
    Assert-Equal $fx[$scalarMfx] $inboxWmMfx
    Assert-Equal $fx[$scalarSfx] $inboxWmSfx
    Assert-Equal (Get-Status $devices.other).State 'Ready'
    Assert-Equal $other[$compositeMfx] @($clsid)
    Assert-Equal (Get-RegistryValue $settingsPath 'RenderChildClsid') $null
    Stop-Playback

    $driverChange = { $script:defaultId = 'primary' }
    try { Start-Playback $devices.other; throw 'Missed default device change' }
    catch { if ($_.Exception.Data['ApoExitCode'] -ne 11) { throw } }
    Assert-Equal (Get-Status $device).State 'NotInstalled'
    Assert-Equal $other.Count 1
    $driverChange = $null
    $defaultId = 'other'
    $failProbe = $true
    try { Start-Playback $devices.other; throw 'Expected failed verification' }
    catch { if ($_.Exception.Message -ne 'Simulated probe error') { throw } }
    Assert-Equal (Get-Status $devices.other).State 'NotInstalled'
    Assert-Equal $other.Count 1
    Assert-Equal $other[$scalarEfx] $first
    Write-Output 'Passed: playback slot selection, binding, conflicts, rollback and device changes'
} finally {
    [IO.File]::Delete($installedDll)
    if ([IO.Directory]::Exists($installFolder)) { [IO.Directory]::Delete($installFolder) }
}
