use std::cell::UnsafeCell;
use std::ffi::c_void;
use std::mem::size_of;
use std::ops::{Deref, DerefMut};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr::{copy, null_mut, write_bytes};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicUsize, Ordering};

#[cfg(not(test))]
use auto_asmr::config;
use auto_asmr::config::Saved as SavedConfig;
use windows::core::{implement, IUnknown, Interface, Ref, Result, BOOL, GUID, HRESULT};
#[cfg(not(test))]
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_INVALIDARG, E_OUTOFMEMORY, E_POINTER,
    HANDLE, S_FALSE, S_OK,
};
use windows::Win32::Media::Audio::Apo::*;
#[cfg(not(test))]
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Com::{CoTaskMemAlloc, IClassFactory, IClassFactory_Impl};
#[cfg(not(test))]
use windows::Win32::System::Registry::{
    RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6464KEY,
};

use crate::processor::{Direction, Format, Processor};

mod aggregation;
mod controller;
mod render_live;
use controller::ControllerWatch;
use render_live::LiveRender;

const CAPTURE_CLSID: GUID = GUID::from_u128(0x6cbe7348_2056_4c30_9130_c2a382f9e8a1);
const RENDER_CLSID: GUID = GUID::from_u128(0x6cbe7348_2056_4c30_9130_c2a382f9e8a2);
#[cfg(not(test))]
const WM_RENDER_MFX: GUID = GUID::from_u128(0x13ab3ebd_137e_4903_9d89_60be8277fd17);
const RAW_MODE: GUID = GUID::from_u128(0x9e90ea20_b493_4fd1_a1a8_7e1361a956cf);
const IEEE_FLOAT: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
const CONNECTION_SIGNATURE: u32 = u32::from_be_bytes(*b"ACDS");
const BUFFER_SIGNATURE: u32 = u32::from_be_bytes(*b"ACPS");
const BUFFER_V2_SIGNATURE: u32 = u32::from_be_bytes(*b"ACP2");
static LIVE_OBJECTS: AtomicUsize = AtomicUsize::new(0);
static SERVER_LOCKS: AtomicUsize = AtomicUsize::new(0);

fn clsid(direction: Direction) -> GUID {
    match direction {
        Direction::Capture => CAPTURE_CLSID,
        Direction::Render => RENDER_CLSID,
    }
}

#[no_mangle]
unsafe extern "system" fn DllGetClassObject(
    class: *const GUID,
    interface: *const GUID,
    result: *mut *mut c_void,
) -> HRESULT {
    if result.is_null() {
        return E_POINTER;
    }
    unsafe { result.write(null_mut()) };
    let (Some(class), Some(interface)) = (unsafe { class.as_ref() }, unsafe { interface.as_ref() })
    else {
        return E_POINTER;
    };
    let direction = match *class {
        CAPTURE_CLSID => Direction::Capture,
        RENDER_CLSID => Direction::Render,
        _ => return CLASS_E_CLASSNOTAVAILABLE,
    };
    LIVE_OBJECTS.fetch_add(1, Ordering::Relaxed);
    let factory: IClassFactory = Factory { direction }.into();
    unsafe { factory.query(interface, result) }
}

#[no_mangle]
extern "system" fn DllCanUnloadNow() -> HRESULT {
    if LIVE_OBJECTS.load(Ordering::Acquire) == 0 && SERVER_LOCKS.load(Ordering::Acquire) == 0 {
        S_OK
    } else {
        S_FALSE
    }
}

#[implement(IClassFactory)]
struct Factory {
    direction: Direction,
}

impl Drop for Factory {
    fn drop(&mut self) {
        LIVE_OBJECTS.fetch_sub(1, Ordering::Release);
    }
}

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<IUnknown>,
        interface: *const GUID,
        result: *mut *mut c_void,
    ) -> Result<()> {
        if result.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe { result.write(null_mut()) };
        let interface = unsafe { interface.as_ref() }.ok_or(E_POINTER)?;
        if outer.as_ref().is_some() && interface != &IUnknown::IID {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let apo: IAudioProcessingObject = Apo::new(self.direction).into();
        if let Some(outer) = outer.as_ref() {
            let inner = aggregation::new(outer, apo)?;
            unsafe { result.write(inner) };
            Ok(())
        } else {
            unsafe { apo.query(interface, result).ok() }
        }
    }

    fn LockServer(&self, lock: BOOL) -> Result<()> {
        if lock.as_bool() {
            SERVER_LOCKS.fetch_add(1, Ordering::Relaxed);
        } else {
            let _ = SERVER_LOCKS.fetch_update(Ordering::Release, Ordering::Relaxed, |locks| {
                locks.checked_sub(1)
            });
        }
        Ok(())
    }
}

#[derive(Default)]
struct State {
    initialized: bool,
    raw: bool,
    graph: Option<Graph>,
    child: Option<WmEffect>,
}

// The Microsoft inbox MFX declares COM ThreadingModel=Both. Its APO interfaces
// allow the engine to initialize and lock on one thread and process on another.
// StateGuard serializes access through our wrapper.
struct WmEffect {
    apo: IAudioProcessingObject,
    config: IAudioProcessingObjectConfiguration,
    rt: IAudioProcessingObjectRT,
}

unsafe impl Send for WmEffect {}

