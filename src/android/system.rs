//! What only Java can ask of Android.

use std::{
    fs::{self, File},
    os::fd::FromRawFd,
    path::Path,
};

use android_activity::AndroidApp;
use anyhow::{Context, Result};
use jni::{
    objects::{JObject, JString, JValue},
    JNIEnv, JavaVM,
};

fn with_java<T>(app: &AndroidApp, run: impl FnOnce(&mut JNIEnv, &JObject) -> Result<T>) -> Result<T> {
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast())? };
    let mut env = vm.attach_current_thread()?;
    let activity = unsafe { JObject::from_raw(app.activity_as_ptr().cast()) };
    env.with_local_frame(32, |env| {
        let result = run(env, &activity);
        // One that stays would end the app at the next call.
        if env.exception_check()? {
            env.exception_describe()?;
            env.exception_clear()?;
        }
        result
    })
}

/// Where Android put the programs of the app.
pub fn library_folder(app: &AndroidApp) -> Result<String> {
    with_java(app, |env, activity| {
        let call = "()Landroid/content/pm/ApplicationInfo;";
        let info = env.call_method(activity, "getApplicationInfo", call, &[])?.l()?;
        let folder = env.get_field(info, "nativeLibraryDir", "Ljava/lang/String;")?.l()?;
        Ok(env.get_string(&JString::from(folder))?.into())
    })
}

/// Shows Android's files. What the user chooses comes with [`picked`].
pub fn pick(app: &AndroidApp) -> Result<()> {
    with_java(app, |env, activity| Ok(env.call_method(activity, "pick", "()V", &[])?.v()?))
}

/// The addresses of the files that were chosen, or that another app opened with this one, once.
pub fn picked(files: &Path) -> Vec<String> {
    let note = files.join("picked");
    let addresses = fs::read_to_string(&note).unwrap_or_default();
    let _ = fs::remove_file(note);
    addresses.lines().map(str::to_owned).collect()
}

fn uri<'a>(env: &mut JNIEnv<'a>, address: &str) -> Result<JObject<'a>> {
    let address = env.new_string(address)?;
    let parse = "(Ljava/lang/String;)Landroid/net/Uri;";
    Ok(env.call_static_method("android/net/Uri", "parse", parse, &[(&address).into()])?.l()?)
}

fn resolver<'a>(env: &mut JNIEnv<'a>, activity: &JObject) -> Result<JObject<'a>> {
    let call = "()Landroid/content/ContentResolver;";
    Ok(env.call_method(activity, "getContentResolver", call, &[])?.l()?)
}

/// Shows a page in the browser.
pub fn browse(app: &AndroidApp, address: &str) -> Result<()> {
    with_java(app, |env, activity| {
        let (uri, action) = (uri(env, address)?, env.new_string("android.intent.action.VIEW")?);
        let call = "(Ljava/lang/String;Landroid/net/Uri;)V";
        let intent = env.new_object("android/content/Intent", call, &[(&action).into(), (&uri).into()])?;
        env.call_method(activity, "startActivity", "(Landroid/content/Intent;)V", &[(&intent).into()])?;
        Ok(())
    })
}

pub fn file_name(app: &AndroidApp, address: &str) -> String {
    let asked = with_java(app, |env, activity| {
        let (uri, resolver) = (uri(env, address)?, resolver(env, activity)?);
        let column = env.new_string("_display_name")?;
        let columns = env.new_object_array(1, "java/lang/String", &column)?;
        let null = JObject::null();
        let cursor = env.call_method(
            resolver,
            "query",
            "(Landroid/net/Uri;[Ljava/lang/String;Ljava/lang/String;[Ljava/lang/String;Ljava/lang/String;)Landroid/database/Cursor;",
            &[(&uri).into(), (&columns).into(), (&null).into(), (&null).into(), (&null).into()],
        )?.l()?;
        anyhow::ensure!(!cursor.is_null(), "no answer");
        let has_one = env.call_method(&cursor, "moveToFirst", "()Z", &[])?.z()?;
        let name = match has_one {
            true => env.call_method(&cursor, "getString", "(I)Ljava/lang/String;", &[JValue::Int(0)])?.l()?,
            false => JObject::null(),
        };
        let name = (!name.is_null()).then(|| env.get_string(&JString::from(name)).map(String::from));
        env.call_method(&cursor, "close", "()V", &[])?;
        Ok(name.context("no name")??)
    });
    asked.unwrap_or_else(|_| address.rsplit('/').next().unwrap_or_default().to_owned())
}

pub fn open(app: &AndroidApp, address: &str) -> Result<File> {
    with_java(app, |env, activity| {
        let (uri, resolver) = (uri(env, address)?, resolver(env, activity)?);
        let mode = env.new_string("r")?;
        let call = "(Landroid/net/Uri;Ljava/lang/String;)Landroid/os/ParcelFileDescriptor;";
        let file = env.call_method(resolver, "openFileDescriptor", call, &[(&uri).into(), (&mode).into()]);
        let file = file.context("Android doesn't open the file.")?.l()?;
        let fd = env.call_method(file, "detachFd", "()I", &[])?.i()?;
        Ok(unsafe { File::from_raw_fd(fd) })
    })
}

/// Tells the game controllers and displays that come and go to `controllers` and `monitor`.
pub fn watch(app: &AndroidApp) -> Result<()> {
    with_java(app, |env, activity| Ok(env.call_method(activity, "watch", "()V", &[])?.v()?))
}

/// A button on the screen was pressed.
pub fn tick(app: &AndroidApp) -> Result<()> {
    with_java(app, |env, activity| Ok(env.call_method(activity, "tick", "()V", &[])?.v()?))
}

fn switch(app: &AndroidApp, what: &str, on: bool) -> Result<()> {
    with_java(app, |env, activity| {
        env.call_method(activity, what, "(Z)V", &[JValue::Bool(on as u8)])?;
        Ok(())
    })
}

pub fn show_keyboard(app: &AndroidApp, show: bool) -> Result<()> {
    switch(app, "keyboard", show)
}

/// Android then tells which way the mouse goes, also at the edge of the screen.
pub fn capture(app: &AndroidApp, on: bool) -> Result<()> {
    switch(app, "capture", on)
}

/// What cameras take of the left, top, right and bottom, and whether the keyboard is shown.
pub fn insets(app: &AndroidApp) -> Result<([f32; 4], bool)> {
    with_java(app, |env, activity| {
        let sides = env.call_method(activity, "insets", "()[I", &[])?.l()?;
        let mut all = [0; 5];
        env.get_int_array_region(jni::objects::JIntArray::from(sides), 0, &mut all)?;
        Ok(([all[0] as f32, all[1] as f32, all[2] as f32, all[3] as f32], all[4] != 0))
    })
}
