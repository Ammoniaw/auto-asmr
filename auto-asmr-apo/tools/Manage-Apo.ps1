#requires -Version 5.1
[CmdletBinding()]
param(
    [ValidateSet('Status', 'Probe', 'Start', 'Stop', 'Install', 'Update', 'Remove', 'Repair')]
    [string] $Action = 'Status',
    [Parameter(Mandatory)]
    [ValidateSet('Capture', 'Render')]
    [string] $Target,
    [string] $EndpointId,
    [string] $ExpectedEndpointId,
    [string] $DllPath,
    [string] $ConfigBase64,
    [string] $ControllerSid,
    [uint32] $ControllerPid,
    [uint64] $ControllerCreation,
    [switch] $Json
)

$ErrorActionPreference = 'Stop'
$Target = if ($Target -eq 'Capture') { 'Capture' } else { 'Render' }
if (-not $DllPath) { $DllPath = Join-Path $PSScriptRoot 'auto_asmr_apo.dll' }
$utf8 = [System.Text.UTF8Encoding]::new($false, $true)
if ($Json) { [Console]::OutputEncoding = $utf8 }

$clsid = if ($Target -eq 'Capture') { '{6CBE7348-2056-4C30-9130-C2A382F9E8A1}' }
else { '{6CBE7348-2056-4C30-9130-C2A382F9E8A2}' }
$friendlyName = "auto-asmr $Target MFX"
$settingsPath = 'SOFTWARE\auto-asmr\APO'
$livePath = "$settingsPath\${Target}Live"
$bindingPath = "$settingsPath\$Target"
$configName = $Target + 'Config'
$comPath = "SOFTWARE\Classes\CLSID\$clsid"
$registrationPath = "SOFTWARE\Classes\AudioEngine\AudioProcessingObjects\$clsid"
$endpointRoot = "SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\$Target"
$effectPrefix = '{d04e05a6-594b-4fb6-a80d-01af5eed7d1d}'
$effectAssociation = "$effectPrefix,0"
$legacyLfx = "$effectPrefix,1"
$anyNode = '{00000000-0000-0000-0000-000000000000}'
$scalarSfx = "$effectPrefix,5"
$scalarMfx = "$effectPrefix,6"
$scalarEfx = "$effectPrefix,7"
$compositeSfx = "$effectPrefix,13"
$compositeMfx = "$effectPrefix,14"
$compositeEfx = "$effectPrefix,15"
$mfxModes = '{d3993a3f-99c2-4402-b5ec-a92a0367664b},6'
$efxModes = '{d3993a3f-99c2-4402-b5ec-a92a0367664b},7'
$inboxWmSfx = '{C9453E73-8C5C-4463-9984-AF8BAB2F5447}'
$inboxWmMfx = '{13AB3EBD-137E-4903-9D89-60BE8277FD17}'
$disableSysFx = '{1da5d803-d492-4edd-8c23-e0c0ffee7f0e},5'
$formFactor = '{1da5d803-d492-4edd-8c23-e0c0ffee7f0e},0'
$digitalAudioDisplayDevice = 9
$endpointNameProperty = '{a45c254e-df1c-4efd-8020-67d146a850e0},2'
$driverNameProperty = '{b3f8fa53-0004-438e-9003-51a46e139bfc},6'
$defaultModes = @('{C18E2F7E-933D-4965-B7D1-1EEF228D2AF3}')
if ($Target -eq 'Capture') {
    $defaultModes += '{98951333-B9CD-48B1-A0A3-FF40682D73F7}' # Communications
} else {
    $defaultModes += '{4780004E-7133-41D8-8C74-660DADD2C0EE}' # Media
}

$programFiles = [Environment]::GetFolderPath([Environment+SpecialFolder]::ProgramFiles)
$installFolder = Join-Path $programFiles 'auto-asmr\APO'
$installedDll = Join-Path $installFolder "$Target.dll"

function Stop-Action([int] $Code, [string] $Message, [string] $ConflictReason) {
    $failure = [InvalidOperationException]::new($Message)
    $failure.Data['ApoExitCode'] = $Code
    if ($ConflictReason) { $failure.Data['ApoConflictReason'] = $ConflictReason }
    throw $failure
}

function Get-RegistryValue([string] $Path, [string] $Name) {
    $key = $registry.OpenSubKey($Path)
    if ($null -eq $key) { return }
    try {
        $value = $key.GetValue($Name)
        if ($null -ne $value) { return ,$value }
    }
    finally { $key.Dispose() }
}

function Test-RegistryKey([string] $Path) {
    $key = $registry.OpenSubKey($Path)
    if ($null -eq $key) { return $false }
    $key.Dispose()
    return $true
}

function Initialize-AudioInterop {
    if (-not ('AutoAsmr.ApoEndpoints' -as [type])) {
        Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;

namespace AutoAsmr {
    [Guid("BCDE0395-E52F-467C-8E3D-C4579291692E"), ComImport]
    class DeviceEnumerator {}

    [Guid("A95664D2-9614-4F35-A746-DE8DB63617E6"),
     InterfaceType(ComInterfaceType.InterfaceIsIUnknown), ComImport]
    interface IDeviceEnumerator {
        void EnumAudioEndpoints(int flow, uint mask, out IntPtr collection);
        [PreserveSig] int GetDefaultAudioEndpoint(int flow, int role, out IDevice device);
        void GetDevice([MarshalAs(UnmanagedType.LPWStr)] string id, out IDevice device);
    }

    [Guid("D666063F-1587-4E43-81F1-B948E807363F"),
     InterfaceType(ComInterfaceType.InterfaceIsIUnknown), ComImport]
    interface IDevice {
        void Activate(ref Guid iid, uint context, IntPtr parameters,
            [MarshalAs(UnmanagedType.IUnknown)] out object result);
        void OpenPropertyStore(int access, out IntPtr store);
        void GetId([MarshalAs(UnmanagedType.LPWStr)] out string id);
    }

    // IAudioClient2 begins with the IAudioClient vtable in this order.
    [Guid("726778CD-F60A-4EDA-82DE-E47610CD78AA"),
     InterfaceType(ComInterfaceType.InterfaceIsIUnknown), ComImport]
    interface IAudioClient2 {
        void Initialize(int shareMode, uint flags, long duration, long period, IntPtr format, IntPtr session);
        void GetBufferSize(out uint frames);
        void GetStreamLatency(out long latency);
        void GetCurrentPadding(out uint frames);
        void IsFormatSupported(int shareMode, IntPtr format, out IntPtr closest);
        void GetMixFormat(out IntPtr format);
        void GetDevicePeriod(out long normal, out long minimum);
        void Start();
        void Stop();
        void Reset();
        void SetEventHandle(IntPtr handle);
        void GetService(ref Guid iid, [MarshalAs(UnmanagedType.IUnknown)] out object service);
        void IsOffloadCapable(int category, out int capable);
        void SetClientProperties(ref AudioClientProperties properties);
    }

    [StructLayout(LayoutKind.Sequential)]
    struct AudioClientProperties {
        public uint Size;
        public int IsOffload;
        public int Category;
        public int Options;
    }

    [Guid("4460B3AE-4B44-4527-8676-7548A8ACD260"),
     InterfaceType(ComInterfaceType.InterfaceIsIUnknown), ComImport]
    interface IAudioEffectsManager {
        void RegisterAudioEffectsChangedNotificationCallback(IntPtr callback);
        void UnregisterAudioEffectsChangedNotificationCallback(IntPtr callback);
        void GetAudioEffects(out IntPtr effects, out uint count);
    }

    [StructLayout(LayoutKind.Sequential)]
    struct AudioEffect {
        public Guid Id;
        public int CanSetState;
        public int State;
    }

    public static class ApoEndpoints {
        [DllImport("kernel32.dll")]
        static extern IntPtr OpenProcess(uint access, bool inherit, uint processId);

        [DllImport("kernel32.dll")]
        static extern bool CloseHandle(IntPtr handle);

        [DllImport("kernel32.dll")]
        static extern uint WaitForSingleObject(IntPtr handle, uint milliseconds);

        [DllImport("kernel32.dll")]
        static extern bool GetProcessTimes(IntPtr process, out ulong creation,
            out ulong exit, out ulong kernel, out ulong user);

        [DllImport("kernel32.dll")]
        public static extern ulong GetTickCount64();

        public static bool IsControllerRunning(uint processId, ulong expectedCreation) {
            if (processId == 0 || expectedCreation == 0) return false;
            IntPtr process = OpenProcess(0x00101000, false, processId);
            if (process == IntPtr.Zero) return false;
            try {
                ulong creation, exit, kernel, user;
                return WaitForSingleObject(process, 0) == 258 &&
                    GetProcessTimes(process, out creation, out exit, out kernel, out user) &&
                    creation == expectedCreation;
            } finally { CloseHandle(process); }
        }

        public static string GetDefaultId(bool capture, int role) {
            IDeviceEnumerator enumerator = (IDeviceEnumerator)new DeviceEnumerator();
            try {
                IDevice device;
                int hr = enumerator.GetDefaultAudioEndpoint(capture ? 1 : 0, role, out device);
                if (hr == unchecked((int)0x80070490)) return null;
                Marshal.ThrowExceptionForHR(hr);
                try {
                    string id;
                    device.GetId(out id);
                    return id;
                } finally {
                    Marshal.ReleaseComObject(device);
                }
            } finally {
                Marshal.ReleaseComObject(enumerator);
            }
        }

        public static bool ProbeEffect(string id, Guid effectId, int category,
                out int channels, out string error) {
            IDeviceEnumerator enumerator = null;
            IDevice device = null;
            object clientObject = null;
            object managerObject = null;
            IntPtr format = IntPtr.Zero;
            IntPtr effects = IntPtr.Zero;
            string stage = "GetDevice";
            channels = 0;
            error = null;
            try {
                enumerator = (IDeviceEnumerator)new DeviceEnumerator();
                enumerator.GetDevice(id, out device);
                stage = "Activate IAudioClient2";
                const uint ClsctxAll = 23;
                Guid clientId = typeof(IAudioClient2).GUID;
                device.Activate(ref clientId, ClsctxAll, IntPtr.Zero, out clientObject);
                IAudioClient2 client = (IAudioClient2)clientObject;
                if (category != 0) {
                    stage = "SetClientProperties";
                    var properties = new AudioClientProperties {
                        Size = (uint)Marshal.SizeOf(typeof(AudioClientProperties)),
                        Category = category
                    };
                    client.SetClientProperties(ref properties);
                }
                stage = "GetMixFormat";
                client.GetMixFormat(out format);
                channels = (ushort)Marshal.ReadInt16(format, 2); // WAVEFORMATEX.nChannels
                stage = "Initialize shared audio client";
                // Initialize for effect discovery only. This stream is never started.
                client.Initialize(0, 0, 2000000, 0, format, IntPtr.Zero);
                stage = "GetService IAudioEffectsManager";
                Guid managerId = typeof(IAudioEffectsManager).GUID;
                client.GetService(ref managerId, out managerObject);
                IAudioEffectsManager manager = (IAudioEffectsManager)managerObject;
                stage = "GetAudioEffects";
                uint count;
                manager.GetAudioEffects(out effects, out count);
                int entrySize = Marshal.SizeOf(typeof(AudioEffect));
                const int EffectOn = 1;
                for (uint i = 0; i < count; ++i) {
                    IntPtr entry = IntPtr.Add(effects, checked((int)i * entrySize));
                    AudioEffect effect = (AudioEffect)Marshal.PtrToStructure(entry, typeof(AudioEffect));
                    if (effect.Id == effectId && effect.State == EffectOn) return true;
                }
                return false;
            } catch (Exception failure) {
                error = String.Format("{0} (0x{1:X8}): {2}", stage, failure.HResult, failure.Message);
                return false;
            } finally {
                Marshal.FreeCoTaskMem(effects);
                Marshal.FreeCoTaskMem(format);
                if (managerObject != null) Marshal.ReleaseComObject(managerObject);
                if (clientObject != null) Marshal.ReleaseComObject(clientObject);
                if (device != null) Marshal.ReleaseComObject(device);
                if (enumerator != null) Marshal.ReleaseComObject(enumerator);
            }
        }
    }
}
"@
    }
}

