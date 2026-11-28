// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The desktop program on Android (fork-only, MarsInsanity/mailcraft; FORK.md).
//!
//! The same program as on a computer, built as the library Android's NativeActivity loads
//! (`cargo ndk … build -p mailcraft --example mailcraft_android --features android`, packaged by
//! `apps/mailcraft-tablet`). Android calls [`start`] through `android_main` on the program's own
//! thread, which then runs the desktop's `main` with three things done first:
//!
//! - The folders: the desktop keeps its settings, mailbox, logs and caches under
//!   `$XDG_CONFIG_HOME/mailcraft` and the other XDG folders (`mailcraft_control_key::settings_dir`
//!   and the rest), which here point into the app's own private storage, set through Android's
//!   `android.system.Os.setenv` before anything reads them.
//! - The TLS verifier: every certificate is checked by the system's trust manager through
//!   `rustls-platform-verifier`, which needs the app's `Context` once before the first connection.
//! - The window: eframe is handed the activity (`NativeOptions::android_app`, from [`app`]).
//!
//! The system's own services (the clipboard, opening a link) are reached through JNI with the
//! `jni` crate's safe calls ([`with_env`]); nothing here is `unsafe`.

use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

use jni::objects::{JObject, JValue};
use jni::{Env, JavaVM, jni_sig, jni_str};
use winit::platform::android::activity::AndroidApp;

/// The credential store: secrets sealed by a key in the Android Keystore.
pub mod secrets;

mailcraft_android_entry::android_main!(AndroidApp => start);

/// The activity the system started the program in. Replaced at every start: Android may start the
/// program's thread again in the same process when the owner comes back to it.
static APP: Mutex<Option<AndroidApp>> = Mutex::new(None);

/// The activity for eframe's window (`NativeOptions::android_app`).
pub fn app() -> Option<AndroidApp> {
    APP.lock().ok().and_then(|app| app.clone())
}

/// The run of the program on an activity: whether one is under way, and its window's context.
/// Android can end an activity and start another in the same process (the program's thread is
/// started again for it); winit doesn't tell the program the first one ended, so its window would
/// stay open on an activity nobody sees and hold the mailbox, and the new one would hand over to
/// it and show nothing. So a new start closes the run before it first (`ending_earlier`).
#[derive(Default)]
struct Run {
    under_way: bool,
    window: Option<egui::Context>,
}

static RUN: Mutex<Run> = Mutex::new(Run { under_way: false, window: None });
static RUN_ENDED: Condvar = Condvar::new();

/// How long an earlier run is given to save and close before the process ends instead.
const EARLIER_RUN_GRACE: Duration = Duration::from_secs(8);

/// The window of this run is open: its context, to close it if Android starts the program again,
/// and what the window needs of Android each frame ([`WindowPlugin`]).
pub fn window_opened(ctx: &egui::Context) {
    if let Ok(mut run) = RUN.lock() {
        run.window = Some(ctx.clone());
    }
    ctx.add_plugin(WindowPlugin);
    watch_content_rect(ctx.clone());
    // Mail one pane at a time when the window is narrow (a phone-sized split screen or pop-up).
    mailcraft_ui_egui::mail_view::allow_compact(ctx);
}

/// What the window needs of Android, frame by frame, without the desktop's code knowing:
///
/// - The keyboard on the screen: Android reports the part of the window it leaves visible (the
///   activity resizes for the keyboard, `adjustResize`), which winit doesn't pass on; the window
///   is laid out in that part, so what is being typed is never under the keyboard.
/// - The system's Back is Escape: it closes a menu or a dialog, and in a narrow window goes back
///   from a message to the list (`mail_view::compact`).
/// - Text copied in the window goes to the system's clipboard too (egui keeps it to itself where
///   it has no clipboard of the system's), for pasting into other apps.
#[derive(Default)]
struct WindowPlugin;

impl egui::Plugin for WindowPlugin {
    fn debug_name(&self) -> &'static str {
        "mailcraft android window"
    }

    fn input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        if let Some(visible) = visible_rect(ctx.pixels_per_point()) {
            input.screen_rect = Some(match input.screen_rect {
                Some(screen) => screen.intersect(visible),
                None => visible,
            });
        }
        for event in &mut input.events {
            if let egui::Event::Key { key, physical_key, .. } = event
                && *key == egui::Key::BrowserBack
            {
                *key = egui::Key::Escape;
                *physical_key = Some(egui::Key::Escape);
            }
        }
    }

    fn output_hook(&mut self, _ctx: &egui::Context, output: &mut egui::FullOutput) {
        for command in &output.platform_output.commands {
            if let egui::OutputCommand::CopyText(text) = command
                && !text.is_empty()
            {
                crate::clipboard::copy_text(text);
            }
        }
    }
}

/// The part of the window Android leaves visible (the keyboard's room taken off), in points; none
/// before the window is there.
fn visible_rect(pixels_per_point: f32) -> Option<egui::Rect> {
    let app = app()?;
    let r = app.content_rect();
    if r.right <= r.left || r.bottom <= r.top || pixels_per_point <= 0.0 {
        return None;
    }
    let p = |v: i32| v as f32 / pixels_per_point;
    Some(egui::Rect::from_min_max(egui::pos2(p(r.left), p(r.top)), egui::pos2(p(r.right), p(r.bottom))))
}