#[cfg(not(test))]
fn load_wm_effect(bytes: usize, data: *const u8) -> Result<Option<WmEffect>> {
    let Some(clsid_text) = read_apo_string(w!("RenderChildClsid")) else {
        return Ok(None);
    };
    if !clsid_text.eq_ignore_ascii_case("{13AB3EBD-137E-4903-9D89-60BE8277FD17}") {
        return Err(E_INVALIDARG.into());
    }
    // The initialization data only borrows the graph's property stores and services.
    // Copy it with the original alignment and replace its base CLSID for the child.
    let mut init = [0_usize; 32];
    if bytes > size_of::<[usize; 32]>() {
        return Err(E_INVALIDARG.into());
    }
    let init_ptr = init.as_mut_ptr().cast::<u8>();
    let apo: IAudioProcessingObject = unsafe {
        copy(data, init_ptr, bytes);
        (*init_ptr.cast::<APOInitBaseStruct>()).clsid = WM_RENDER_MFX;
        CoCreateInstance(&WM_RENDER_MFX, None::<&IUnknown>, CLSCTX_INPROC_SERVER)?
    };
    unsafe { apo.Initialize(std::slice::from_raw_parts(init_ptr, bytes))? };
    Ok(Some(WmEffect {
        config: apo.cast()?,
        rt: apo.cast()?,
        apo,
    }))
}

#[cfg(test)]
fn load_wm_effect(_: usize, _: *const u8) -> Result<Option<WmEffect>> {
    Ok(None)
}

struct Graph {
    format: UNCOMPRESSEDAUDIOFORMAT,
    max_frames: u32,
    processor: Option<GraphProcessor>,
    failed: bool,
}

enum GraphProcessor {
    Capture(Box<Processor>),
    Render(Box<LiveRender>),
}

impl GraphProcessor {
    fn process(&mut self, samples: &mut [f32], silent: bool) -> bool {
        match self {
            Self::Capture(effect) => effect.process(samples, silent),
            Self::Render(effect) => effect.process(samples, silent),
        }
    }

    fn latency_hns(&self) -> i64 {
        match self {
            Self::Capture(effect) => effect.latency_hns(),
            Self::Render(effect) => effect.latency_hns(),
        }
    }

    fn effect_active(&self) -> bool {
        match self {
            Self::Capture(_) => true,
            Self::Render(effect) => effect.effect_active(),
        }
    }
}

impl Graph {
    fn new(
        direction: Direction,
        format: UNCOMPRESSEDAUDIOFORMAT,
        max_frames: u32,
        raw: bool,
    ) -> Self {
        let mut graph = Self {
            format,
            max_frames,
            processor: None,
            failed: false,
        };
        if !raw {
            graph.prepare(direction);
        }
        graph
    }

    fn prepare(&mut self, direction: Direction) {
        self.failed = false;
        self.processor = None;
        // Multichannel, non-float and unconventional stereo layouts pass through unchanged.
        let f = self.format;
        if f.guidFormatType == IEEE_FLOAT
            && f.dwBytesPerSampleContainer == 4
            && f.dwValidBitsPerSample == 32
            && (f.dwSamplesPerFrame == 1
                || (f.dwSamplesPerFrame == 2 && matches!(f.dwChannelMask, 0 | 3)))
        {
            let format = Format {
                channels: f.dwSamplesPerFrame as usize,
                sample_rate: f.fFramesPerSecond as u32,
            };
            let frames = self.max_frames as usize;
            let saved = read_config(direction);
            self.processor = catch_unwind(AssertUnwindSafe(|| match direction {
                Direction::Capture => Processor::new(direction, format, frames, saved)
                    .map(|effect| GraphProcessor::Capture(Box::new(effect))),
                Direction::Render => LiveRender::new(format, frames, saved)
                    .map(|effect| GraphProcessor::Render(Box::new(effect))),
            }))
            .unwrap_or(None);
        }
    }

    fn effect_active(&self) -> bool {
        !self.failed
            && self
                .processor
                .as_ref()
                .is_some_and(GraphProcessor::effect_active)
    }

    unsafe fn process(
        &mut self,
        input: APO_CONNECTION_PROPERTY,
        output: &mut APO_CONNECTION_PROPERTY,
        controller_running: bool,
    ) {
        let frames = input.u32ValidFrameCount;
        let input_silent = input.u32BufferFlags == BUFFER_SILENT;
        if frames > self.max_frames
            || !matches!(input.u32BufferFlags, BUFFER_VALID | BUFFER_SILENT)
            || (frames != 0 && output.pBuffer == 0)
            || (!input_silent && frames != 0 && input.pBuffer == 0)
        {
            return;
        }
        output.u32ValidFrameCount = frames;
        output.u32BufferFlags = input.u32BufferFlags;
        if frames == 0 {
            return;
        }
        let samples = frames as usize * self.format.dwSamplesPerFrame as usize;
        // The validated configuration bounds the byte count and both buffers. `copy` also
        // supports identical and overlapping buffers. A SILENT buffer's input isn't read.
        if !input_silent && input.pBuffer != output.pBuffer {
            let bytes = samples * self.format.dwBytesPerSampleContainer as usize;
            unsafe { copy(input.pBuffer as *const u8, output.pBuffer as *mut u8, bytes) };
        }
        if self.failed || !controller_running {
            return;
        }
        if let Some(processor) = &mut self.processor {
            if output.pBuffer % std::mem::align_of::<f32>() != 0 {
                return;
            }
            let data = output.pBuffer as *mut f32;
            if input_silent {
                unsafe { write_bytes(data, 0, samples) };
            }
            let samples = unsafe { std::slice::from_raw_parts_mut(data, samples) };
            match catch_unwind(AssertUnwindSafe(|| {
                processor.process(samples, input_silent)
            })) {
                Ok(silent) => {
                    output.u32BufferFlags = if silent { BUFFER_SILENT } else { BUFFER_VALID }
                }
                Err(_) => {
                    // Stop using a partially updated DSP instance for this graph. A quiet
                    // block is safer than reading an in-place input that may have changed.
                    self.failed = true;
                    output.u32BufferFlags = BUFFER_SILENT;
                }
            }
        }
    }
}