function Get-DefaultEndpoint {
    Initialize-AudioInterop
    if ($Target -eq 'Capture') {
        $id = [AutoAsmr.ApoEndpoints]::GetDefaultId($true, 2)
        if ($id) { return Get-Endpoint $id 'Communications' }
    }
    $id = [AutoAsmr.ApoEndpoints]::GetDefaultId(($Target -eq 'Capture'), 0)
    if ($id) { return Get-Endpoint $id 'Console' }
}

function Get-Endpoint([string] $Id, [string] $Role) {
    $flow = if ($Target -eq 'Capture') { 1 } else { 0 }
    if ($Id -notmatch "^\{0\.0\.$flow\.00000000\}\.(\{[0-9a-f-]{36}\})$") {
        Stop-Action 3 "The endpoint ID does not belong to a $Target device."
    }
    $deviceGuid = [guid]::Parse($Matches[1]).ToString('B')
    $path = "$endpointRoot\$deviceGuid"
    $name = Get-RegistryValue "$path\Properties" $endpointNameProperty
    $driver = Get-RegistryValue "$path\Properties" $driverNameProperty
    $enumerator = Get-RegistryValue "$path\Properties" '{a45c254e-df1c-4efd-8020-67d146a850e0},24'
    $driverInf = Get-RegistryValue "$path\Properties" '{a8b865dd-2e3d-4094-ad97-e593a70c75d6},5'
    $driverSection = Get-RegistryValue "$path\Properties" '{a8b865dd-2e3d-4094-ad97-e593a70c75d6},6'
    $hardwareId = Get-RegistryValue "$path\Properties" '{a8b865dd-2e3d-4094-ad97-e593a70c75d6},8'
    $driverNode = Get-RegistryValue "$path\Properties" '{83da6326-97a6-4088-9453-a1923f573b29},3'
    $combinedDevice = Get-RegistryValue "$path\Properties" '{b3f8fa53-0004-438e-9003-51a46e139bfc},41'
    # VB-CABLE recording endpoints can use the regular capture effect slot, even after renaming.
    $vbCableCapture = $Target -eq 'Capture' -and $hardwareId -in @('VBAudioVACWDM', 'VBAudioVACAWDM')
    return [pscustomobject]@{
        Id = $Id
        Role = $Role
        Name = $name
        FxPath = "$path\FxProperties"
        Active = (Get-RegistryValue $path 'DeviceState') -eq 1
        LegacyCableCapture = $vbCableCapture -and $hardwareId -eq 'VBAudioVACAWDM' -and
            $driverNode -like '*:1.0.3.5:VBAudioVACAWDM'
        BlockedVirtual = -not $vbCableCapture -and
            "$name $driver" -match '(VB-Audio|VB-CABLE|CABLE (Output|Input)|VoiceMeeter|Virtual Audio|Virtual Cable|Virtual Microphone|Loopback)'
        InboxA2dp = $Target -eq 'Render' -and $enumerator -eq 'BTHENUM' -and
            $driverInf -eq 'microsoft_bluetooth_a2dp_src.inf' -and $driverSection -eq 'BthA2dpSrc' -and
            $hardwareId -eq 'BTHENUM\{0000110b-0000-1000-8000-00805f9b34fb}' -and [bool] $driverNode
        NvidiaDisplayAudio = $Target -eq 'Render' -and $enumerator -eq 'HDAUDIO' -and
            $hardwareId -match '^HDAUDIO\\FUNC_01&VEN_10DE&DEV_[0-9A-F]{4}(?:&|$)' -and
            (Get-RegistryValue "$path\Properties" $formFactor) -eq $digitalAudioDisplayDevice -and
            [bool] $driverNode
        InboxHdAudio = $Target -eq 'Render' -and $enumerator -eq 'HDAUDIO' -and
            $driverInf -eq 'hdaudio.inf' -and [bool] $driverNode
        DriverNode = $driverNode
        Combined = [bool] $combinedDevice
    }
}