/// winit doesn't pass on a change of the visible part (the keyboard coming or going), so a thread
/// looks for one four times a second and has the window laid out again when it changes. It ends
/// with the run's window.
fn watch_content_rect(ctx: egui::Context) {
    let spawned = std::thread::Builder::new().name("content area".into()).spawn(move || {
        let mut last = None;
        loop {
            std::thread::sleep(Duration::from_millis(250));
            let still_ours = RUN.lock().is_ok_and(|run| run.window.as_ref().is_some_and(|w| w == &ctx));
            if !still_ours {
                return;
            }
            let now = app().map(|a| {
                let r = a.content_rect();
                (r.left, r.top, r.right, r.bottom)
            });
            if now != last {
                last = now;
                ctx.request_repaint();
            }
        }
    });
    if let Err(e) = spawned {
        log::warn!("the keyboard's room won't be followed: {e}");
    }
}

/// Opens a web page, a `mailto:` or a `tel:` address with the app the system has for it
/// (`Intent.ACTION_VIEW`), as `browser::system_open` does on a computer. Whether one took it.
pub fn open_url(url: &str) -> bool {
    let opened = with_env(|env| {
        let context = application(env)?;
        let text = env.new_string(url)?;
        let uri = env
            .call_static_method(
                jni_str!("android/net/Uri"),
                jni_str!("parse"),
                jni_sig!((java.lang.String) -> android.net.Uri),
                &[JValue::Object(&text)],
            )?
            .l()?;
        let action = env.new_string("android.intent.action.VIEW")?;
        let intent = env.new_object(
            jni_str!("android/content/Intent"),
            jni_sig!((java.lang.String, android.net.Uri) -> void),
            &[JValue::Object(&action), JValue::Object(&uri)],
        )?;
        // FLAG_ACTIVITY_NEW_TASK: started from the application's context, not an activity's.
        env.call_method(&intent, jni_str!("addFlags"), jni_sig!((int) -> android.content.Intent), &[JValue::Int(0x1000_0000)])?;
        env.call_method(&context, jni_str!("startActivity"), jni_sig!((android.content.Intent) -> void), &[JValue::Object(&intent)])?.v()
    });
    match opened {
        Ok(()) => true,
        Err(e) => {
            log::warn!("no app opened the address: {e}");
            false
        }
    }
}

/// The program's entry on Android: the folders and the verifier, then the desktop's own `main`.
fn start(app: AndroidApp) {
    ending_earlier();
    if let Ok(mut held) = APP.lock() {
        *held = Some(app.clone());
    }
    if let Err(e) = prepare(&app) {
        // (Before the log exists: said to the system's log through standard error.)
        eprintln!("MailCraft: Android setup: {e}");
    }
    if let Err(e) = crate::main() {
        log::error!("MailCraft stopped: {e}");
    }
    if let Ok(mut run) = RUN.lock() {
        *run = Run::default();
    }
    RUN_ENDED.notify_all();
}

/// A run still under way on an activity Android has ended is asked to close (it saves on its way
/// out, as on a computer) and waited for. One that doesn't close in time (something unsaved being
/// asked about in a window nobody can see) ends with the process: what was saved is kept, and the
/// next start opens it.
fn ending_earlier() {
    let Ok(mut run) = RUN.lock() else { return };
    if run.under_way {
        log::info!("Android started the window again: closing the run before it");
        if let Some(ctx) = &run.window {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            ctx.request_repaint();
        }
        let waited = RUN_ENDED.wait_timeout_while(run, EARLIER_RUN_GRACE, |run| run.under_way);
        match waited {
            Ok((ended, timeout)) if !timeout.timed_out() => run = ended,
            _ => {
                log::warn!("the run before didn't close in time: ending the process");
                std::process::exit(0);
            }
        }
    }
    run.under_way = true;
}

/// The XDG folders inside the app's private storage, made, and set in the process's environment;
/// then the TLS verifier.
fn prepare(app: &AndroidApp) -> Result<(), String> {
    let data = app.internal_data_path().ok_or("the system gave no folder for the app's data")?;
    let folders = folders(&data);
    for (_, path) in &folders {
        std::fs::create_dir_all(path).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    with_env(|env| {
        for (name, path) in &folders {
            set_env(env, name, &path.to_string_lossy())?;
        }
        let context = application(env)?;
        rustls_platform_verifier::android::init_with_env(env, context)
    })
}

/// Where the desktop's folders go, under the app's private `files` folder.
pub(crate) fn folders(data: &Path) -> [(&'static str, PathBuf); 6] {
    [
        ("HOME", data.to_path_buf()),
        ("XDG_CONFIG_HOME", data.join("config")),
        ("XDG_DATA_HOME", data.join("share")),
        ("XDG_STATE_HOME", data.join("state")),
        ("XDG_CACHE_HOME", data.join("cache")),
        ("TMPDIR", data.join("tmp")),
    ]
}

/// Runs `f` with this thread attached to the Java VM (attached first if it isn't). The VM is the
/// one `android-activity` registered before `android_main`.
pub fn with_env<T>(f: impl FnOnce(&mut Env) -> jni::errors::Result<T>) -> Result<T, String> {
    let vm = JavaVM::singleton().map_err(|e| e.to_string())?;
    vm.attach_current_thread(|env| f(env)).map_err(|e: jni::errors::Error| e.to_string())
}

/// The app's `Application`, a `Context` for the system's services.
pub fn application<'local>(env: &mut Env<'local>) -> jni::errors::Result<JObject<'local>> {
    env.call_static_method(jni_str!("android/app/ActivityThread"), jni_str!("currentApplication"), jni_sig!(() -> android.app.Application), &[])?.l()
}

/// `android.system.Os.setenv(name, value, true)`.
fn set_env(env: &mut Env, name: &str, value: &str) -> jni::errors::Result<()> {
    let name = env.new_string(name)?;
    let value = env.new_string(value)?;
    env.call_static_method(
        jni_str!("android/system/Os"),
        jni_str!("setenv"),
        jni_sig!((java.lang.String, java.lang.String, boolean) -> void),
        &[JValue::Object(&name), JValue::Object(&value), JValue::Bool(true)],
    )?
    .v()
}