#[implement(
    IAudioProcessingObject,
    IAudioProcessingObjectConfiguration,
    IAudioProcessingObjectRT,
    IAudioSystemEffects3
)]
struct Apo {
    direction: Direction,
    controller: ControllerWatch,
    busy: AtomicBool,
    state: UnsafeCell<State>,
    // Format and effect queries need not contend with the audio callback.
    input_channels: AtomicU32,
    latency: AtomicI64,
    effect_active: AtomicBool,
}

// COM may call this object on different threads. StateGuard serializes access
// to the only UnsafeCell, and its contents can be moved between threads.
unsafe impl Sync for Apo where State: Send {}

impl Drop for Apo {
    fn drop(&mut self) {
        // Join the graph's worker before DllCanUnloadNow can return S_OK.
        self.state.get_mut().graph = None;
        self.controller.stop();
        LIVE_OBJECTS.fetch_sub(1, Ordering::Release);
    }
}

struct StateGuard<'a>(&'a Apo);

impl Deref for StateGuard<'_> {
    type Target = State;

    fn deref(&self) -> &State {
        // This guard owns the exclusive access flag until Drop.
        unsafe { &*self.0.state.get() }
    }
}

impl DerefMut for StateGuard<'_> {
    fn deref_mut(&mut self) -> &mut State {
        unsafe { &mut *self.0.state.get() }
    }
}

impl Drop for StateGuard<'_> {
    fn drop(&mut self) {
        self.0.busy.store(false, Ordering::Release);
    }
}

impl Apo {
    fn new(direction: Direction) -> Self {
        LIVE_OBJECTS.fetch_add(1, Ordering::Relaxed);
        Self {
            direction,
            controller: ControllerWatch::default(),
            busy: AtomicBool::new(false),
            state: UnsafeCell::new(State::default()),
            input_channels: AtomicU32::new(0),
            latency: AtomicI64::new(0),
            effect_active: AtomicBool::new(false),
        }
    }

    fn has_active_effect(&self) -> bool {
        self.effect_active.load(Ordering::Acquire) && self.controller.running()
    }

    fn state(&self) -> Result<StateGuard<'_>> {
        self.busy
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .map(|_| StateGuard(self))
            .map_err(|_| APOERR_APO_LOCKED.into())
    }
}

impl IAudioProcessingObject_Impl for Apo_Impl {
    fn Reset(&self) -> Result<()> {
        let mut state = self.state()?;
        if !state.initialized {
            return Err(APOERR_NOT_INITIALIZED.into());
        }
        if let Some(child) = &state.child {
            unsafe { child.apo.Reset()? };
        }
        if !state.raw {
            if let Some(graph) = &mut state.graph {
                graph.prepare(self.direction);
                self.effect_active
                    .store(graph.effect_active(), Ordering::Release);
            }
        }
        Ok(())
    }

    fn GetLatency(&self) -> Result<i64> {
        Ok(self.latency.load(Ordering::Acquire))
    }

    fn GetRegistrationProperties(&self) -> Result<*mut APO_REG_PROPERTIES> {
        let mut info = APO_REG_PROPERTIES {
            clsid: clsid(self.direction),
            Flags: match self.direction {
                Direction::Capture => APO_FLAG(APO_FLAG_DEFAULT.0 | APO_FLAG_INPLACE.0),
                // The stock Microsoft render MFX requires separate input/output buffers.
                Direction::Render => APO_FLAG_DEFAULT,
            },
            u32MajorVersion: 1,
            u32MinorVersion: 0,
            u32MinInputConnections: 1,
            u32MaxInputConnections: 1,
            u32MinOutputConnections: 1,
            u32MaxOutputConnections: 1,
            u32MaxInstances: u32::MAX,
            u32NumAPOInterfaces: 1,
            iidAPOInterfaceList: [IAudioProcessingObject::IID],
            ..Default::default()
        };
        let name = match self.direction {
            Direction::Capture => "auto-asmr Capture MFX",
            Direction::Render => "auto-asmr Render",
        };
        for (dest, value) in info.szFriendlyName.iter_mut().zip(name.encode_utf16()) {
            *dest = value;
        }
        for (dest, value) in info
            .szCopyrightInfo
            .iter_mut()
            .zip("auto-asmr contributors".encode_utf16())
        {
            *dest = value;
        }
        alloc(info)
    }