function Get-EffectSlot($Endpoint) {
    $key = $registry.OpenSubKey($Endpoint.FxPath)
    if ($null -eq $key) {
        return [pscustomobject]@{ Exists = $false; Disabled = $false; Conflict = $false; HasModes = $false; HasEffects = $false; Effects = @(); Modes = @() }
    }
    try {
        $names = $key.GetValueNames()
        $hasLegacy = ($names -contains "$effectPrefix,1") -or ($names -contains "$effectPrefix,2")
        $hasScalar = $names -contains $scalarMfx
        $hasModes = $names -contains $mfxModes
        $hasEffects = $names -contains $compositeMfx
        $modes = $key.GetValue($mfxModes, [string[]]@())
        $effects = $key.GetValue($compositeMfx, [string[]]@())
        $scalar = if ($hasScalar -and $key.GetValueKind($scalarMfx) -eq 'String') { $key.GetValue($scalarMfx) }
        $migrate = $Endpoint.InboxA2dp -and $scalar -eq $inboxWmMfx -and -not $hasEffects -and
            $hasModes -and $modes -is [string[]] -and $modes.Count -gt 0 -and
            @($modes | Where-Object { $defaultModes -notcontains $_ }).Count -eq 0
        $reason = if ($hasLegacy) { 'LegacyEffects' }
        elseif ($hasScalar -and $hasEffects) { 'MixedMfx' }
        elseif ($hasScalar -and -not $migrate) { 'ScalarMfx' }
        elseif (($hasModes -and $key.GetValueKind($mfxModes) -ne 'MultiString') -or
            ($hasEffects -and $key.GetValueKind($compositeMfx) -ne 'MultiString')) { 'MalformedMfx' }
        elseif ($effects.Count -gt 0 -and -not $hasModes) { 'MissingMfxModes' }
        elseif ($hasModes -and @($defaultModes | Where-Object { $modes -contains $_ }).Count -eq 0) {
            'UnsupportedMfxModes'
        }
        return [pscustomobject]@{
            Exists = $true
            Disabled = $key.GetValue($disableSysFx, 0) -eq 1
            Conflict = [bool] $reason
            ConflictReason = $reason
            MigratedScalar = $(if ($migrate) { $scalar })
            Modes = $modes
            HasModes = $hasModes
            HasEffects = $hasEffects
            Effects = $effects
        }
    } finally { $key.Dispose() }
}

function Open-EffectSlot([string] $Path) {
    try {
        $rights = [System.Security.AccessControl.RegistryRights]'ReadKey, SetValue'
        return $registry.OpenSubKey($Path, 'ReadWriteSubTree', $rights)
    } catch [System.UnauthorizedAccessException], [System.Security.SecurityException] {
        Stop-Action 6 'This audio driver does not grant access to write its FxProperties.'
    }
}

function Get-LegacyCaptureSlot($Endpoint, [switch] $Migrating) {
    $fx = $registry.OpenSubKey($Endpoint.FxPath)
    if ($null -eq $fx) { Stop-Action 6 'The capture endpoint has no FxProperties.' }
    try {
        $names = $fx.GetValueNames()
        if ($fx.GetValue($disableSysFx, 0) -eq 1) {
            Stop-Action 5 'Enable audio enhancements for this endpoint and retry.'
        }
        $permitted = @($effectAssociation, $disableSysFx)
        if ($Migrating) {
            $permitted += @($compositeMfx, $mfxModes)
            $effects = $fx.GetValue($compositeMfx)
            $modes = $fx.GetValue($mfxModes)
            if ($effects -isnot [string[]] -or $effects.Count -ne 1 -or $effects[0] -ne $clsid -or
                $modes -isnot [string[]] -or ($modes -join '|') -ne ($defaultModes -join '|') -or
                (Get-RegistryValue $bindingPath 'HadComposite') -ne 0 -or
                (Get-RegistryValue $bindingPath 'AddedModes') -ne 1) {
                Stop-Action 4 'Cannot migrate a capture slot shared with another effect.'
            }
        }
        if (@($names | Where-Object { $_ -notin $permitted }).Count -gt 0) {
            Stop-Action 4 'The legacy capture endpoint already has an effect configuration.'
        }
        $hasAssociation = $names -contains $effectAssociation
        if ($hasAssociation -and ($fx.GetValueKind($effectAssociation) -ne 'String' -or
            $fx.GetValue($effectAssociation) -ne $anyNode)) {
            Stop-Action 4 'The capture endpoint has a different effect association.'
        }
        return [pscustomobject]@{ AddAssociation = -not $hasAssociation }
    } finally { $fx.Dispose() }
}

function Test-InboxWmChain($Endpoint, $Fx, $ModeEffect = $inboxWmMfx) {
    # Combined endpoints can expose the same WM pair under a vendor-specific driver name.
    if (-not ($Endpoint.InboxHdAudio -or $Endpoint.NvidiaDisplayAudio -or
        ($Endpoint.Combined -and $Endpoint.DriverNode))) { return $false }
    $names = $Fx.GetValueNames()
    $modes = $Fx.GetValue($mfxModes)
    return $names -contains $scalarSfx -and $names -contains $scalarMfx -and
        $names -notcontains $compositeSfx -and $names -notcontains $compositeMfx -and
        $Fx.GetValueKind($scalarSfx) -eq 'String' -and $Fx.GetValue($scalarSfx) -eq $inboxWmSfx -and
        $Fx.GetValueKind($scalarMfx) -eq 'String' -and $Fx.GetValue($scalarMfx) -eq $ModeEffect -and
        $modes -is [string[]] -and $modes.Count -eq 1 -and $modes[0] -eq $defaultModes[0]
}

function Test-ScalarEfxMigration($Endpoint, [string] $Slot) {
    if ($Slot -ne 'ScalarEfx' -or -not $Endpoint) { return $false }
    $fx = $registry.OpenSubKey($Endpoint.FxPath)
    if (-not $fx) { return $false }
    try { return Test-InboxWmChain $Endpoint $fx }
    finally { $fx.Dispose() }
}

function Test-EffectList($Effects) {
    if ($Effects -isnot [string[]]) { return $false }
    $guid = [guid]::Empty
    foreach ($effect in $Effects) {
        if (-not [guid]::TryParseExact($effect, 'B', [ref] $guid) -or $guid -eq [guid]::Empty) {
            return $false
        }
    }
    return $true
}

function Get-PlaybackSlot($Endpoint) {
    $key = $registry.OpenSubKey($Endpoint.FxPath)
    if ($null -eq $key) { Stop-Action 6 'The playback endpoint has no FxProperties.' }
    try {
        $names = $key.GetValueNames()
        if ($key.GetValue($disableSysFx, 0) -eq 1) {
            Stop-Action 5 'Enable audio enhancements for this endpoint and retry.'
        }
        if ($names -contains "$effectPrefix,1" -or $names -contains "$effectPrefix,2") {
            Stop-Action 4 'The endpoint uses legacy LFX or GFX effects (LegacyEffects).' 'LegacyEffects'
        }
        foreach ($property in $scalarMfx, $scalarEfx, $compositeMfx, $compositeEfx) {
            if ($key.GetValue($property) -contains $clsid) {
                Stop-Action 4 'This endpoint already references the auto-asmr APO.' 'ExistingRegistration'
            }
        }
        # Keep the driver's own stream and mode effects in the active graph.
        $inboxWmChain = Test-InboxWmChain $Endpoint $key
        if ($Endpoint.Combined -or $inboxWmChain) {
            $slot = Get-EffectSlot $Endpoint
            if (-not $slot.MigratedScalar -and -not $inboxWmChain) {
                Stop-Action 4 'The endpoint does not expose the supported Windows mode effect chain.' 'UnsupportedWmMfx'
            }
            return [pscustomobject] @{
                Name = 'ScalarMfx'
                Original = $inboxWmMfx
                Modes = $slot.Modes
                AddModes = $false
            }
        }
        $hasModes = $names -contains $efxModes
        $modes = $key.GetValue($efxModes)
        $defaultMode = $defaultModes[0]
        if ($hasModes -and ($modes -isnot [string[]] -or $modes.Count -ne 1 -or $modes[0] -ne $defaultMode)) {
            Stop-Action 4 'The endpoint uses an unsupported EFX processing mode (UnsupportedEfxModes).' 'UnsupportedEfxModes'
        }
        $hasScalar = $names -contains $scalarEfx
        $hasList = $names -contains $compositeEfx
        if ($hasScalar -or $hasList) {
            # Do not turn a discovery-only EFX into a streaming effect by adding modes.
            $effects = $key.GetValue($compositeEfx)
            if ($hasScalar -and -not $hasList -and $key.GetValueKind($scalarEfx) -eq 'String') {
                $effects = [string[]] @($key.GetValue($scalarEfx))
            }
            if (($hasScalar -and $hasList) -or -not (Test-EffectList $effects)) {
                Stop-Action 4 'The endpoint has conflicting or malformed EFX properties.' 'MalformedEfx'
            }
            if ($hasList -and $hasModes) {
                return [pscustomobject] @{
                    Name = 'CompositeEfx'
                    Modes = $modes
                    Effects = $effects
                    AddModes = $false
                }
            }
            # Leave the driver's EFX untouched. Use only an available or composable MFX.
            $slot = Get-EffectSlot $Endpoint
            if ($names -contains $scalarMfx -or $slot.Conflict -or
                -not (Test-EffectList $slot.Effects) -or
                ($slot.HasModes -and ($slot.Modes -notcontains $defaultMode -or
                    @($slot.Modes | Where-Object { $_ -notin $defaultModes }).Count -gt 0))) {
                Stop-Action 4 'No compatible mode effect slot is available alongside the existing EFX.' 'ExistingEfx'
            }
            return [pscustomobject] @{
                Name = 'CompositeMfx'
                Modes = $slot.Modes
                Effects = $slot.Effects
                HadComposite = $slot.HasEffects
                AddModes = -not $slot.HasModes
            }
        }
        return [pscustomobject] @{
            Name = 'ScalarEfx'
            Original = $null
            Modes = [string[]] @($defaultMode)
            AddModes = -not $hasModes
        }
    } finally { $key.Dispose() }
}

