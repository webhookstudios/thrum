//! Files opened from the Finder on macOS.

use std::ffi::{CStr, c_char, c_void};
use std::io::Write;
use std::sync::Mutex;

type Id = *mut c_void;
type Sel = *const c_void;

#[link(name = "objc")]
unsafe extern "C" {
    fn objc_getClass(name: *const c_char) -> Id;
    fn sel_registerName(name: *const c_char) -> Sel;
    fn class_addMethod(class: Id, name: Sel, imp: *const c_void, types: *const c_char) -> u8;
    fn objc_msgSend();
}

static OPENED: Mutex<Vec<String>> = Mutex::new(Vec::new());
static WAKE: Mutex<Option<Box<dyn Fn() + Send>>> = Mutex::new(None);

unsafe fn get(object: Id, message: &CStr) -> Id {
    unsafe {
        let send: unsafe extern "C" fn(Id, Sel) -> Id =
            std::mem::transmute(objc_msgSend as *const c_void);
        send(object, sel_registerName(message.as_ptr()))
    }
}

unsafe fn set(object: Id, message: &CStr, value: Id) {
    unsafe {
        let send: unsafe extern "C" fn(Id, Sel, Id) =
            std::mem::transmute(objc_msgSend as *const c_void);
        send(object, sel_registerName(message.as_ptr()), value);
    }
}

unsafe fn count(array: Id) -> usize {
    unsafe {
        let send: unsafe extern "C" fn(Id, Sel) -> usize =
            std::mem::transmute(objc_msgSend as *const c_void);
        send(array, sel_registerName(c"count".as_ptr()))
    }
}

unsafe fn item(array: Id, at: usize) -> Id {
    unsafe {
        let send: unsafe extern "C" fn(Id, Sel, usize) -> Id =
            std::mem::transmute(objc_msgSend as *const c_void);
        send(array, sel_registerName(c"objectAtIndex:".as_ptr()), at)
    }
}

unsafe fn location(url: Id) -> Option<String> {
    unsafe {
        let is_file: unsafe extern "C" fn(Id, Sel) -> u8 =
            std::mem::transmute(objc_msgSend as *const c_void);
        let file = is_file(url, sel_registerName(c"isFileURL".as_ptr())) != 0;
        let text = get(url, if file { c"path" } else { c"absoluteString" });
        if text.is_null() {
            return None;
        }
        let bytes = get(text, c"UTF8String") as *const c_char;
        (!bytes.is_null()).then(|| CStr::from_ptr(bytes).to_string_lossy().into_owned())
    }
}

unsafe extern "C" fn open_urls(_delegate: Id, _cmd: Sel, _app: Id, urls: Id) {
    let found: Vec<String> =
        unsafe { (0..count(urls)).filter_map(|i| location(item(urls, i))).collect() };
    if found.is_empty() {
        return;
    }
    if let Some(log) = std::env::var_os("THRUM_OPENED_LOG")
        && let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(log)
    {
        for one in &found {
            let _ = writeln!(file, "{one}");
        }
    }
    OPENED.lock().unwrap_or_else(|e| e.into_inner()).extend(found);
    if let Some(wake) = WAKE.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        wake();
    }
}

pub fn install() -> bool {
    unsafe {
        let class = objc_getClass(c"WinitApplicationDelegate".as_ptr());
        if class.is_null() {
            return false;
        }
        let selector = sel_registerName(c"application:openURLs:".as_ptr());
        if class_addMethod(class, selector, open_urls as *const c_void, c"v@:@@".as_ptr()) == 0 {
            return false;
        }
        let app = get(objc_getClass(c"NSApplication".as_ptr()), c"sharedApplication");
        let delegate = get(app, c"delegate");
        if !delegate.is_null() {
            set(app, c"setDelegate:", std::ptr::null_mut());
            set(app, c"setDelegate:", delegate);
        }
        true
    }
}

pub fn on_open(wake: impl Fn() + Send + 'static) {
    *WAKE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(wake));
}

pub fn take() -> Vec<String> {
    std::mem::take(&mut *OPENED.lock().unwrap_or_else(|e| e.into_inner()))
}