    fn Initialize(&self, bytes: u32, data: *const u8) -> Result<()> {
        let mut state = self.state()?;
        if state.initialized {
            return Err(APOERR_ALREADY_INITIALIZED.into());
        }
        if data.is_null() || (bytes as usize) < size_of::<APOInitBaseStruct>() {
            return Err(E_INVALIDARG.into());
        }
        let base = unsafe { data.cast::<APOInitBaseStruct>().read_unaligned() };
        if base.cbSize < size_of::<APOInitBaseStruct>() as u32 || base.cbSize > bytes {
            return Err(E_INVALIDARG.into());
        }
        if base.clsid != clsid(self.direction) {
            return Err(APOERR_INVALID_APO_CLSID.into());
        }
        let data_size = base.cbSize as usize;
        let mode = unsafe {
            if data_size == size_of::<APOInitSystemEffects3>() {
                std::ptr::addr_of!((*data.cast::<APOInitSystemEffects3>()).AudioProcessingMode)
                    .read_unaligned()
            } else if data_size == size_of::<APOInitSystemEffects2>() {
                std::ptr::addr_of!((*data.cast::<APOInitSystemEffects2>()).AudioProcessingMode)
                    .read_unaligned()
            } else {
                GUID::zeroed()
            }
        };
        state.raw = mode == RAW_MODE;
        if self.direction == Direction::Render {
            state.child = load_wm_effect(data_size, data)?;
        }
        if !state.raw {
            self.controller.start(self.direction == Direction::Capture);
        }
        state.initialized = true;
        self.effect_active.store(!state.raw, Ordering::Release);
        Ok(())
    }

    fn IsInputFormatSupported(
        &self,
        opposite: Ref<IAudioMediaType>,
        requested: Ref<IAudioMediaType>,
    ) -> Result<IAudioMediaType> {
        supported_format(opposite.as_ref(), requested.as_ref())
    }

    fn IsOutputFormatSupported(
        &self,
        opposite: Ref<IAudioMediaType>,
        requested: Ref<IAudioMediaType>,
    ) -> Result<IAudioMediaType> {
        supported_format(opposite.as_ref(), requested.as_ref())
    }

    fn GetInputChannelCount(&self) -> Result<u32> {
        let channels = self.input_channels.load(Ordering::Acquire);
        if channels == 0 {
            return Err(APOERR_NOT_INITIALIZED.into());
        }
        Ok(channels)
    }
}

impl IAudioProcessingObjectConfiguration_Impl for Apo_Impl {
    fn LockForProcess(
        &self,
        num_in: u32,
        inputs: *const *const APO_CONNECTION_DESCRIPTOR,
        num_out: u32,
        outputs: *const *const APO_CONNECTION_DESCRIPTOR,
    ) -> Result<()> {
        let mut state = self.state()?;
        if !state.initialized {
            return Err(APOERR_NOT_INITIALIZED.into());
        }
        if state.graph.is_some() {
            return Err(APOERR_APO_LOCKED.into());
        }
        if num_in != 1 || num_out != 1 {
            return Err(APOERR_NUM_CONNECTIONS_INVALID.into());
        }
        let input = unsafe { descriptor(inputs)? };
        let output = unsafe { descriptor(outputs)? };
        let input_format = uncompressed(input.pFormat.as_ref().ok_or(E_POINTER)?)?;
        if input_format != uncompressed(output.pFormat.as_ref().ok_or(E_POINTER)?)? {
            return Err(APOERR_INVALID_CONNECTION_FORMAT.into());
        }
        let frames = input.u32MaxFrameCount;
        let bytes_per_frame = u64::from(input_format.dwSamplesPerFrame)
            * u64::from(input_format.dwBytesPerSampleContainer);
        if frames == 0
            || frames > output.u32MaxFrameCount
            || u64::from(frames) * bytes_per_frame > isize::MAX as u64
        {
            return Err(APOERR_INVALID_OUTPUT_MAXFRAMECOUNT.into());
        }
        let graph = Graph::new(self.direction, input_format, frames, state.raw);
        let child_latency = if let Some(child) = &state.child {
            unsafe { child.config.LockForProcess(&[input], &[output])? };
            match unsafe { child.apo.GetLatency() } {
                Ok(latency) => latency,
                Err(err) => {
                    let _ = unsafe { child.config.UnlockForProcess() };
                    return Err(err);
                }
            }
        } else {
            0
        };
        self.latency.store(
            child_latency.saturating_add(
                graph
                    .processor
                    .as_ref()
                    .map_or(0, GraphProcessor::latency_hns),
            ),
            Ordering::Release,
        );
        self.input_channels
            .store(input_format.dwSamplesPerFrame, Ordering::Release);
        self.effect_active
            .store(graph.effect_active(), Ordering::Release);
        state.graph = Some(graph);
        Ok(())
    }

    fn UnlockForProcess(&self) -> Result<()> {
        let mut state = self.state()?;
        if state.graph.is_none() {
            return Err(APOERR_ALREADY_UNLOCKED.into());
        }
        if let Some(child) = &state.child {
            unsafe { child.config.UnlockForProcess()? };
        }
        state.graph = None;
        self.input_channels.store(0, Ordering::Release);
        self.latency.store(0, Ordering::Release);
        self.effect_active.store(!state.raw, Ordering::Release);
        Ok(())
    }
}

