// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The desktop program on Android (fork-only, MarsInsanity/mailcraft; FORK.md).
//!
//! The same program as on a computer, built as the library Android's GameActivity loads
//! (`cargo ndk … build -p mailcraft --example mailcraft_android --features android`, packaged by
//! `apps/mailcraft-tablet`). Android calls [`start`] through `android_main` on the program's own
//! thread, which then runs the desktop's `main` with these things done first:
//!
//! - The folders: the desktop keeps its settings, mailbox, logs and caches under
//!   `$XDG_CONFIG_HOME/mailcraft` and the other XDG folders (`mailcraft_control_key::settings_dir`
//!   and the rest), which here point into the app's own private storage, set through Android's
//!   `android.system.Os.setenv` before anything reads them.
//! - The TLS verifier: every certificate is checked by the system's trust manager through
//!   `rustls-platform-verifier`, which needs the app's `Context` once before the first connection.
//! - The window: eframe is handed the activity (`NativeOptions::android_app`, from [`app`]).
//! - The log: winit's own warnings are left out of it (`RUST_LOG`), because winit writes an input
//!   event it doesn't handle into its warning, the keyboard's text among them.
//!
//! The system's own services (the clipboard, opening a link) are reached through JNI with the
//! `jni` crate's safe calls ([`with_env`]); what needs an activity (the file picker, notifications,
//! keeping the program running in the background) through the app's Kotlin `Platform`
//! ([`platform_class`]). Nothing here is `unsafe`.

use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use jni::objects::{JClass, JObject, JValue};
use jni::{Env, JavaVM, jni_sig, jni_str};
use winit::platform::android::activity::AndroidApp;
use winit::platform::android::activity::input::{ImeOptions, InputType, TextInputAction, TextInputState, TextSpan};

/// Desktop alerts as Android's notifications.
pub mod alerts;
/// The connections that wait for new mail, told of while the window is in the background.
pub mod background;
pub mod reminders;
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
    ctx.add_plugin(WindowPlugin::default());
    watch_content_rect(ctx.clone());
    // Mail one pane at a time when the window is narrow (a phone-sized split screen or pop-up).
    mailcraft_ui_egui::mail_view::allow_compact(ctx);
}

/// What the window needs of Android, frame by frame, without the desktop's code knowing:
///
/// - The keyboard's text: GameActivity's input connection keeps what the keyboard typed as a text
///   with a caret (composing, autocorrect, swiping, emoji, any script), which winit doesn't pass
///   on. Each change to it is turned into what egui knows: the text added, Backspace for what was
///   taken away, the arrows to reach it, Enter for a new line (`mailcraft_ui_egui::keyboard_text`). When no field
///   wants the keyboard any more, the connection's text is emptied.
/// - The keyboard on the screen: Android reports the part of the window it leaves visible (the
///   activity resizes for the keyboard, `adjustResize`), which winit doesn't pass on; the window
///   is laid out in that part, so what is being typed is never under the keyboard.
/// - The system's Back is Escape: it closes a menu or a dialog, and in a narrow window goes back
///   from a message to the list (`mail_view::compact`).
/// - Text copied in the window goes to the system's clipboard too (egui keeps it to itself where
///   it has no clipboard of the system's), for pasting into other apps.
/// - The window's timers (Send/Receive on its schedule, reminders, a countdown): a frame egui asks
///   for later is brought about by the thread that watches the visible part, because on Android
///   eframe's own wait for it never wakes the window.
#[derive(Default)]
struct WindowPlugin {
    /// The keyboard's text as it was last turned into events.
    typed: String,
    /// Whether a field wanted the keyboard last frame.
    keyboard_wanted: bool,
    /// Whether the screen was touched this frame (a field touched again shows the keyboard again).
    touched: bool,
    /// Whether the window had the system's focus last frame.
    focused: bool,
    /// The field that last asked for the keyboard (egui's focus then) and what it asked.
    asked: Option<(egui::Id, egui::output::IMEOutput)>,
    /// The part of the window the system left visible last frame, in points.
    visible: Option<egui::Rect>,
}