function Get-Config {
    if (-not $ConfigBase64) { Stop-Action 1 'Supply -ConfigBase64 with a UTF-8 RON configuration.' }
    $config = $utf8.GetString([Convert]::FromBase64String($ConfigBase64)).TrimStart([char]0xfeff)
    if (-not $config.Trim()) { Stop-Action 1 'The RON configuration is empty.' }
    return $config
}

function Set-Config([string] $Config) {
    $key = $registry.CreateSubKey($settingsPath)
    try { $key.SetValue($configName, $Config, 'String') }
    finally { $key.Dispose() }
}

function Assert-Controller {
    Initialize-AudioInterop
    if (-not [AutoAsmr.ApoEndpoints]::IsControllerRunning($ControllerPid, $ControllerCreation)) {
        Stop-Action 9 'Supply the PID and creation FILETIME of a running auto-asmr controller with -ControllerPid and -ControllerCreation.'
    }
}

function Set-RenderChild([string] $Child) {
    $key = $registry.OpenSubKey($settingsPath, $true)
    try {
        if ($Child) { $key.SetValue('RenderChildClsid', $Child, 'String') }
        else { $key.DeleteValue('RenderChildClsid', $false) }
    } finally { $key.Dispose() }
}

function Set-Live([string] $Config) {
    Assert-Controller
    $sid = if ($ControllerSid) { [Security.Principal.SecurityIdentifier]::new($ControllerSid) }
    else { [Security.Principal.WindowsIdentity]::GetCurrent().User }
    $previousSid = Get-RegistryValue $bindingPath 'ControllerSid'
    # Keep the writable key separate from device binding, COM registration and the installed DLL.
    $key = $registry.CreateSubKey($livePath)
    try {
        $acl = $key.GetAccessControl()
        if ($previousSid -and $previousSid -ne $sid.Value) {
            $previousIdentity = [Security.Principal.SecurityIdentifier]::new($previousSid)
            $acl.RemoveAccessRuleAll([Security.AccessControl.RegistryAccessRule]::new($previousIdentity, 'SetValue', 'Allow'))
        }
        $rule = [Security.AccessControl.RegistryAccessRule]::new($sid, 'SetValue', 'Allow')
        $acl.SetAccessRule($rule)
        $key.SetAccessControl($acl)
        $key.SetValue('Config', $Config, 'String')
        Set-ControllerHeartbeat $key
    } finally { $key.Dispose() }
    $binding = $registry.OpenSubKey($bindingPath, $true)
    try { $binding.SetValue('ControllerSid', $sid.Value, 'String') }
    finally { $binding.Dispose() }
}

function Set-ControllerHeartbeat([Microsoft.Win32.RegistryKey] $Key) {
    Assert-Controller
    $tick = [AutoAsmr.ApoEndpoints]::GetTickCount64()
    $identity = [string]::Format([Globalization.CultureInfo]::InvariantCulture,
        '{0}:{1}:{2}', $ControllerPid, $ControllerCreation, $tick)
    $Key.SetValue('Controller', $identity, 'String')
}

function Refresh-ControllerHeartbeat {
    $key = $registry.OpenSubKey($livePath, $true)
    try { Set-ControllerHeartbeat $key }
    finally { $key.Dispose() }
}

function Get-ControllerStatus {
    $active = $false
    $writable = $false
    $identity = Get-RegistryValue $livePath 'Controller'
    if ($identity -is [string] -and $identity -match '^(\d{1,10}):(\d{1,20}):(\d{1,20})$') {
        [uint32] $controllerPidValue = 0
        [uint64] $controllerCreationValue = 0
        [uint64] $heartbeat = 0
        if ([uint32]::TryParse($Matches[1], [ref] $controllerPidValue) -and
            [uint64]::TryParse($Matches[2], [ref] $controllerCreationValue) -and
            [uint64]::TryParse($Matches[3], [ref] $heartbeat)) {
            Initialize-AudioInterop
            $now = [AutoAsmr.ApoEndpoints]::GetTickCount64()
            $active = $heartbeat -le $now -and ($now - $heartbeat) -le 2000 -and
                [AutoAsmr.ApoEndpoints]::IsControllerRunning($controllerPidValue, $controllerCreationValue)
        }
    }
    # Earlier RenderLive keys contained Config alone and must be upgraded first.
    if ($identity -is [string] -and ($identity -eq '' -or $identity -match '^(\d{1,10}):(\d{1,20}):(\d{1,20})$')) {
        try {
            $key = $registry.OpenSubKey($livePath, 'Default', 'SetValue')
            if ($key) { $key.Dispose(); $writable = $true }
        } catch [System.UnauthorizedAccessException], [System.Security.SecurityException] {}
    }
    return [pscustomobject] @{ Active = $active; Writable = $writable }
}

function Register-Apo {
    $com = $registry.CreateSubKey($comPath)
    try {
        $com.SetValue('', $friendlyName, 'String')
        $server = $com.CreateSubKey('InprocServer32')
        try {
            $server.SetValue('', $installedDll, 'String')
            $server.SetValue('ThreadingModel', 'Both', 'String')
        } finally { $server.Dispose() }
    } finally { $com.Dispose() }

    $metadata = $registry.CreateSubKey($registrationPath)
    try {
        $metadata.SetValue('FriendlyName', $friendlyName, 'String')
        $metadata.SetValue('Copyright', 'auto-asmr contributors', 'String')
        $metadata.SetValue('APOInterface0', '{FD7F2B29-24D0-4B5C-B177-592C39F9CA10}', 'String')
        $numbers = @{
            # Match GetRegistrationProperties. The Windows render MFX child
            # requires separate input and output buffers.
            Flags = $(if ($Target -eq 'Render') { 14 } else { 15 })
            MajorVersion = 1
            MinorVersion = 0
            MinInputConnections = 1
            MaxInputConnections = 1
            MinOutputConnections = 1
            MaxOutputConnections = 1
            MaxInstances = -1
            NumAPOInterfaces = 1
        }
        foreach ($name in $numbers.Keys) { $metadata.SetValue($name, $numbers[$name], 'DWord') }
    } finally { $metadata.Dispose() }
}