impl IAudioProcessingObjectRT_Impl for Apo_Impl {
    fn APOProcess(
        &self,
        num_in: u32,
        inputs: *const *const APO_CONNECTION_PROPERTY,
        num_out: u32,
        outputs: *mut *mut APO_CONNECTION_PROPERTY,
    ) {
        if num_out != 1 || outputs.is_null() {
            return;
        }
        let output_ptr = unsafe { outputs.read() };
        let input_ptr = if num_in == 1 && !inputs.is_null() {
            unsafe { inputs.read() }
        } else {
            std::ptr::null()
        };
        let Some(output) = (unsafe { output_ptr.as_mut() }) else {
            return;
        };
        let input = unsafe { input_ptr.as_ref().copied() };
        output.u32ValidFrameCount = 0;
        output.u32BufferFlags = BUFFER_INVALID;
        let Some(input) = input else { return };
        if !matches!(input.u32Signature, BUFFER_SIGNATURE | BUFFER_V2_SIGNATURE)
            || !matches!(output.u32Signature, BUFFER_SIGNATURE | BUFFER_V2_SIGNATURE)
        {
            return;
        }
        // The audio engine serializes LockForProcess/UnlockForProcess with this callback.
        // Try access only, so an unexpected concurrent caller never blocks the RT thread.
        if let Some(mut state) = self.state().ok() {
            let State { child, graph, .. } = &mut *state;
            if let Some(graph) = graph {
                if input.u32ValidFrameCount > graph.max_frames {
                    return;
                }
                let dsp_input = if let Some(child) = child {
                    if !matches!(input.u32BufferFlags, BUFFER_VALID | BUFFER_SILENT)
                        || output.pBuffer == input.pBuffer
                    {
                        return;
                    }
                    // Keep the graph's original property pointers (including possible V2 timestamps).
                    unsafe { child.rt.APOProcess(1, inputs, 1, outputs) };
                    unsafe { output_ptr.read() }
                } else {
                    input
                };
                unsafe { graph.process(dsp_input, &mut *output_ptr, self.controller.running()) };
                let active = graph.effect_active();
                if active != self.effect_active.load(Ordering::Relaxed) {
                    self.effect_active.store(active, Ordering::Release);
                }
            }
        }
    }

    fn CalcInputFrames(&self, output_frames: u32) -> u32 {
        output_frames
    }

    fn CalcOutputFrames(&self, input_frames: u32) -> u32 {
        input_frames
    }
}

impl IAudioSystemEffects_Impl for Apo_Impl {}

impl IAudioSystemEffects2_Impl for Apo_Impl {
    fn GetEffectsList(&self, ids: *mut *mut GUID, count: *mut u32, _: HANDLE) -> Result<()> {
        unsafe {
            write_effect_list(
                ids,
                count,
                self.has_active_effect().then(|| clsid(self.direction)),
            )
        }
    }
}

impl IAudioSystemEffects3_Impl for Apo_Impl {
    fn GetControllableSystemEffectsList(
        &self,
        effects: *mut *mut AUDIO_SYSTEMEFFECT,
        count: *mut u32,
        _: HANDLE,
    ) -> Result<()> {
        let effect = self.has_active_effect().then(|| AUDIO_SYSTEMEFFECT {
            id: clsid(self.direction),
            canSetState: BOOL(0),
            state: AUDIO_SYSTEMEFFECT_STATE_ON,
        });
        unsafe { write_effect_list(effects, count, effect) }
    }

    fn SetAudioSystemEffectState(&self, _: &GUID, _: AUDIO_SYSTEMEFFECT_STATE) -> Result<()> {
        Err(E_INVALIDARG.into())
    }
}

unsafe fn write_effect_list<T>(
    output: *mut *mut T,
    count: *mut u32,
    effect: Option<T>,
) -> Result<()> {
    if output.is_null() || count.is_null() {
        return Err(E_POINTER.into());
    }
    unsafe {
        output.write(null_mut());
        count.write(0);
        if let Some(effect) = effect {
            output.write(alloc(effect)?);
            count.write(1);
        }
    }
    Ok(())
}

fn alloc<T>(value: T) -> Result<*mut T> {
    let ptr = unsafe { CoTaskMemAlloc(size_of::<T>()) }.cast::<T>();
    if ptr.is_null() {
        return Err(E_OUTOFMEMORY.into());
    }
    unsafe { ptr.write(value) };
    Ok(ptr)
}

unsafe fn descriptor<'a>(
    connections: *const *const APO_CONNECTION_DESCRIPTOR,
) -> Result<&'a APO_CONNECTION_DESCRIPTOR> {
    let pointer = unsafe { connections.as_ref() }.ok_or(E_POINTER)?;
    let descriptor = unsafe { pointer.as_ref() }.ok_or(E_POINTER)?;
    if descriptor.u32Signature != CONNECTION_SIGNATURE {
        return Err(E_INVALIDARG.into());
    }
    Ok(descriptor)
}

fn uncompressed(format: &IAudioMediaType) -> Result<UNCOMPRESSEDAUDIOFORMAT> {
    let mut data = UNCOMPRESSEDAUDIOFORMAT::default();
    unsafe { format.GetUncompressedAudioFormat(&mut data) }?;
    if !(1..=4096).contains(&data.dwSamplesPerFrame)
        || !(1..=8).contains(&data.dwBytesPerSampleContainer)
        || !(1..=data.dwBytesPerSampleContainer * 8).contains(&data.dwValidBitsPerSample)
        || !(10.0..=384_000.0).contains(&data.fFramesPerSecond)
    {
        return Err(APOERR_FORMAT_NOT_SUPPORTED.into());
    }
    Ok(data)
}

fn supported_format(
    opposite: Option<&IAudioMediaType>,
    requested: Option<&IAudioMediaType>,
) -> Result<IAudioMediaType> {
    let choice = requested.or(opposite).ok_or(E_INVALIDARG)?;
    let format = uncompressed(choice)?;
    if let Some(other) = opposite {
        if format != uncompressed(other)? {
            return Err(APOERR_FORMAT_NOT_SUPPORTED.into());
        }
    }
    Ok(choice.clone())
}