impl egui::Plugin for WindowPlugin {
    fn debug_name(&self) -> &'static str {
        "mailcraft android window"
    }

    fn input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        self.touched = input
            .events
            .iter()
            .any(|e| matches!(e, egui::Event::PointerButton { pressed: true, .. } | egui::Event::Touch { phase: egui::TouchPhase::Start, .. }));
        if let Some(app) = app() {
            let now = app.text_input_state();
            if now.text != self.typed {
                // (Only for a field that has the keyboard: text left in the connection is never
                // typed into whatever is focused next.)
                if self.keyboard_wanted {
                    let caret = mailcraft_ui_egui::keyboard_text::caret_chars(&now.text, now.selection.end);
                    input.events.extend(mailcraft_ui_egui::keyboard_text::events(&self.typed, &now.text, caret));
                }
                self.typed = now.text;
            }
        }
        let visible = visible_rect(ctx.pixels_per_point());
        if let Some(visible) = visible {
            input.screen_rect = Some(match input.screen_rect {
                Some(screen) => screen.intersect(visible),
                None => visible,
            });
        }
        // The keyboard came up (or the window was made shorter) under a field being typed in:
        // the field is brought into view where it scrolls (a form's body, a long message), as a
        // screen reader asks egui to, so what is typed is seen.
        let shorter = matches!((self.visible, visible), (Some(was), Some(now)) if now.height() < was.height() - 1.0);
        if shorter
            && let Some((id, _)) = self.asked
            && ctx.memory(|m| m.focused()) == Some(id)
        {
            input.events.push(egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
                action: egui::accesskit::Action::ScrollIntoView,
                target_tree: egui::accesskit::TreeId::ROOT,
                target_node: id.accesskit_id(),
                data: None,
            }));
        }
        self.visible = visible;
        for event in &mut input.events {
            if let egui::Event::Key { key, physical_key, .. } = event
                && *key == egui::Key::BrowserBack
            {
                *key = egui::Key::Escape;
                *physical_key = Some(egui::Key::Escape);
            }
        }
    }

    fn output_hook(&mut self, ctx: &egui::Context, output: &mut egui::FullOutput) {
        // A field asks for the keyboard only in a frame it is drawn in with its caret; a frame laid
        // out again for the keyboard's own coming (the window made shorter, a dialog moved) can
        // pass without that, and the keyboard would be put away and come back over and over, the
        // keys touched in between lost. So it stays while the field that asked keeps the focus.
        let focus = ctx.memory(|m| m.focused());
        match (&output.platform_output.ime, &self.asked) {
            (Some(ime), _) => self.asked = focus.map(|id| (id, *ime)),
            (None, Some((id, ime))) if focus == Some(*id) => output.platform_output.ime = Some(*ime),
            (None, _) => self.asked = None,
        }
        let wanted = output.platform_output.ime.is_some();
        let focused = ctx.input(|i| i.focused);
        // winit asks for the keyboard once, when a field takes the keyboard; Android ignores that
        // while the window isn't yet served by the input method (at the start), and a keyboard the
        // owner put away stays away when the field is touched again. So it is asked for again when
        // the field has just taken it, the window has just come into focus, or the screen was
        // touched (a keyboard already showing is left as it is).
        if wanted
            && (!self.keyboard_wanted || (focused && !self.focused) || self.touched)
            && let Some(app) = app()
        {
            app.show_soft_input(true);
        }
        self.focused = focused;
        if wanted != self.keyboard_wanted {
            self.keyboard_wanted = wanted;
            if let Some(app) = app() {
                if wanted {
                    // Sentences, autocorrect, Enter as a new line (Enter alone ends a one-line
                    // field), and never the keyboard's full-screen editor over the window.
                    let kind = InputType::TYPE_CLASS_TEXT
                        | InputType::TYPE_TEXT_FLAG_CAP_SENTENCES
                        | InputType::TYPE_TEXT_FLAG_AUTO_CORRECT
                        | InputType::TYPE_TEXT_FLAG_MULTI_LINE;
                    app.set_ime_editor_info(kind, TextInputAction::None, ImeOptions::IME_FLAG_NO_FULLSCREEN | ImeOptions::IMG_FLAG_NO_EXTRACT_UI);
                } else {
                    // No field wants it: what the keyboard held is forgotten, so the next field
                    // starts from nothing.
                    let empty = TextSpan { start: 0, end: 0 };
                    app.set_text_input_state(TextInputState { text: String::new(), selection: empty, compose_region: None });
                    self.typed.clear();
                }
            }
        }
        // A frame the window asks for later (its timers: Send/Receive, reminders, the clock in a
        // countdown) is brought about by `watch_content_rect`'s thread: on Android, eframe's own
        // wait for it never wakes the window (a repaint asked for now does), so without this the
        // window would do nothing between touches.
        let later = output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|v| v.repaint_delay)
            .filter(|d| *d > Duration::ZERO && *d < Duration::from_secs(24 * 3600))
            .and_then(|d| Instant::now().checked_add(d));
        // (The soonest one asked for is kept: a frame that asks for none doesn't take back what
        // an earlier one asked, as a timer asks only in the frame it was set in.)
        if let Ok(mut next) = NEXT_FRAME.lock() {
            *next = match (*next, later) {
                (Some(asked), Some(now)) => Some(asked.min(now)),
                (asked, now) => asked.or(now),
            };
        }
        for command in &output.platform_output.commands {
            if let egui::OutputCommand::CopyText(text) = command
                && !text.is_empty()
            {
                crate::clipboard::copy_text(text);
            }
        }
    }
}