function Get-Status($Endpoint) {
    $boundId = Get-RegistryValue $bindingPath 'EndpointId'
    $bound = if ($boundId) { Get-Endpoint $boundId 'Installed' }
    $currentSlot = if ($Endpoint) { Get-EffectSlot $Endpoint }
    $boundSlot = if ($bound) { Get-EffectSlot $bound }
    $path = Get-RegistryValue "$comPath\InprocServer32" ''
    $playbackSlot = Get-RegistryValue $bindingPath 'PlaybackSlot'
    $captureSlot = Get-RegistryValue $bindingPath 'CaptureSlot'
    $effectBound = if ($captureSlot -eq 'LegacyLfx') {
        (Get-RegistryValue $bound.FxPath $legacyLfx) -eq $clsid -and
            (Get-RegistryValue $bound.FxPath $effectAssociation) -eq $anyNode
    } elseif ($playbackSlot -eq 'ScalarMfx') {
        (Get-RegistryValue $bound.FxPath $scalarMfx) -eq $clsid
    } elseif ($playbackSlot -eq 'ScalarEfx') {
        (Get-RegistryValue $bound.FxPath $scalarEfx) -eq $clsid
    } elseif ($playbackSlot -eq 'CompositeEfx') {
        (Get-RegistryValue $bound.FxPath $compositeEfx) -contains $clsid
    } else { -not $boundSlot.Conflict -and $boundSlot.Effects -contains $clsid }
    $switchingPlayback = $Target -eq 'Render' -and $bound -and $Endpoint -and $bound.Id -ne $Endpoint.Id
    $conflictReason = if ($Target -eq 'Capture' -and $currentSlot.Conflict) { $currentSlot.ConflictReason }
    elseif (-not $switchingPlayback -and ($currentSlot.Effects -contains $clsid -or
        (Test-RegistryKey $comPath) -or (Test-RegistryKey $registrationPath) -or
        (Test-Path -LiteralPath $installedDll))) { 'ExistingRegistration' }
    elseif ($Endpoint.LegacyCableCapture -and $Endpoint.Active -and $currentSlot.Exists -and -not $currentSlot.Disabled) {
        try { [void] (Get-LegacyCaptureSlot $Endpoint) }
        catch {
            if ($_.Exception.Data['ApoExitCode'] -eq 4) { 'LegacyEffects' }
            elseif (-not $_.Exception.Data['ApoExitCode']) { throw }
        }
    }
    elseif ($Target -eq 'Render' -and $Endpoint.Active -and -not $Endpoint.BlockedVirtual -and
        $currentSlot.Exists -and -not $currentSlot.Disabled) {
        try { [void] (Get-PlaybackSlot $Endpoint) }
        catch {
            $reason = $_.Exception.Data['ApoConflictReason']
            if ($reason) { $reason }
            elseif (-not $_.Exception.Data['ApoExitCode']) { throw }
        }
    }
    $registered = Test-RegistryKey $bindingPath
    $controller = if ($registered) { Get-ControllerStatus }
    $renderNeedsUpdate = $Target -eq 'Render' -and $registered -and (
        (Get-RegistryValue $registrationPath 'Flags') -ne 14 -or
        (Test-ScalarEfxMigration $bound $playbackSlot))
    $enabled = $bound.Active -and -not $boundSlot.Disabled -and
        $effectBound -and
        $path -eq $installedDll -and (Test-Path -LiteralPath $installedDll -PathType Leaf) -and
        (Test-RegistryKey $registrationPath) -and [bool](Get-RegistryValue $settingsPath $configName)
    # A previous binding must not hide a conflict on the new default device.
    $state = if (-not $registered -or $switchingPlayback) {
        if (-not $Endpoint -or -not $Endpoint.Active) { 'NoEndpoint' }
        elseif ($Endpoint.BlockedVirtual -or -not $currentSlot.Exists) { 'UnsupportedEndpoint' }
        elseif ($currentSlot.Disabled) { 'EnhancementsDisabled' }
        elseif ($conflictReason) { 'Conflict' }
        elseif ($switchingPlayback) { 'DefaultChanged' }
        else { 'NotInstalled' }
    }
    elseif ($Target -eq 'Render' -and -not $Endpoint) { 'NoEndpoint' }
    elseif ($bound -and $Endpoint -and $bound.Id -ne $Endpoint.Id) { 'DefaultChanged' }
    elseif ($boundSlot.Disabled) { 'EnhancementsDisabled' }
    elseif ($enabled) { 'Ready' }
    else { 'Incomplete' }

    return [pscustomobject]@{
        Target = $Target
        EndpointId = $(if ($Endpoint.Id) { [string] $Endpoint.Id } else { $null })
        EndpointName = $(if ($Endpoint.Name) { [string] $Endpoint.Name } else { $null })
        Role = $(if ($Endpoint.Role) { [string] $Endpoint.Role } else { $null })
        BoundEndpointId = $(if ($boundId) { [string] $boundId } else { $null })
        BoundEndpointName = $(if ($bound.Name) { [string] $bound.Name } else { $null })
        Registered = $registered
        CaptureSlotNeedsUpdate = $state -eq 'Ready' -and $bound.LegacyCableCapture -and -not $captureSlot
        RenderSlotNeedsUpdate = $renderNeedsUpdate
        ControllerActive = $controller.Active
        ControllerWritable = $controller.Writable
        Enabled = [bool] $enabled
        Path = $(if ($path) { [string] $path } else { $null })
        State = $state
        ConflictReason = $(if ($state -eq 'Conflict') { [string] $conflictReason } else { $null })
        RuntimeEffect = $null
        RuntimeEndpointId = $null
        RuntimeError = $null
        RuntimeChannels = $null
        CommunicationsEffect = $null
        CommunicationsChannels = $null
        CommunicationsError = $null
        InstalledDllMatches = $null
    }
}

function Remove-Binding([switch] $KeepBinary, [switch] $EndpointUntouched) {
    $binding = $registry.OpenSubKey($bindingPath)
    if ($null -eq $binding) { return }
    try {
        $boundId = $binding.GetValue('EndpointId')
        $addedModes = $binding.GetValue('AddedModes', 0) -eq 1
        $hadComposite = $binding.GetValue('HadComposite', 0) -eq 1
        $originalScalar = $binding.GetValue('OriginalScalarMfx')
        $originalModes = $binding.GetValue('OriginalMfxModes')
        $driverNode = $binding.GetValue('OriginalDriverNode')
        $playbackSlot = $binding.GetValue('PlaybackSlot')
        $captureSlot = $binding.GetValue('CaptureSlot')
        $addedAssociation = $binding.GetValue('AddedAssociation', 0) -eq 1
        $addedEfxModes = $binding.GetValue('AddedEfxModes', 0) -eq 1
    } finally { $binding.Dispose() }

    # This value is written before any external change to the endpoint or DLL.
    if (-not $boundId) {
        $registry.DeleteSubKeyTree($bindingPath, $false)
        return
    }
    $fx = if (-not $EndpointUntouched) {
        $bound = Get-Endpoint $boundId 'Installed'
        Open-EffectSlot $bound.FxPath
    }
    if ($fx) {
        try {
            $names = $fx.GetValueNames()
            if ($captureSlot -eq 'LegacyLfx') {
                if ($fx.GetValue($legacyLfx) -eq $clsid) { $fx.DeleteValue($legacyLfx, $false) }
                $remainingProperties = @($fx.GetValueNames() | Where-Object { $_ -notin @($effectAssociation, $disableSysFx) })
                if ($addedAssociation -and $remainingProperties.Count -eq 0 -and $fx.GetValue($effectAssociation) -eq $anyNode) {
                    $fx.DeleteValue($effectAssociation, $false)
                }
            }
            if ($playbackSlot -eq 'ScalarMfx' -and $fx.GetValue($scalarMfx) -eq $clsid) {
                $modes = $fx.GetValue($mfxModes)
                if ($originalScalar -and $names -notcontains $compositeMfx -and
                    ($bound.InboxA2dp -or (Test-InboxWmChain $bound $fx $clsid)) -and
                    $bound.DriverNode -ceq $driverNode -and
                    $modes -is [string[]] -and ($modes -join '|') -ceq ($originalModes -join '|')) {
                    $fx.SetValue($scalarMfx, $originalScalar, 'String')
                } else {
                    $fx.DeleteValue($scalarMfx, $false)
                }
            } elseif ($playbackSlot -eq 'ScalarEfx') {
                if ($fx.GetValue($scalarEfx) -eq $clsid) { $fx.DeleteValue($scalarEfx, $false) }
                $modes = $fx.GetValue($efxModes)
                if ($addedEfxModes -and $modes -is [string[]] -and $modes.Count -eq 1 -and
                    $modes[0] -eq $defaultModes[0] -and -not $fx.GetValue($scalarEfx) -and
                    -not $fx.GetValue($compositeEfx)) {
                    $fx.DeleteValue($efxModes, $false)
                }
            } elseif ($playbackSlot -eq 'CompositeEfx') {
                $effects = $fx.GetValue($compositeEfx)
                if ($effects -is [string[]] -and $effects -contains $clsid) {
                    # Preserve driver changes made since installation, including an empty list.
                    $remaining = [string[]] @($effects | Where-Object { $_ -ne $clsid })
                    $fx.SetValue($compositeEfx, $remaining, 'MultiString')
                }
            } elseif ((-not $playbackSlot -or $playbackSlot -eq 'CompositeMfx') -and $names -contains $compositeMfx -and
                $fx.GetValueKind($compositeMfx) -eq 'MultiString') {
                $effects = [string[]] $fx.GetValue($compositeMfx)
                if ($effects -contains $clsid) {
                    $remaining = [string[]] @($effects | Where-Object { $_ -ne $clsid })
                    $modes = $fx.GetValue($mfxModes)
                    $hasScalar = $names -contains $scalarMfx
                    $migrationOwnsList = $originalScalar -and ($effects -join '|') -ceq "$originalScalar|$clsid"
                    $scalarMatches = -not $hasScalar -or (
                        $fx.GetValueKind($scalarMfx) -eq 'String' -and $fx.GetValue($scalarMfx) -ceq $originalScalar
                    )
                    # Restore a scalar only while this exact migration still owns the list.
                    $restoreScalar = $migrationOwnsList -and $bound.InboxA2dp -and
                        $bound.DriverNode -ceq $driverNode -and $scalarMatches -and
                        $modes -is [string[]] -and ($modes -join '|') -ceq ($originalModes -join '|')
                    if ($restoreScalar) {
                        if (-not $hasScalar) { $fx.SetValue($scalarMfx, $originalScalar, 'String') }
                        $fx.DeleteValue($compositeMfx, $false)
                    } elseif ($migrationOwnsList -and $hasScalar) {
                        # A driver wrote another scalar replacement. Leave that slot in place.
                        $fx.DeleteValue($compositeMfx, $false)
                    } elseif ($remaining.Count -gt 0 -or $hadComposite) {
                        $fx.SetValue($compositeMfx, $remaining, 'MultiString')
                    } else {
                        $fx.DeleteValue($compositeMfx, $false)
                    }
                }
            }
            $modes = $fx.GetValue($mfxModes)
            if ($captureSlot -ne 'LegacyLfx' -and $addedModes -and $modes -is [string[]] -and
                ($modes -join '|') -eq ($defaultModes -join '|') -and
                -not $fx.GetValue($compositeMfx) -and -not $fx.GetValue($scalarMfx)) {
                $fx.DeleteValue($mfxModes, $false)
            }
            $fx.Flush()
        } finally { $fx.Dispose() }
    }
    $registry.DeleteSubKeyTree($comPath, $false)
    $registry.DeleteSubKeyTree($registrationPath, $false)
    $key = $registry.OpenSubKey($settingsPath, $true)
    try { $key.DeleteValue($configName, $false) }
    finally { $key.Dispose() }
    if ($Target -eq 'Render') {
        Set-RenderChild $null
    }
    $registry.DeleteSubKeyTree($livePath, $false)
    # The binding marker lets Remove retry if audiodg still has the DLL loaded.
    if (-not $KeepBinary) { Complete-Removal }
}

