//! Native accessibility annotations preserve the built-in Win32 providers.
//! IAccPropServices ABI matches the Windows SDK oleacc.h vtable; only the
//! IUnknown release and HWND string/clear methods are used.
use std::{ffi::c_void, ptr::null_mut};
use windows_sys::{
    core::GUID,
    Win32::{
        Foundation::HWND,
        System::{
            Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
            Ole::{OleInitialize, OleUninitialize},
        },
        UI::{
            Accessibility::{CLSID_AccPropServices, PROPID_ACC_NAME},
            WindowsAndMessaging::{CHILDID_SELF, OBJID_CLIENT},
        },
    },
};
const IID: GUID = GUID::from_u128(0x6e26e776_04f0_495d_80e4_3330352e3169);
#[repr(C)]
struct ServiceVtable {
    query: usize,
    add_ref: usize,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    set_prop_value: usize,
    set_prop_server: usize,
    clear_props: usize,
    set_hwnd_prop: usize,
    set_hwnd_prop_str:
        unsafe extern "system" fn(*mut c_void, HWND, u32, u32, GUID, *const u16) -> i32,
    set_hwnd_prop_server: usize,
    clear_hwnd_props:
        unsafe extern "system" fn(*mut c_void, HWND, u32, u32, *const GUID, i32) -> i32,
}
pub(crate) struct OleApartment(bool);
impl OleApartment {
    pub(crate) fn new() -> Self {
        Self(unsafe { OleInitialize(std::ptr::null()) >= 0 })
    }
}
impl Drop for OleApartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe { OleUninitialize() }
        }
    }
}
pub(crate) struct Names(*mut c_void);
impl Names {
    pub(crate) fn new() -> Option<Self> {
        let mut p = null_mut();
        let hr = unsafe {
            CoCreateInstance(
                &CLSID_AccPropServices,
                null_mut(),
                CLSCTX_INPROC_SERVER,
                &IID,
                &mut p,
            )
        };
        if hr >= 0 && !p.is_null() {
            Some(Self(p))
        } else {
            None
        }
    }
    fn vtable(&self) -> &ServiceVtable {
        unsafe { &**(self.0 as *const *const ServiceVtable) }
    }
    pub(crate) fn annotate(&self, hwnd: HWND, name: &str) {
        let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        unsafe {
            (self.vtable().set_hwnd_prop_str)(
                self.0,
                hwnd,
                OBJID_CLIENT as u32,
                CHILDID_SELF,
                PROPID_ACC_NAME,
                wide.as_ptr(),
            );
        }
    }
    pub(crate) fn clear(&self, hwnd: HWND) {
        unsafe {
            (self.vtable().clear_hwnd_props)(
                self.0,
                hwnd,
                OBJID_CLIENT as u32,
                CHILDID_SELF,
                &PROPID_ACC_NAME,
                1,
            );
        }
    }
}
impl Drop for Names {
    fn drop(&mut self) {
        unsafe {
            (self.vtable().release)(self.0);
        }
    }
}