/// The part of the window nothing of the system covers (the bars, a cutout, the keyboard), in the
/// surface's pixels, as the app's Kotlin last said (`Platform.visibleArea`, looked at by
/// [`watch_content_rect`]'s thread).
static VISIBLE: Mutex<Option<[i32; 4]>> = Mutex::new(None);

/// `Platform.visibleArea()`.
fn visible_area() -> Option<[i32; 4]> {
    with_env(|env| {
        let class = platform_class(env)?;
        let area = env.call_static_method(&class, jni_str!("visibleArea"), jni_sig!("()[I"), &[])?.l()?;
        if area.is_null() {
            return Ok(None);
        }
        let area = env.cast_local::<jni::objects::JIntArray>(area)?;
        let mut out = [0i32; 4];
        if area.len(env)? != 4 {
            return Ok(None);
        }
        area.get_region(env, 0, &mut out)?;
        Ok(Some(out))
    })
    .ok()
    .flatten()
}

/// The part of the window the system leaves visible (the bars and the keyboard's room taken off),
/// in points; none before the window is there.
fn visible_rect(pixels_per_point: f32) -> Option<egui::Rect> {
    let [left, top, right, bottom] = VISIBLE.lock().ok().and_then(|v| *v)?;
    if right <= left || bottom <= top || pixels_per_point <= 0.0 {
        return None;
    }
    let p = |v: i32| v as f32 / pixels_per_point;
    Some(egui::Rect::from_min_max(egui::pos2(p(left), p(top)), egui::pos2(p(right), p(bottom))))
}

/// The soonest frame the window asked to be drawn later and hasn't had yet.
static NEXT_FRAME: Mutex<Option<Instant>> = Mutex::new(None);

/// winit doesn't pass on a change of the visible part (the keyboard coming or going) nor of the
/// keyboard's text, so a thread looks for one thirty times a second and has the window laid out
/// again when either changes; it also brings about a frame the window asked for later
/// ([`NEXT_FRAME`]). It ends with the run's window.
fn watch_content_rect(ctx: egui::Context) {
    let spawned = std::thread::Builder::new().name("content area".into()).spawn(move || {
        let mut last = None;
        loop {
            std::thread::sleep(Duration::from_millis(33));
            let still_ours = RUN.lock().is_ok_and(|run| run.window.as_ref().is_some_and(|w| w == &ctx));
            if !still_ours {
                return;
            }
            let area = visible_area();
            if let Ok(mut held) = VISIBLE.lock() {
                *held = area;
            }
            let now = app().map(|a| (area, a.text_input_state().text));
            let due = NEXT_FRAME.lock().ok().and_then(|mut next| next.take_if(|at| *at <= Instant::now())).is_some();
            if now != last || due {
                last = now;
                ctx.request_repaint();
            }
        }
    });
    if let Err(e) = spawned {
        log::warn!("the keyboard's room won't be followed: {e}");
    }
}

/// Offers the file at `path` (an attachment the owner asked to open, written by `opened_files` into
/// the program's own folder for that) to the apps that open its kind, through the FileProvider, as
/// `file_launcher::open_detached` opens it with the system's program on a computer.
pub fn open_file(path: &Path) -> std::io::Result<()> {
    let opened = with_env(|env| {
        let class = platform_class(env)?;
        let path = env.new_string(path.to_string_lossy())?;
        env.call_static_method(&class, jni_str!("open"), jni_sig!("(Ljava/lang/String;)Z"), &[JValue::Object(&path)])?.z()
    });
    match opened {
        Ok(true) => Ok(()),
        Ok(false) => Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "no app opens files of this kind")),
        Err(e) => Err(std::io::Error::other(e)),
    }
}

/// How long a provider's sign-in page in the browser keeps the program running in the background.
const SIGN_IN_TIME: Duration = Duration::from_secs(10 * 60);

/// Whether `url` is a provider's sign-in page whose answer comes back to this program's loopback
/// address (OAuth for native apps, RFC 8252: `redirect_uri` is `http://127.0.0.1:…` or
/// `http://localhost:…`, with PKCE), as `mailcraft_net::oauth` opens one.
fn is_sign_in_page(url: &str) -> bool {
    url.starts_with("https://")
        && url.contains("code_challenge=")
        && ["redirect_uri=http%3A%2F%2F127.0.0.1", "redirect_uri=http%3A%2F%2Flocalhost", "redirect_uri=http%3A%2F%2F%5B%3A%3A1%5D"]
            .iter()
            .any(|loopback| url.contains(loopback))
}