function Complete-Removal {
    if (Test-Path -LiteralPath $installedDll -PathType Leaf) {
        try { [IO.File]::Delete($installedDll) }
        catch [IO.IOException], [UnauthorizedAccessException] {
            # audiodg can still have the DLL mapped after its endpoint registration is gone.
            # Only retry file deletion; a registry failure must not restart Windows Audio.
            Restart-AudioService
            try { [IO.File]::Delete($installedDll) }
            catch [IO.IOException], [UnauthorizedAccessException] {
                Stop-Action 10 "Could not remove $installedDll. Restart Windows and retry removal. $($_.Exception.Message)"
            }
        }
    }
    $registry.DeleteSubKeyTree($bindingPath, $false)
}

function Get-SourceDll {
    $source = (Get-Item -LiteralPath $DllPath).FullName
    $reader = [IO.BinaryReader]::new([IO.File]::OpenRead($source))
    try {
        $magic = $reader.ReadUInt16()
        $reader.BaseStream.Position = 0x3c
        $reader.BaseStream.Position = $reader.ReadUInt32()
        if ($magic -ne 0x5a4d -or $reader.ReadUInt32() -ne 0x00004550 -or $reader.ReadUInt16() -ne 0x8664) {
            Stop-Action 2 'Supply the x64 auto_asmr_apo.dll.'
        }
    } finally { $reader.Dispose() }
    return $source
}

