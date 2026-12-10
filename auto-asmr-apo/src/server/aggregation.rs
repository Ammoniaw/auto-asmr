//! 聚合时由音频引擎拥有对外的 IUnknown。内部 IUnknown 单独管理代理和 Rust APO 的生命周期。

use super::*;
use windows::core::IUnknown_Vtbl;
use windows::Win32::Foundation::E_NOINTERFACE;

#[repr(C)]
struct Delegating<I: Interface>
where
    I::Vtable: 'static,
{
    vtable: &'static I::Vtable,
    outer: *mut c_void,
    implementation: I,
}

impl<I: Interface> Delegating<I>
where
    I::Vtable: 'static,
{
    fn new(vtable: &'static I::Vtable, outer: &IUnknown, implementation: I) -> Self {
        Self {
            vtable,
            outer: outer.as_raw(),
            implementation,
        }
    }
}

#[repr(C)]
struct Inner {
    vtable: &'static IUnknown_Vtbl,
    references: AtomicU32,
    apo: Delegating<IAudioProcessingObject>,
    configuration: Delegating<IAudioProcessingObjectConfiguration>,
    realtime: Delegating<IAudioProcessingObjectRT>,
    effects: Delegating<IAudioSystemEffects3>,
}

pub(super) fn new(outer: &IUnknown, apo: IAudioProcessingObject) -> Result<*mut c_void> {
    let inner = Box::new(Inner {
        vtable: &INNER_VTABLE,
        references: AtomicU32::new(1),
        configuration: Delegating::new(&CONFIGURATION_VTABLE, outer, apo.cast()?),
        realtime: Delegating::new(&REALTIME_VTABLE, outer, apo.cast()?),
        effects: Delegating::new(&EFFECTS_VTABLE, outer, apo.cast()?),
        apo: Delegating::new(&APO_VTABLE, outer, apo),
    });
    Ok(Box::into_raw(inner).cast())
}

static INNER_VTABLE: IUnknown_Vtbl = IUnknown_Vtbl {
    QueryInterface: inner_query,
    AddRef: inner_add_ref,
    Release: inner_release,
};

unsafe extern "system" fn inner_query(
    this: *mut c_void,
    iid: *const GUID,
    result: *mut *mut c_void,
) -> HRESULT {
    if result.is_null() {
        return E_POINTER;
    }
    unsafe { result.write(null_mut()) };
    let Some(iid) = (unsafe { iid.as_ref() }) else {
        return E_POINTER;
    };
    let inner = unsafe { &*this.cast::<Inner>() };
    let interface: *mut c_void = match *iid {
        IUnknown::IID => {
            unsafe { inner_add_ref(this) };
            unsafe { result.write(this) };
            return S_OK;
        }
        IAudioProcessingObject::IID => std::ptr::from_ref(&inner.apo).cast_mut().cast(),
        IAudioProcessingObjectConfiguration::IID => {
            std::ptr::from_ref(&inner.configuration).cast_mut().cast()
        }
        IAudioProcessingObjectRT::IID => std::ptr::from_ref(&inner.realtime).cast_mut().cast(),
        IAudioSystemEffects::IID | IAudioSystemEffects2::IID | IAudioSystemEffects3::IID => {
            std::ptr::from_ref(&inner.effects).cast_mut().cast()
        }
        _ => return E_NOINTERFACE,
    };
    unsafe {
        outer_add_ref(interface);
        result.write(interface);
    }
    S_OK
}

