//! An external display, as `Monitor.java` finds it.

use std::sync::{Mutex, OnceLock, PoisonError};

use android_activity::{AndroidApp, AndroidAppWaker};
use jni::{
    objects::{JClass, JObject},
    JNIEnv,
};
use ndk::native_window::NativeWindow;

/// What nobody has taken yet: a window, or that it is gone.
static NEWS: Mutex<Option<Option<NativeWindow>>> = Mutex::new(None);
static WAKER: OnceLock<AndroidAppWaker> = OnceLock::new();

/// Before Android tells about displays.
pub fn start(app: &AndroidApp) {
    let _ = WAKER.set(app.create_waker());
}

/// Its window if there is another one since the last time, or none if it is gone.
pub fn take_change() -> Option<Option<NativeWindow>> {
    NEWS.lock().unwrap_or_else(PoisonError::into_inner).take()
}

#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_arcade_Monitor_nativeOnChanged(
    env: JNIEnv,
    _class: JClass,
    surface: JObject,
) {
    let window = match surface.is_null() {
        true => None,
        false => unsafe { NativeWindow::from_surface(env.get_raw(), surface.as_raw()) },
    };
    *NEWS.lock().unwrap_or_else(PoisonError::into_inner) = Some(window);
    if let Some(waker) = WAKER.get() {
        waker.wake();
    }
}
