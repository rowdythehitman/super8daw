//! Android glue: talks to `MainActivity.java` over JNI.
//!
//! Rust -> Java: plain method calls on the activity (pickers, file copies,
//! keyboard, screen-on). Java -> Rust: the `native*` functions at the bottom,
//! which only set flags / queue results that the UI picks up each frame.

use super::Filter;
use jni::objects::{JClass, JObject, JString, JValue};
use jni::sys::{jboolean, jint};
use jni::{JNIEnv, JavaVM};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

pub static PAUSED: AtomicBool = AtomicBool::new(false);
static CACHE: OnceLock<PathBuf> = OnceLock::new();

/// Called once from `android_main` before the UI starts.
pub fn init(app: &winit::platform::android::activity::AndroidApp) {
    let data = app.internal_data_path().unwrap_or_else(|| PathBuf::from("/data/local/tmp/super8"));
    let cache = data.join("cache");
    let _ = std::fs::create_dir_all(&cache);
    // storage::data_dir() and std::env::temp_dir() follow these
    unsafe {
        std::env::set_var("HOME", &data);
        std::env::set_var("XDG_DATA_HOME", &data);
        std::env::set_var("TMPDIR", &cache);
    }
    let _ = CACHE.set(cache);
}

fn vm() -> Result<JavaVM, String> {
    let ctx = ndk_context::android_context();
    unsafe { JavaVM::from_raw(ctx.vm().cast()) }.map_err(|e| e.to_string())
}

/// Run `f` with a JNI env (attaching this thread if needed) and the activity.
fn with_activity<R>(f: impl FnOnce(&mut JNIEnv, &JObject) -> jni::errors::Result<R>) -> Result<R, String> {
    let vm = vm()?;
    let mut env = vm.attach_current_thread_permanently().map_err(|e| e.to_string())?;
    let activity = unsafe { JObject::from_raw(ndk_context::android_context().context().cast()) };
    let r = f(&mut env, &activity);
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_describe();
        let _ = env.exception_clear();
    }
    r.map_err(|e| e.to_string())
}

/// Call a `String method(String...)` that returns null on success or an error message.
fn call_status(method: &str, sig: &str, args: &[&str]) -> Result<(), String> {
    let res = with_activity(|env, act| {
        let strings: Vec<JObject> = args.iter().map(|a| env.new_string(a).map(JObject::from)).collect::<Result<_, _>>()?;
        let jargs: Vec<JValue> = strings.iter().map(JValue::Object).collect();
        let out = env.call_method(act, method, sig, &jargs)?.l()?;
        if out.is_null() {
            return Ok(None);
        }
        let s: String = env.get_string(&JString::from(out))?.into();
        Ok(Some(s))
    })?;
    match res {
        None => Ok(()),
        Some(e) => Err(e),
    }
}

fn log_err(what: &str, r: Result<(), String>) {
    if let Err(e) = r {
        log::error!("{what}: {e}");
    }
}

pub fn pick_open(id: u32, _filter: &Filter) {
    // Android doesn't know .s8 / .mid reliably by MIME type: show everything,
    // the app checks the file itself.
    let r = with_activity(|env, act| env.call_method(act, "pickOpen", "(I)V", &[JValue::Int(id as i32)]).map(|_| ()));
    if r.is_err() {
        super::push_result(id, None);
    }
    log_err("pickOpen", r);
}

pub fn pick_save(id: u32, filter: &Filter, name: &str) {
    let r = with_activity(|env, act| {
        let n = JObject::from(env.new_string(name)?);
        let m = JObject::from(env.new_string(filter.mime)?);
        env.call_method(act, "pickSave", "(ILjava/lang/String;Ljava/lang/String;)V", &[JValue::Int(id as i32), JValue::Object(&n), JValue::Object(&m)]).map(|_| ())
    });
    if r.is_err() {
        super::push_result(id, None);
    }
    log_err("pickSave", r);
}

pub fn copy_uri_to_cache(uri: &Path, name: &str) -> Result<PathBuf, String> {
    let cache = CACHE.get().cloned().unwrap_or_else(std::env::temp_dir);
    let safe: String = name.chars().map(|c| if c.is_alphanumeric() || c == '.' || c == '-' || c == '_' { c } else { '_' }).collect();
    let dst = cache.join("picked").join(if safe.is_empty() { "file".to_string() } else { safe });
    let _ = std::fs::create_dir_all(dst.parent().unwrap());
    call_status("copyUriToFile", "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;", &[&uri.to_string_lossy(), &dst.to_string_lossy()])?;
    Ok(dst)
}

pub fn copy_file_to_uri(src: &Path, uri: &Path) -> Result<(), String> {
    call_status("copyFileToUri", "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;", &[&src.to_string_lossy(), &uri.to_string_lossy()])
}

pub fn display_name(uri: &Path) -> Option<String> {
    with_activity(|env, act| {
        let u = JObject::from(env.new_string(uri.to_string_lossy())?);
        let out = env.call_method(act, "displayName", "(Ljava/lang/String;)Ljava/lang/String;", &[JValue::Object(&u)])?.l()?;
        if out.is_null() {
            return Ok(None);
        }
        Ok(Some(env.get_string(&JString::from(out))?.into()))
    })
    .ok()
    .flatten()
}

pub fn set_keyboard_visible(visible: bool) {
    log_err("showKeyboard", with_activity(|env, act| env.call_method(act, "showKeyboard", "(Z)V", &[JValue::Bool(visible as u8)]).map(|_| ())));
}

pub fn set_keep_screen_on(on: bool) {
    log_err("setKeepScreenOn", with_activity(|env, act| env.call_method(act, "setKeepScreenOn", "(Z)V", &[JValue::Bool(on as u8)]).map(|_| ())));
}

pub fn finish() {
    log_err("finish", with_activity(|env, act| env.call_method(act, "finish", "()V", &[]).map(|_| ())));
}

// ---------------------------------------------------------------- Java -> Rust

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_super8daw_super8_MainActivity_nativeFileResult(mut env: JNIEnv, _class: JClass, id: jint, uri: JString) {
    let path = if uri.is_null() { None } else { env.get_string(&uri).ok().map(|s| PathBuf::from(String::from(s))) };
    super::push_result(id as u32, path);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_super8daw_super8_MainActivity_nativeSetPaused(_env: JNIEnv, _class: JClass, paused: jboolean) {
    PAUSED.store(paused != 0, Ordering::Relaxed);
}