#[cfg(not(test))]
fn read_config(direction: Direction) -> Option<SavedConfig> {
    if direction == Direction::Capture {
        if let Some(saved) = auto_asmr::apo_live::read_capture_config()
            .as_deref()
            .and_then(|text| config::parse(text).ok())
        {
            return Some(saved);
        }
    }
    let value = match direction {
        Direction::Capture => w!("CaptureConfig"),
        Direction::Render => w!("RenderConfig"),
    };
    config::parse(&read_apo_string(value)?).ok()
}

#[cfg(not(test))]
fn read_apo_string(value: PCWSTR) -> Option<String> {
    let key = w!("Software\\auto-asmr\\APO");
    let flags = RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY;
    let mut size_bytes = 0;
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key,
            value,
            flags,
            None,
            None,
            Some(&mut size_bytes),
        )
    }
    .ok()
    .ok()?;
    // UTF-16 includes the escaped outer RON map of a complete desktop export.
    if size_bytes == 0 || size_bytes > 1024 * 1024 || size_bytes % 2 != 0 {
        return None;
    }
    let mut text = vec![0_u16; size_bytes as usize / 2];
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key,
            value,
            flags,
            None,
            Some(text.as_mut_ptr().cast()),
            Some(&mut size_bytes),
        )
    }
    .ok()
    .ok()?;
    let text_end = text.iter().position(|&ch| ch == 0).unwrap_or(text.len());
    String::from_utf16(&text[..text_end]).ok()
}