unsafe extern "system" fn inner_add_ref(this: *mut c_void) -> u32 {
    let inner = unsafe { &*this.cast::<Inner>() };
    inner.references.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn inner_release(this: *mut c_void) -> u32 {
    let inner = unsafe { &*this.cast::<Inner>() };
    let remaining = inner.references.fetch_sub(1, Ordering::Release) - 1;
    if remaining == 0 {
        std::sync::atomic::fence(Ordering::Acquire);
        drop(unsafe { Box::from_raw(this.cast::<Inner>()) });
    }
    remaining
}

// All delegating interfaces share their first two fields. The outer pointer is borrowed
// for the entire lifetime of the inner object, as required by COM aggregation.
unsafe fn outer(this: *mut c_void) -> (*mut c_void, &'static IUnknown_Vtbl) {
    unsafe {
        let outer = this.cast::<*mut c_void>().add(1).read();
        (outer, &**outer.cast::<*const IUnknown_Vtbl>())
    }
}

unsafe extern "system" fn outer_query(
    this: *mut c_void,
    iid: *const GUID,
    result: *mut *mut c_void,
) -> HRESULT {
    let (outer, vtable) = unsafe { outer(this) };
    unsafe { (vtable.QueryInterface)(outer, iid, result) }
}

unsafe extern "system" fn outer_add_ref(this: *mut c_void) -> u32 {
    let (outer, vtable) = unsafe { outer(this) };
    unsafe { (vtable.AddRef)(outer) }
}

unsafe extern "system" fn outer_release(this: *mut c_void) -> u32 {
    let (outer, vtable) = unsafe { outer(this) };
    unsafe { (vtable.Release)(outer) }
}

const OUTER_VTABLE: IUnknown_Vtbl = IUnknown_Vtbl {
    QueryInterface: outer_query,
    AddRef: outer_add_ref,
    Release: outer_release,
};

// Forward each ABI method to the macro-generated implementation with its own `this` pointer.
macro_rules! forward {
    ($interface:ty, $($method:ident).+ ($($arg:ident : $ty:ty),*) -> $result:ty) => {{
        unsafe extern "system" fn invoke(this: *mut c_void, $($arg: $ty),*) -> $result {
            let implementation = unsafe { &(*this.cast::<Delegating<$interface>>()).implementation };
            unsafe { (implementation.vtable().$($method).+)(implementation.as_raw(), $($arg),*) }
        }
        invoke
    }};
}

static APO_VTABLE: IAudioProcessingObject_Vtbl = IAudioProcessingObject_Vtbl {
    base__: OUTER_VTABLE,
    Reset: forward!(IAudioProcessingObject, Reset() -> HRESULT),
    GetLatency: forward!(IAudioProcessingObject, GetLatency(latency: *mut i64) -> HRESULT),
    GetRegistrationProperties: forward!(IAudioProcessingObject, GetRegistrationProperties(props: *mut *mut APO_REG_PROPERTIES) -> HRESULT),
    Initialize: forward!(IAudioProcessingObject, Initialize(bytes: u32, data: *const u8) -> HRESULT),
    IsInputFormatSupported: forward!(IAudioProcessingObject, IsInputFormatSupported(opposite: *mut c_void, requested: *mut c_void, valid: *mut *mut c_void) -> HRESULT),
    IsOutputFormatSupported: forward!(IAudioProcessingObject, IsOutputFormatSupported(opposite: *mut c_void, requested: *mut c_void, valid: *mut *mut c_void) -> HRESULT),
    GetInputChannelCount: forward!(IAudioProcessingObject, GetInputChannelCount(channels: *mut u32) -> HRESULT),
};

static CONFIGURATION_VTABLE: IAudioProcessingObjectConfiguration_Vtbl =
    IAudioProcessingObjectConfiguration_Vtbl {
        base__: OUTER_VTABLE,
        LockForProcess: forward!(IAudioProcessingObjectConfiguration, LockForProcess(inputs: u32, input: *const *const APO_CONNECTION_DESCRIPTOR, outputs: u32, output: *const *const APO_CONNECTION_DESCRIPTOR) -> HRESULT),
        UnlockForProcess: forward!(IAudioProcessingObjectConfiguration, UnlockForProcess() -> HRESULT),
    };

static REALTIME_VTABLE: IAudioProcessingObjectRT_Vtbl = IAudioProcessingObjectRT_Vtbl {
    base__: OUTER_VTABLE,
    APOProcess: forward!(IAudioProcessingObjectRT, APOProcess(inputs: u32, input: *const *const APO_CONNECTION_PROPERTY, outputs: u32, output: *mut *mut APO_CONNECTION_PROPERTY) -> ()),
    CalcInputFrames: forward!(IAudioProcessingObjectRT, CalcInputFrames(frames: u32) -> u32),
    CalcOutputFrames: forward!(IAudioProcessingObjectRT, CalcOutputFrames(frames: u32) -> u32),
};

static EFFECTS_VTABLE: IAudioSystemEffects3_Vtbl = IAudioSystemEffects3_Vtbl {
    base__: IAudioSystemEffects2_Vtbl {
        base__: IAudioSystemEffects_Vtbl {
            base__: OUTER_VTABLE,
        },
        GetEffectsList: forward!(IAudioSystemEffects3, base__.GetEffectsList(effects: *mut *mut GUID, count: *mut u32, event: HANDLE) -> HRESULT),
    },
    GetControllableSystemEffectsList: forward!(IAudioSystemEffects3, GetControllableSystemEffectsList(effects: *mut *mut AUDIO_SYSTEMEFFECT, count: *mut u32, event: HANDLE) -> HRESULT),
    SetAudioSystemEffectState: forward!(IAudioSystemEffects3, SetAudioSystemEffectState(effect: GUID, state: AUDIO_SYSTEMEFFECT_STATE) -> HRESULT),
};