function Install-Binding($Endpoint, [switch] $Playback) {
    if (-not $Endpoint -or -not $Endpoint.Active -or $Endpoint.BlockedVirtual) {
        Stop-Action 3 "No supported active $Target endpoint was selected."
    }
    if ((Test-RegistryKey $bindingPath) -or (Test-RegistryKey $comPath) -or
        (Test-RegistryKey $registrationPath) -or (Test-Path -LiteralPath $installedDll)) {
        Stop-Action 4 "Remove the existing auto-asmr $Target installation before installing."
    }

    $config = Get-Config
    $source = Get-SourceDll
    foreach ($folder in @((Split-Path -Parent $installFolder), $installFolder)) {
        if ((Test-Path -LiteralPath $folder) -and
            ((Get-Item -LiteralPath $folder).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            Stop-Action 14 "The installation directory contains a reparse point at $folder."
        }
    }
    $slot = Get-EffectSlot $Endpoint
    if ($slot.Disabled) { Stop-Action 5 'Enable audio enhancements for this endpoint and retry.' }
    $native = if ($Playback) { Get-PlaybackSlot $Endpoint }
    $legacyCapture = if ($Endpoint.LegacyCableCapture) { Get-LegacyCaptureSlot $Endpoint }
    if (-not $Playback -and $slot.Conflict) {
        Stop-Action 4 "The endpoint effects configuration conflicts with installation ($($slot.ConflictReason))."
    }
    if ($slot.Effects -contains $clsid) {
        Stop-Action 4 'This endpoint already references the auto-asmr APO (ExistingRegistration).'
    }
    if (-not $slot.Exists) { Stop-Action 6 'This endpoint lacks an existing FxProperties key.' }

    $fx = Open-EffectSlot $Endpoint.FxPath
    if ($null -eq $fx) { Stop-Action 6 'Unable to open the endpoint FxProperties.' }
    $ownsBinding = $false
    $endpointUntouched = $true
    try {
        $binding = $registry.CreateSubKey($bindingPath)
        try {
            $ownsBinding = $true
            $binding.SetValue('EndpointId', $Endpoint.Id, 'String')
            $addedModes = -not $native -and -not $legacyCapture -and -not $slot.HasModes
            $hadComposite = $slot.HasEffects
            if ($native.Name -eq 'CompositeMfx') {
                $addedModes = $native.AddModes
                $hadComposite = $native.HadComposite
            }
            $binding.SetValue('AddedModes', [int] $addedModes, 'DWord')
            $binding.SetValue('HadComposite', [int] $hadComposite, 'DWord')
            $original = if ($native) { $native.Original } else { $slot.MigratedScalar }
            if ($original) {
                $originalModes = if ($native) { $native.Modes } else { $slot.Modes }
                $binding.SetValue('OriginalMfxModes', [string[]] $originalModes, 'MultiString')
                $binding.SetValue('OriginalDriverNode', $Endpoint.DriverNode, 'String')
                $binding.SetValue('OriginalScalarMfx', $original, 'String')
            }
            if ($native) {
                $binding.SetValue('PlaybackSlot', $native.Name, 'String')
                $binding.SetValue('AddedEfxModes', [int] ($native.Name -eq 'ScalarEfx' -and $native.AddModes), 'DWord')
            }
            if ($legacyCapture) {
                $binding.SetValue('CaptureSlot', 'LegacyLfx', 'String')
                $binding.SetValue('AddedAssociation', [int] $legacyCapture.AddAssociation, 'DWord')
            }
            $binding.Flush()
        } finally { $binding.Dispose() }
        [void] [IO.Directory]::CreateDirectory($installFolder)
        [IO.File]::Copy($source, $installedDll, $false)
        Set-Config $config
        if ($Playback) {
            Set-RenderChild $native.Original
        }
        Set-Live $config
        Register-Apo
        $freshEndpoint = Get-Endpoint $Endpoint.Id $Endpoint.Role
        $fresh = Get-EffectSlot $freshEndpoint
        if ($native) {
            # Removing a previous binding may have restarted Windows Audio since the initial check.
            if ($ExpectedEndpointId -and $ExpectedEndpointId -ne (Get-DefaultEndpoint).Id) {
                Stop-Action 11 'The default audio endpoint changed during installation.'
            }
            if (-not $freshEndpoint.Active -or $freshEndpoint.BlockedVirtual) {
                Stop-Action 3 'The selected playback endpoint is no longer available.'
            }
            $freshNative = Get-PlaybackSlot $freshEndpoint
            if ($freshNative.Name -ne $native.Name -or $freshNative.Original -cne $native.Original -or
                $freshNative.AddModes -ne $native.AddModes -or
                $freshNative.HadComposite -ne $native.HadComposite -or
                ($freshNative.Effects -join '|') -cne ($native.Effects -join '|') -or
                ($freshNative.Modes -join '|') -cne ($native.Modes -join '|') -or
                $freshEndpoint.DriverNode -cne $Endpoint.DriverNode) {
                Stop-Action 13 'The playback effect slot changed during installation.'
            }
        } elseif ($legacyCapture) {
            $freshLegacy = Get-LegacyCaptureSlot $freshEndpoint
            if (-not $freshEndpoint.LegacyCableCapture -or $freshLegacy.AddAssociation -ne $legacyCapture.AddAssociation) {
                Stop-Action 4 'The legacy capture effect slot changed during installation.'
            }
        } elseif (-not $fresh.Exists -or $fresh.Disabled -or $fresh.Conflict -or
            ($slot.MigratedScalar -and $freshEndpoint.DriverNode -cne $Endpoint.DriverNode) -or
            $fresh.MigratedScalar -cne $slot.MigratedScalar -or $fresh.HasModes -ne $slot.HasModes -or
            $fresh.HasEffects -ne $slot.HasEffects -or ($fresh.Modes -join '|') -cne ($slot.Modes -join '|') -or
            ($fresh.Effects -join '|') -cne ($slot.Effects -join '|')) {
            Stop-Action 4 'The endpoint effects configuration changed during installation.'
        }
        $endpointUntouched = $false
        if ($native.Name -eq 'ScalarMfx') {
            $fx.SetValue($scalarMfx, $clsid, 'String')
        } elseif ($native.Name -eq 'ScalarEfx') {
            if ($native.AddModes) { $fx.SetValue($efxModes, $native.Modes, 'MultiString') }
            $fx.SetValue($scalarEfx, $clsid, 'String')
        } elseif ($native.Name -eq 'CompositeEfx') {
            $fx.SetValue($compositeEfx, [string[]] ($native.Effects + $clsid), 'MultiString')
        } elseif ($native.Name -eq 'CompositeMfx') {
            if ($native.AddModes) { $fx.SetValue($mfxModes, [string[]] $defaultModes, 'MultiString') }
            $fx.SetValue($compositeMfx, [string[]] ($native.Effects + $clsid), 'MultiString')
        } elseif ($legacyCapture) {
            if ($legacyCapture.AddAssociation) { $fx.SetValue($effectAssociation, $anyNode, 'String') }
            $fx.SetValue($legacyLfx, $clsid, 'String')
        } elseif ($slot.MigratedScalar) {
            # Keep the inbox effect in front and make the new list available before removing the old slot.
            $fx.SetValue($compositeMfx, [string[]] @($slot.MigratedScalar, $clsid), 'MultiString')
            $fx.DeleteValue($scalarMfx, $true)
        } else {
            if (-not $slot.HasModes) { $fx.SetValue($mfxModes, [string[]] $defaultModes, 'MultiString') }
            $fx.SetValue($compositeMfx, [string[]] ($slot.Effects + $clsid), 'MultiString')
        }
        $fx.Flush()
    } catch {
        if ($ownsBinding) {
            try { Remove-Binding -EndpointUntouched:$endpointUntouched }
            catch { Write-Warning "Installation rollback is pending. Run Remove to retry. $($_.Exception.Message)" }
        }
        throw
    } finally { $fx.Dispose() }
}

function Upgrade-LegacyCaptureBinding($Endpoint) {
    $fx = Open-EffectSlot $Endpoint.FxPath
    if ($null -eq $fx) { Stop-Action 6 'Unable to open the capture endpoint FxProperties.' }
    $binding = $registry.OpenSubKey($bindingPath, $true)
    $touched = $false
    $restarted = $false
    try {
        $slot = Get-LegacyCaptureSlot $Endpoint -Migrating
        $modes = $fx.GetValue($mfxModes)
        $effects = $fx.GetValue($compositeMfx)
        $touched = $true
        $binding.SetValue('AddedAssociation', [int] $slot.AddAssociation, 'DWord')
        $binding.SetValue('CaptureSlot', 'LegacyLfx', 'String')
        $binding.Flush()
        if ($slot.AddAssociation) { $fx.SetValue($effectAssociation, $anyNode, 'String') }
        $fx.SetValue($legacyLfx, $clsid, 'String')
        $fx.DeleteValue($compositeMfx, $true)
        $fx.DeleteValue($mfxModes, $true)
        $fx.Flush()
        $restarted = $true
        Restart-AudioService
        Refresh-ControllerHeartbeat
    } catch {
        if ($touched) {
            $fx.SetValue($compositeMfx, [string[]] $effects, 'MultiString')
            $fx.SetValue($mfxModes, [string[]] $modes, 'MultiString')
            if ($fx.GetValue($legacyLfx) -eq $clsid) { $fx.DeleteValue($legacyLfx, $false) }
            if ($slot.AddAssociation -and $fx.GetValue($effectAssociation) -eq $anyNode) {
                $fx.DeleteValue($effectAssociation, $false)
            }
            $fx.Flush()
            $binding.DeleteValue('CaptureSlot', $false)
            $binding.DeleteValue('AddedAssociation', $false)
            $binding.Flush()
            if ($restarted) { Restart-AudioService }
        }
        throw
    } finally {
        if ($binding) { $binding.Dispose() }
        $fx.Dispose()
    }
}

function Get-RuntimeEffect([string] $Id, [int] $Category = 0) {
    Initialize-AudioInterop
    $channels = 0
    $errorText = $null
    $reported = [AutoAsmr.ApoEndpoints]::ProbeEffect($Id, [guid] $clsid, $Category, [ref] $channels, [ref] $errorText)
    return [pscustomobject] @{
        Effect = $(if ($errorText) { $null } else { $reported })
        Error = $(if ($errorText) { $errorText } else { $null })
        Channels = $(if ($channels -gt 0) { $channels } else { $null })
    }
}

function Restart-AudioService {
    $service = Get-Service -Name 'Audiosrv'
    $timeout = [TimeSpan]::FromSeconds(12)
    try {
        if ($service.Status -eq 'Running') {
            $service.Stop()
            $service.WaitForStatus('Stopped', $timeout)
        }
    } finally {
        $service.Refresh()
        if ($service.Status -eq 'StopPending') { $service.WaitForStatus('Stopped', $timeout) }
        if ($service.Status -eq 'Stopped') { $service.Start() }
        $service.WaitForStatus('Running', $timeout)
    }
}

function Get-CaptureLoad([string] $Id) {
    Refresh-ControllerHeartbeat
    $standard = Get-RuntimeEffect $Id
    Refresh-ControllerHeartbeat
    $communications = Get-RuntimeEffect $Id 3
    Refresh-ControllerHeartbeat
    return [pscustomobject] @{ Standard = $standard; Communications = $communications }
}

function Restart-CaptureGraph($Endpoint, [switch] $Verify) {
    Restart-AudioService
    Refresh-ControllerHeartbeat
    if (-not $Verify) { return }

    $recovery = [Diagnostics.Stopwatch]::StartNew()
    do {
        $load = Get-CaptureLoad $Endpoint.Id
        if ($load.Standard.Effect -eq $true -or $load.Communications.Effect -eq $true) { return }
        Start-Sleep -Milliseconds 250
    } while ($recovery.Elapsed.TotalSeconds -lt 5)

    $detail = $load.Standard.Error, $load.Communications.Error |
        Where-Object { $_ } | Select-Object -Unique
    if ($detail) { Stop-Action 8 ("Windows could not verify the microphone effect. " + ($detail -join ' / ')) }
    Stop-Action 8 'Windows did not report the microphone effect after restarting Windows Audio.'
}

function Refresh-InstalledCapture($Endpoint) {
    if ($Endpoint.LegacyCableCapture) {
        Restart-CaptureGraph $Endpoint
        return
    }
    $config = Get-RegistryValue $livePath 'Config'
    # In original-audio mode the DLL intentionally does not report an active effect.
    if ($config -match '\bdry\s*:\s*true\b') { return }
    $load = Get-CaptureLoad $Endpoint.Id
    if ($load.Standard.Effect -eq $false -and $load.Communications.Effect -eq $false) {
        Restart-CaptureGraph $Endpoint
    }
}

function Repair-Capture($Endpoint) {
    $status = Get-Status $Endpoint
    if ($status.State -ne 'Ready' -or $status.BoundEndpointId -ne $Endpoint.Id) {
        Stop-Action 4 'The selected microphone does not have a complete auto-asmr binding.'
    }
    $sid = if ($ControllerSid) { [Security.Principal.SecurityIdentifier]::new($ControllerSid).Value }
    else { [Security.Principal.WindowsIdentity]::GetCurrent().User.Value }
    if ($sid -ne (Get-RegistryValue $bindingPath 'ControllerSid') -or -not (Test-RegistryKey $livePath)) {
        Stop-Action 9 'Start the microphone APO under its current desktop user before repairing it.'
    }
    Restart-CaptureGraph $Endpoint -Verify
}

function Stop-Playback {
    $boundId = Get-RegistryValue $bindingPath 'EndpointId'
    if (-not $boundId) {
        Remove-Binding
        return
    }
    Remove-Binding -KeepBinary
    $bound = Get-Endpoint $boundId 'Installed'
    if ($bound.Active) {
        $runtime = Get-RuntimeEffect $boundId
        if ($runtime.Effect -eq $true -or $runtime.Error) { Restart-AudioService }
    }
    Complete-Removal
}

function Start-Playback($Endpoint) {
    if (-not $Endpoint -or -not $Endpoint.Active -or $Endpoint.BlockedVirtual) {
        Stop-Action 3 'No supported active playback endpoint was selected.'
    }
    $config = Get-Config
    $source = Get-SourceDll
    $boundId = Get-RegistryValue $bindingPath 'EndpointId'
    $installedSlot = Get-RegistryValue $bindingPath 'PlaybackSlot'
    $needsSlotMigration = Test-ScalarEfxMigration $Endpoint $installedSlot
    $sid = if ($ControllerSid) { [Security.Principal.SecurityIdentifier]::new($ControllerSid).Value }
    else { [Security.Principal.WindowsIdentity]::GetCurrent().User.Value }
    if ($installedSlot -and -not $needsSlotMigration -and $boundId -eq $Endpoint.Id -and
        (Get-Status $Endpoint).State -eq 'Ready' -and
        (Get-RegistryValue $registrationPath 'Flags') -eq 14 -and
        $sid -eq (Get-RegistryValue $bindingPath 'ControllerSid') -and
        (Test-RegistryKey $livePath) -and
        (Test-Path -LiteralPath $installedDll -PathType Leaf) -and
        (Get-FileHash -LiteralPath $source).Hash -eq (Get-FileHash -LiteralPath $installedDll).Hash) {
        Set-Config $config
        Set-Live $config
    } else {
        if (Test-RegistryKey $bindingPath) {
            # Reject an incompatible destination before touching the working device.
            if ($boundId -ne $Endpoint.Id) {
                [void] (Get-PlaybackSlot $Endpoint)
                $destination = Open-EffectSlot $Endpoint.FxPath
                if (-not $destination) { Stop-Action 6 'Unable to open the destination FxProperties.' }
                $destination.Dispose()
            }
            Stop-Playback
        }
        Install-Binding $Endpoint -Playback
    }
    try {
        Refresh-ControllerHeartbeat
        $runtime = Get-RuntimeEffect $Endpoint.Id
        if ($runtime.Effect -ne $true) {
            Restart-AudioService
            # AudioEndpointBuilder can recreate the endpoint graph after Audiosrv reports Running.
            $recovery = [Diagnostics.Stopwatch]::StartNew()
            do {
                Refresh-ControllerHeartbeat
                $runtime = Get-RuntimeEffect $Endpoint.Id
                if ($runtime.Effect -eq $true) { break }
                Start-Sleep -Milliseconds 250
            } while ($recovery.Elapsed.TotalSeconds -lt 5)
        }
        if ($runtime.Effect -ne $true) {
            if ($runtime.Error) { Stop-Action 8 "Windows could not verify the playback effect. $($runtime.Error)" }
            Stop-Action 8 'Windows did not report the playback effect after restarting Windows Audio.'
        }
        Refresh-ControllerHeartbeat
    } catch {
        try { Stop-Playback }
        catch { Write-Warning "Rollback is incomplete. Run Stop to retry. $($_.Exception.Message)" }
        throw
    }
}

$mutex = $null
$locked = $false
$registry = $null
try {
    if ([Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne 'X64' -or
        -not [Environment]::Is64BitProcess) {
        Stop-Action 2 'Run this script in native x64 PowerShell on x64 Windows.'
    }
    $registry = [Microsoft.Win32.RegistryKey]::OpenBaseKey('LocalMachine', 'Registry64')
    if ($Action -notin @('Status', 'Probe')) {
        $principal = [Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())
        if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
            Stop-Action 2 'Run this action from elevated PowerShell.'
        }
        # Both targets may restart the same Windows Audio service.
        $mutex = [Threading.Mutex]::new($false, 'Global\auto-asmr-apo')
        try { $locked = $mutex.WaitOne(0) }
        catch [Threading.AbandonedMutexException] { $locked = $true }
        if (-not $locked) { Stop-Action 12 'Another operation is configuring Windows audio effects.' }
    }

    if ($Action -in @('Start', 'Stop') -and $Target -ne 'Render') {
        Stop-Action 3 'Start and Stop are for the Windows playback effect.'
    }
    if ($Action -eq 'Repair' -and $Target -ne 'Capture') {
        Stop-Action 3 'Repair is for the Windows microphone effect.'
    }
    if ($Action -in @('Start', 'Install', 'Update', 'Repair')) { Assert-Controller }
    $default = if ($Action -notin @('Remove', 'Stop') -and (-not $EndpointId -or $ExpectedEndpointId)) {
        Get-DefaultEndpoint
    }
    $endpoint = if ($EndpointId) { Get-Endpoint $EndpointId 'Specified' } else { $default }
    if ($Action -in @('Install', 'Update', 'Start', 'Repair') -and $ExpectedEndpointId -and
        ($ExpectedEndpointId -ne $default.Id -or $ExpectedEndpointId -ne $endpoint.Id)) {
        Stop-Action 11 'The default audio endpoint changed. Read status and retry.'
    }
    switch ($Action) {
        'Start' { Start-Playback $endpoint }
        'Stop' { Stop-Playback }
        'Repair' { Repair-Capture $endpoint }
        'Install' {
            Install-Binding $endpoint
            if ($Target -eq 'Capture') { Refresh-InstalledCapture $endpoint }
        }
        'Update' {
            $boundId = Get-RegistryValue $bindingPath 'EndpointId'
            if (-not $boundId) {
                Stop-Action 4 "The auto-asmr $Target APO is not installed."
            }
            if ($ExpectedEndpointId -and $ExpectedEndpointId -ne $boundId) {
                Stop-Action 4 'The installed audio endpoint changed. Read status and retry.'
            }
            $boundEndpoint = if ($Target -eq 'Capture') { Get-Endpoint $boundId 'Installed' }
            $upgradeCaptureSlot = $boundEndpoint.LegacyCableCapture -and
                -not (Get-RegistryValue $bindingPath 'CaptureSlot')
            if ($Target -eq 'Capture' -and (Test-Path -LiteralPath $DllPath -PathType Leaf) -and
                (Get-FileHash -LiteralPath $DllPath).Hash -ne (Get-FileHash -LiteralPath $installedDll).Hash) {
                [void] (Get-SourceDll)
                if ($upgradeCaptureSlot) { [void] (Get-LegacyCaptureSlot $boundEndpoint -Migrating) }
                Remove-Binding
                Install-Binding $boundEndpoint
                Refresh-InstalledCapture $boundEndpoint
                break
            }
            $config = Get-Config
            Set-Config $config
            Set-Live $config
            if ($upgradeCaptureSlot) { Upgrade-LegacyCaptureBinding $boundEndpoint }
        }
        'Remove' { Remove-Binding }
    }
    if ($Action -in @('Remove', 'Stop') -and -not $EndpointId) {
        try { $endpoint = Get-DefaultEndpoint }
        catch { Write-Verbose "Could not read current default audio endpoint. $($_.Exception.Message)" }
    }
    $status = Get-Status $endpoint
    if ($Action -in @('Status', 'Probe', 'Start') -and $status.Registered -and
        (Test-Path -LiteralPath $DllPath -PathType Leaf) -and
        (Test-Path -LiteralPath $installedDll -PathType Leaf)) {
        try {
            $status.InstalledDllMatches = (Get-FileHash -LiteralPath $DllPath).Hash -eq
                (Get-FileHash -LiteralPath $installedDll).Hash
        } catch {
            # Status remains usable if either file is replaced while being read.
        }
    }
    if ($Action -in @('Probe', 'Start')) {
        $probeId = if ($EndpointId) { $EndpointId } elseif ($Target -eq 'Render' -and $status.BoundEndpointId) {
            $status.BoundEndpointId
        } else { $status.EndpointId }
        if ($probeId) {
            if ($Action -eq 'Start') { Refresh-ControllerHeartbeat }
            $runtime = Get-RuntimeEffect $probeId
            if ($Action -eq 'Start') { Refresh-ControllerHeartbeat }
            $status.RuntimeEndpointId = $probeId
            $status.RuntimeError = $runtime.Error
            $status.RuntimeEffect = $runtime.Effect
            $status.RuntimeChannels = $runtime.Channels
            if ($Target -eq 'Capture') {
                # Desktop recorders commonly use Other. Communications is a separate WASAPI category.
                $communications = Get-RuntimeEffect $probeId 3
                $status.CommunicationsEffect = $communications.Effect
                $status.CommunicationsChannels = $communications.Channels
                $status.CommunicationsError = $communications.Error
            }
        } else {
            $status.RuntimeError = 'No active audio endpoint is available.'
        }
    }
    if ($Json) { $status | ConvertTo-Json -Compress }
    else { $status }
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    $code = $_.Exception.Data['ApoExitCode']
    if (-not $code) { $code = 1 }
    exit $code
} finally {
    if ($registry) { $registry.Dispose() }
    if ($locked) { $mutex.ReleaseMutex() }
    if ($mutex) { $mutex.Dispose() }
}