#[cfg(test)]
fn read_config(_: Direction) -> Option<SavedConfig> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::ManuallyDrop;
    use windows::Win32::Media::Audio::WAVEFORMATEX;
    use windows::Win32::System::Com::CoTaskMemFree;

    const PCM: GUID = GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);

    #[implement(IAudioMediaType)]
    struct MediaType(UNCOMPRESSEDAUDIOFORMAT);

    impl IAudioMediaType_Impl for MediaType_Impl {
        fn IsCompressedFormat(&self) -> Result<BOOL> {
            Ok(BOOL(0))
        }

        fn IsEqual(&self, _: Ref<IAudioMediaType>) -> Result<u32> {
            unreachable!()
        }

        fn GetAudioFormat(&self) -> *mut WAVEFORMATEX {
            null_mut()
        }

        fn GetUncompressedAudioFormat(&self, output: *mut UNCOMPRESSEDAUDIOFORMAT) -> Result<()> {
            unsafe { output.write(self.0) };
            Ok(())
        }
    }

    fn stereo() -> UNCOMPRESSEDAUDIOFORMAT {
        UNCOMPRESSEDAUDIOFORMAT {
            guidFormatType: IEEE_FLOAT,
            dwSamplesPerFrame: 2,
            dwBytesPerSampleContainer: 4,
            dwValidBitsPerSample: 32,
            fFramesPerSecond: 48_000.0,
            dwChannelMask: 3,
        }
    }

    unsafe fn create(class: GUID) -> IAudioProcessingObject {
        let mut factory = null_mut();
        unsafe { DllGetClassObject(&class, &IClassFactory::IID, &mut factory).ok() }.unwrap();
        let factory = unsafe { IClassFactory::from_raw(factory) };
        unsafe { factory.CreateInstance(None::<&IUnknown>) }.unwrap()
    }

    fn init(apo: &IAudioProcessingObject, class: GUID, mode: GUID) {
        let init = APOInitSystemEffects2 {
            APOInit: APOInitBaseStruct {
                cbSize: size_of::<APOInitSystemEffects2>() as u32,
                clsid: class,
            },
            AudioProcessingMode: mode,
            ..Default::default()
        };
        let bytes = unsafe {
            std::slice::from_raw_parts(
                (&init as *const APOInitSystemEffects2).cast(),
                size_of::<APOInitSystemEffects2>(),
            )
        };
        unsafe { apo.Initialize(bytes) }.unwrap();
    }

    #[test]
    fn aggregated_render_apo_exposes_outer_com_identity() {
        use windows::Win32::Foundation::E_NOINTERFACE;

        let mut factory = null_mut();
        unsafe { DllGetClassObject(&RENDER_CLSID, &IClassFactory::IID, &mut factory).ok() }
            .unwrap();
        let factory = unsafe { IClassFactory::from_raw(factory) };
        let outer: IUnknown = factory.cast().unwrap();
        assert_eq!(
            unsafe { factory.CreateInstance::<_, IAudioProcessingObject>(&outer) }
                .unwrap_err()
                .code(),
            CLASS_E_NOAGGREGATION
        );
        let inner: IUnknown = unsafe { factory.CreateInstance(&outer) }.unwrap();
        assert_ne!(inner.as_raw(), outer.as_raw());
        let apo: IAudioProcessingObject = inner.cast().unwrap();
        let identity: IUnknown = apo.cast().unwrap();
        assert_eq!(identity.as_raw(), outer.as_raw());
        assert_eq!(
            inner.cast::<IClassFactory>().unwrap_err().code(),
            E_NOINTERFACE
        );
        let info = unsafe { apo.GetRegistrationProperties() }.unwrap();
        assert_eq!(unsafe { (*info).clsid }, RENDER_CLSID);
        unsafe { CoTaskMemFree(Some(info.cast())) };
    }

    #[test]
    fn com_factory_registers_both_directions_and_checks_connection_formats() {
        let mut unknown = null_mut();
        assert_eq!(
            unsafe { DllGetClassObject(&GUID::zeroed(), &IClassFactory::IID, &mut unknown) },
            CLASS_E_CLASSNOTAVAILABLE
        );
        assert!(unknown.is_null());
        let apo = unsafe { create(CAPTURE_CLSID) };
        let render = unsafe { create(RENDER_CLSID) };
        for (class, effect) in [(CAPTURE_CLSID, &apo), (RENDER_CLSID, &render)] {
            let registration = unsafe { effect.GetRegistrationProperties() }.unwrap();
            assert_eq!(unsafe { (*registration).clsid }, class);
            unsafe { CoTaskMemFree(Some(registration.cast())) };
            init(effect, class, GUID::zeroed());
            let manager: IAudioSystemEffects2 = effect.cast().unwrap();
            let mut ids = null_mut();
            let mut count = 0;
            unsafe { manager.GetEffectsList(&mut ids, &mut count, HANDLE::default()) }.unwrap();
            assert_eq!(count, 1);
            assert_eq!(unsafe { ids.read() }, class);
            unsafe { CoTaskMemFree(Some(ids.cast())) };
        }
        let source: IAudioMediaType = MediaType(stereo()).into();
        let wrong_format = UNCOMPRESSEDAUDIOFORMAT {
            dwSamplesPerFrame: 1,
            dwChannelMask: 4,
            ..stereo()
        };
        let wrong: IAudioMediaType = MediaType(wrong_format).into();
        assert!(unsafe { apo.IsInputFormatSupported(&source, &source) }.is_ok());
        assert_eq!(
            unsafe { apo.IsOutputFormatSupported(&source, &wrong) }
                .unwrap_err()
                .code(),
            APOERR_FORMAT_NOT_SUPPORTED
        );
    }

    #[test]
    fn com_graph_copies_raw_or_unsupported_audio_and_obeys_buffer_states() {
        for (mode, audio_format) in [
            (RAW_MODE, stereo()),
            (
                GUID::zeroed(),
                UNCOMPRESSEDAUDIOFORMAT {
                    guidFormatType: PCM,
                    ..stereo()
                },
            ),
        ] {
            let apo = unsafe { create(RENDER_CLSID) };
            let lock: IAudioProcessingObjectConfiguration = apo.cast().unwrap();
            let rt: IAudioProcessingObjectRT = apo.cast().unwrap();
            let describe = |frames| APO_CONNECTION_DESCRIPTOR {
                u32Signature: CONNECTION_SIGNATURE,
                u32MaxFrameCount: frames,
                pFormat: ManuallyDrop::new(None),
                ..Default::default()
            };
            assert_eq!(
                unsafe { lock.LockForProcess(&[&describe(4)], &[&describe(4)]) }
                    .unwrap_err()
                    .code(),
                APOERR_NOT_INITIALIZED
            );
            init(&apo, RENDER_CLSID, mode);
            let media: IAudioMediaType = MediaType(audio_format).into();
            let mut connection = describe(4);
            connection.pFormat = ManuallyDrop::new(Some(media));
            unsafe { lock.LockForProcess(&[&connection], &[&connection]) }.unwrap();
            assert_eq!(unsafe { apo.GetInputChannelCount() }.unwrap(), 2);
            assert_eq!(unsafe { apo.GetLatency() }.unwrap(), 0);
            let copied = [0.125_f32, -0.25, 0.375, -0.5, 0.625, -0.75, 0.875, -1.0];
            let mut destination = [0.0_f32; 8];
            let mut incoming = APO_CONNECTION_PROPERTY {
                pBuffer: copied.as_ptr() as usize,
                u32ValidFrameCount: 4,
                u32BufferFlags: BUFFER_VALID,
                u32Signature: BUFFER_SIGNATURE,
            };
            let mut outgoing = APO_CONNECTION_PROPERTY {
                pBuffer: destination.as_mut_ptr() as usize,
                u32Signature: BUFFER_SIGNATURE,
                ..Default::default()
            };
            let run = |input: &APO_CONNECTION_PROPERTY, output: &mut APO_CONNECTION_PROPERTY| {
                unsafe {
                    rt.APOProcess(
                        1,
                        [&raw const *input].as_ptr(),
                        1,
                        [&raw mut *output].as_mut_ptr(),
                    )
                };
            };
            run(&incoming, &mut outgoing);
            assert_eq!(outgoing.u32BufferFlags, BUFFER_VALID);
            assert_eq!(outgoing.u32ValidFrameCount, 4);
            assert_eq!(destination, copied);
            incoming.u32BufferFlags = BUFFER_SILENT;
            incoming.pBuffer = 0;
            run(&incoming, &mut outgoing);
            assert_eq!(outgoing.u32BufferFlags, BUFFER_SILENT);
            assert_eq!(outgoing.u32ValidFrameCount, 4);
            incoming.u32ValidFrameCount = 5;
            run(&incoming, &mut outgoing);
            assert_eq!(outgoing.u32BufferFlags, BUFFER_INVALID);
            assert_eq!(outgoing.u32ValidFrameCount, 0);
            unsafe { lock.UnlockForProcess() }.unwrap();
            unsafe { ManuallyDrop::drop(&mut connection.pFormat) };
        }
    }

    #[test]
    fn com_stereo_graph_processes_capture_and_playback() {
        const FRAMES: usize = 256;
        let media: IAudioMediaType = MediaType(stereo()).into();
        let mut connection = APO_CONNECTION_DESCRIPTOR {
            u32Signature: CONNECTION_SIGNATURE,
            u32MaxFrameCount: FRAMES as u32,
            pFormat: ManuallyDrop::new(Some(media)),
            ..Default::default()
        };
        for class in [CAPTURE_CLSID, RENDER_CLSID] {
            let apo = unsafe { create(class) };
            let lock: IAudioProcessingObjectConfiguration = apo.cast().unwrap();
            let rt: IAudioProcessingObjectRT = apo.cast().unwrap();
            init(&apo, class, GUID::zeroed());
            unsafe { lock.LockForProcess(&[&connection], &[&connection]) }.unwrap();
            assert!(unsafe { apo.GetLatency() }.unwrap() > 0);
            let mut samples = [0.0_f32; FRAMES * 2];
            let mut buffer = APO_CONNECTION_PROPERTY {
                pBuffer: samples.as_mut_ptr() as usize,
                u32ValidFrameCount: FRAMES as u32,
                u32BufferFlags: BUFFER_VALID,
                u32Signature: BUFFER_SIGNATURE,
            };
            let mut right_energy = 0.0;
            let mut difference = 0.0;
            for block in 0..20 {
                for (index, pair) in samples.chunks_exact_mut(2).enumerate() {
                    let phase = (block * FRAMES + index) as f32 * 0.074;
                    pair[0] = 0.15 * phase.sin();
                    pair[1] = 0.0;
                }
                let input = buffer;
                unsafe {
                    rt.APOProcess(
                        1,
                        [&raw const input].as_ptr(),
                        1,
                        [&raw mut buffer].as_mut_ptr(),
                    )
                };
                assert_eq!(buffer.u32ValidFrameCount, FRAMES as u32);
                for pair in samples.chunks_exact(2) {
                    assert!(pair[0].is_finite() && pair[1].is_finite());
                    right_energy += pair[1] * pair[1];
                    difference += (pair[0] - pair[1]).abs();
                }
            }
            assert!(right_energy > 0.001 && difference > 0.01, "CLSID {class:?}");
            unsafe { lock.UnlockForProcess() }.unwrap();
        }
        unsafe { ManuallyDrop::drop(&mut connection.pFormat) };
    }

    #[test]
    fn controller_exit_bypasses_capture_and_playback_in_the_same_graph() {
        let class_ids = [CAPTURE_CLSID, RENDER_CLSID];
        let directions = [Direction::Capture, Direction::Render];
        for (class, direction) in class_ids.into_iter().zip(directions) {
            let apo = Apo::new(direction);
            let stop_controller = apo.controller.test_stop_signal();
            let apo: IAudioProcessingObject = apo.into();
            let lock: IAudioProcessingObjectConfiguration = apo.cast().unwrap();
            let rt: IAudioProcessingObjectRT = apo.cast().unwrap();
            let manager: IAudioSystemEffects2 = apo.cast().unwrap();
            init(&apo, class, GUID::zeroed());
            let media: IAudioMediaType = MediaType(stereo()).into();
            let mut connection = APO_CONNECTION_DESCRIPTOR {
                u32Signature: CONNECTION_SIGNATURE,
                u32MaxFrameCount: 4,
                pFormat: ManuallyDrop::new(Some(media)),
                ..Default::default()
            };
            unsafe { lock.LockForProcess(&[&connection], &[&connection]) }.unwrap();
            let latency = unsafe { apo.GetLatency() }.unwrap();
            assert!(latency > 0);
            let effect_count = || {
                let mut ids = null_mut();
                let mut count = 0;
                unsafe { manager.GetEffectsList(&mut ids, &mut count, HANDLE::default()) }.unwrap();
                unsafe { CoTaskMemFree(Some(ids.cast())) };
                count
            };
            assert_eq!(effect_count(), 1);

            // Simulate the worker observing the process exit while retaining this graph.
            stop_controller();
            assert_eq!(effect_count(), 0);
            let original = [f32::NAN, -0.0, 0.375, -0.5, 0.625, -0.75, 0.875, -1.0];
            let mut destination = [0.0; 8];
            let input = APO_CONNECTION_PROPERTY {
                pBuffer: original.as_ptr() as usize,
                u32ValidFrameCount: 4,
                u32BufferFlags: BUFFER_VALID,
                u32Signature: BUFFER_SIGNATURE,
            };
            let mut output = APO_CONNECTION_PROPERTY {
                pBuffer: destination.as_mut_ptr() as usize,
                u32Signature: BUFFER_SIGNATURE,
                ..Default::default()
            };
            unsafe {
                rt.APOProcess(
                    1,
                    [&raw const input].as_ptr(),
                    1,
                    [&raw mut output].as_mut_ptr(),
                )
            };
            assert_eq!(output.u32BufferFlags, BUFFER_VALID);
            assert_eq!(output.u32ValidFrameCount, 4);
            assert_eq!(destination.map(f32::to_bits), original.map(f32::to_bits));
            assert_eq!(unsafe { apo.GetLatency() }.unwrap(), latency);

            unsafe { lock.UnlockForProcess() }.unwrap();
            unsafe { ManuallyDrop::drop(&mut connection.pFormat) };
        }
    }
}