/// Opens a web page, a `mailto:` or a `tel:` address with the app the system has for it
/// (`Intent.ACTION_VIEW`), as `browser::system_open` does on a computer. Whether one took it.
///
/// A provider's sign-in page keeps the program running for a while: the owner is in the browser,
/// MailCraft in the background, and the page's answer comes to MailCraft's loopback address, which a
/// program Android has frozen doesn't answer.
pub fn open_url(url: &str) -> bool {
    if is_sign_in_page(url) {
        let kept = with_env(|env| {
            let class = platform_class(env)?;
            let millis = i64::try_from(SIGN_IN_TIME.as_millis()).unwrap_or(i64::MAX);
            env.call_static_method(&class, jni_str!("keepAliveWhileSigningIn"), jni_sig!("(J)V"), &[JValue::Long(millis)])?.v()
        });
        if let Err(e) = kept {
            log::warn!("the program may be frozen while the owner signs in: {e}");
        }
    }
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

/// The window's event loop on Android, in place of `eframe::run_native`: the same eframe app, behind
/// a guard that holds back the window's events until the window exists. eframe takes a window event
/// that comes before its app is running for the end of the program and leaves (`window_event`:
/// "running is removed to get ready for exiting"), and GameActivity tells of a change of
/// configuration before the first window, which winit passes on as one.
pub fn run_window(mut options: eframe::NativeOptions, creator: eframe::AppCreator<'_>) -> eframe::Result {
    use winit::platform::android::EventLoopBuilderExtAndroid as _;
    let activity = options.android_app.take().ok_or_else(|| eframe::Error::AppCreation("no activity to show the window in".into()))?;
    let event_loop = winit::event_loop::EventLoop::<eframe::UserEvent>::with_user_event().with_android_app(activity).build()?;
    let mut guarded = UntilResumed { app: eframe::create_native("MailCraft", options, creator, &event_loop), resumed: false };
    event_loop.run_app(&mut guarded)?;
    Ok(())
}

/// eframe's app, given the window's events only once the window has been made (`resumed`).
struct UntilResumed<'a> {
    app: eframe::EframeWinitApplication<'a>,
    resumed: bool,
}

impl winit::application::ApplicationHandler<eframe::UserEvent> for UntilResumed<'_> {
    fn resumed(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        self.resumed = true;
        self.app.resumed(event_loop);
    }

    fn window_event(
        &mut self,
        event_loop: &winit::event_loop::ActiveEventLoop,
        window_id: winit::window::WindowId,
        event: winit::event::WindowEvent,
    ) {
        if self.resumed {
            self.app.window_event(event_loop, window_id, event);
        }
    }

    fn new_events(&mut self, event_loop: &winit::event_loop::ActiveEventLoop, cause: winit::event::StartCause) {
        self.app.new_events(event_loop, cause);
    }

    fn user_event(&mut self, event_loop: &winit::event_loop::ActiveEventLoop, event: eframe::UserEvent) {
        self.app.user_event(event_loop, event);
    }

    fn device_event(&mut self, event_loop: &winit::event_loop::ActiveEventLoop, device_id: winit::event::DeviceId, event: winit::event::DeviceEvent) {
        self.app.device_event(event_loop, device_id, event);
    }

    fn about_to_wait(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        self.app.about_to_wait(event_loop);
    }

    fn suspended(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        self.app.suspended(event_loop);
    }

    fn exiting(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        self.app.exiting(event_loop);
    }

    fn memory_warning(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        self.app.memory_warning(event_loop);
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
        // The desktop's own filter (`logging::DEFAULT_FILTER`), with winit kept to its errors: its
        // warning for an input event it doesn't handle prints the event, the keyboard's text and all.
        if std::env::var_os("RUST_LOG").is_none() {
            set_env(env, "RUST_LOG", "warn,mailcraft*=info,winit=error")?;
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

/// The app's Kotlin `work.mailcraft.tablet.Platform`, through the app's own class loader (a thread
/// of the program's finds only the system's classes by name).
pub fn platform_class<'local>(env: &mut Env<'local>) -> jni::errors::Result<JClass<'local>> {
    let context = application(env)?;
    let loader = env.call_method(&context, jni_str!("getClassLoader"), jni_sig!(() -> java.lang.ClassLoader), &[])?.l()?;
    let name = env.new_string("work.mailcraft.tablet.Platform")?;
    let class = env.call_method(&loader, jni_str!("loadClass"), jni_sig!((java.lang.String) -> java.lang.Class), &[JValue::Object(&name)])?.l()?;
    env.cast_local::<JClass>(class)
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
