// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! File dialogs on Android (fork-only; FORK.md), in place of the desktop's `file_dialogs.rs`
//! (`rfd`, which has no Android): the system's own picker, through the app's Kotlin `Platform`
//! (`pick`, whose answer the activity receives), with the same interface as the desktop's.
//!
//! The window works with paths, and Android's picker gives documents (`content:` addresses), so:
//!
//! - **Open, Import, Attach, a picture**: each document picked is copied into a folder of the app's
//!   own cache under a safe name (the composer's caps for what is attached: no more than
//!   [`files::MOST_ATTACHED`] files of [`files::MOST_ATTACHED_BYTES`] together), and the copies' paths
//!   are the answer. A document that can't be read, or is too big, is left out.
//! - **Save As, an export**: the document is made where the owner chose; the answer is a path in the
//!   cache, and once the window has written it (its size stays the same for a moment), the file is
//!   copied into the document and removed.
//! - **A folder** (Save All Attachments): the answer is an empty folder in the cache; each file the
//!   window writes into it is copied into the folder the owner chose. (Importing a folder of
//!   mailboxes isn't offered on Android: the window asks for a folder the same way for both.)

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use jni::objects::{JObjectArray, JString, JValue};
use jni::{jni_sig, jni_str};
use mailcraft_ui_egui::FileDialogRequest;
use mailcraft_ui_egui::files;

use crate::android::{platform_class, with_env};

/// The `Services::file_dialog` hook.
pub type Hook = Box<dyn Fn(FileDialogRequest) -> Receiver<Option<Vec<String>>>>;

/// Shows the dialogs the app queued (each was handed to the system's picker when it was asked for).
pub struct Launcher;

impl Launcher {
    /// Nothing is queued on Android: each request went to the picker when it was made.
    pub fn show(&self, parent: &eframe::Frame) {
        let _ = parent;
    }
}

// What a pick is for: the numbers `Platform.pick` knows.
const OPEN: i32 = 0;
const OPEN_MANY: i32 = 1;
const CREATE: i32 = 2;
const FOLDER: i32 = 3;

/// How long the owner may take in the picker, and the window to write what is saved.
const PATIENCE: Duration = Duration::from_secs(30 * 60);
/// How often the picker's answer, and a file being written, are looked at.
const LOOK: Duration = Duration::from_millis(200);
/// A file being written is taken as written once its size and time stay the same this long.
const SETTLED: Duration = Duration::from_millis(1500);
/// The most of one mailbox, import or `.pst` copied in (what the tablet's storage allows, short of this).
const MOST_OTHER: i64 = 16 << 30;

/// The hook for [`Services::file_dialog`](mailcraft_ui_egui::Services::file_dialog) and its launcher.
pub fn hook(ctx: &egui::Context) -> (Hook, Launcher) {
    let wake = ctx.clone();
    let next = Arc::new(AtomicI64::new(1));
    let hook: Hook = Box::new(move |request| {
        let (answer, rx) = channel();
        let id = next.fetch_add(1, Ordering::Relaxed);
        let (kind, mimes, name) = match &request {
            FileDialogRequest::Open { purpose } => (if request.picks_many() { OPEN_MANY } else { OPEN }, mimes_for(purpose), String::new()),
            FileDialogRequest::Save { name } => (CREATE, Vec::new(), safe_name(name)),
            FileDialogRequest::Folder => (FOLDER, Vec::new(), String::new()),
        };
        let caps = match &request {
            FileDialogRequest::Open { purpose } if purpose == "attach" || purpose.contains("icture") => {
                (files::MOST_ATTACHED, i64::try_from(files::MOST_ATTACHED_BYTES).unwrap_or(i64::MAX))
            }
            _ => (files::MOST_ATTACHED, MOST_OTHER),
        };
        match with_env(|env| pick(env, id, kind, &mimes, &name)) {
            Ok(true) => {
                let wake = wake.clone();
                let spawned = std::thread::Builder::new().name("file picker".into()).spawn(move || {
                    // The window is woken as soon as it has its answer (before a file it saves is
                    // waited for: it is the window that writes it).
                    let answer = move |paths: Option<Vec<String>>| {
                        let _ = answer.send(paths);
                        wake.request_repaint();
                    };
                    answered(id, kind, &name, caps, &answer);
                });
                if let Err(e) = spawned {
                    log::error!("couldn't wait for the file picker: {e}");
                }
            }
            Ok(false) => log::warn!("no window to show the file picker in"),
            Err(e) => log::warn!("the file picker couldn't be shown: {e}"),
        }
        rx
    });
    (hook, Launcher)
}

/// The types the picker offers for what the file is for (Android filters by type, not by name).
fn mimes_for(purpose: &str) -> Vec<String> {
    match purpose {
        "picture" => vec!["image/png".into(), "image/jpeg".into(), "image/gif".into()],
        "bodyPicture" => vec!["image/png".into(), "image/jpeg".into(), "image/gif".into(), "image/webp".into()],
        _ => vec!["*/*".into()],
    }
}

/// `Platform.pick(request, kind, mimes, name)`.
fn pick(env: &mut jni::Env, id: i64, kind: i32, mimes: &[String], name: &str) -> jni::errors::Result<bool> {
    let class = platform_class(env)?;
    let first = env.new_string(mimes.first().map_or("*/*", String::as_str))?;
    let array = env.new_object_array(i32::try_from(mimes.len()).unwrap_or(0), jni_str!("java/lang/String"), &first)?;
    for (i, mime) in mimes.iter().enumerate().skip(1) {
        let m = env.new_string(mime)?;
        array.set_element(env, i, &m)?;
    }
    let name = env.new_string(name)?;
    env.call_static_method(
        &class,
        jni_str!("pick"),
        jni_sig!("(JI[Ljava/lang/String;Ljava/lang/String;)Z"),
        &[JValue::Long(id), JValue::Int(kind), JValue::Object(&array), JValue::Object(&name)],
    )?
    .z()
}

/// Waits for the picker's answer to `id`, and answers the window as the module says.
fn answered(id: i64, kind: i32, name: &str, caps: (usize, i64), answer: &dyn Fn(Option<Vec<String>>)) {
    let Some(documents) = wait_for(id) else {
        answer(None);
        return;
    };
    let Some(cache) = cache_dir(id) else {
        answer(None);
        return;
    };
    match kind {
        CREATE => {
            let Some(document) = documents.first().cloned() else {
                answer(None);
                return;
            };
            let path = cache.join(if name.is_empty() { "file" } else { name });
            answer(Some(vec![path.to_string_lossy().into_owned()]));
            if let Some(written) = when_written(&path) {
                copy_out(&written, &document);
            }
            let _ = std::fs::remove_dir_all(&cache);
        }
        FOLDER => {
            let Some(tree) = documents.first().cloned() else {
                answer(None);
                return;
            };
            answer(Some(vec![cache.to_string_lossy().into_owned()]));
            for written in when_folder_written(&cache) {
                copy_into_folder(&written, &tree);
            }
            let _ = std::fs::remove_dir_all(&cache);
        }
        _ => {
            let (most_files, most_bytes) = caps;
            let mut copied = Vec::new();
            let mut left = most_bytes;
            for (n, document) in documents.iter().take(most_files).enumerate() {
                let name = with_env(|env| display_name(env, document)).ok().flatten().map(|n| safe_name(&n)).unwrap_or_else(|| "file".into());
                let path = cache.join(n.to_string()).join(name);
                match with_env(|env| copy_in(env, document, &path, left)) {
                    Ok(size) if size >= 0 => {
                        left -= size;
                        copied.push(path.to_string_lossy().into_owned());
                    }
                    Ok(-2) => log::warn!("a file picked was larger than may be taken; left out"),
                    other => log::warn!("a file picked couldn't be read; left out ({other:?})"),
                }
            }
            answer((!copied.is_empty()).then_some(copied));
        }
    }
}

/// The documents picked for `id` (none when cancelled, or when the owner took too long).
fn wait_for(id: i64) -> Option<Vec<String>> {
    let start = Instant::now();
    while start.elapsed() < PATIENCE {
        std::thread::sleep(LOOK);
        let answer = with_env(|env| {
            let class = platform_class(env)?;
            let picked = env.call_static_method(&class, jni_str!("answer"), jni_sig!("(J)[Ljava/lang/String;"), &[JValue::Long(id)])?.l()?;
            if picked.is_null() {
                return Ok(None);
            }
            let picked = env.cast_local::<JObjectArray<JString>>(picked)?;
            let n = picked.len(env)?;
            let mut out = Vec::with_capacity(n);
            for i in 0..n {
                let s = picked.get_element(env, i)?;
                out.push(s.try_to_string(env)?);
            }
            Ok(Some(out))
        });
        match answer {
            Ok(Some(documents)) => return (!documents.is_empty()).then_some(documents),
            Ok(None) => {}
            Err(e) => {
                log::warn!("the file picker's answer couldn't be read: {e}");
                return None;
            }
        }
    }
    None
}

/// A fresh folder of the cache for pick `id`.
fn cache_dir(id: i64) -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("XDG_CACHE_HOME")?).join("mailcraft").join("picked").join(id.to_string());
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

/// The file at `path` once the window has written it, or none if it never does.
fn when_written(path: &Path) -> Option<PathBuf> {
    let start = Instant::now();
    let mut last = None;
    let mut since = Instant::now();
    while start.elapsed() < PATIENCE {
        std::thread::sleep(LOOK);
        let now = std::fs::metadata(path).ok().map(|m| (m.len(), m.modified().ok()));
        if now.is_some() && now == last {
            if since.elapsed() >= SETTLED {
                return Some(path.to_path_buf());
            }
        } else {
            last = now;
            since = Instant::now();
        }
    }
    None
}

/// The files the window writes into `dir`, once none has changed for a while (after the first).
fn when_folder_written(dir: &Path) -> Vec<PathBuf> {
    let start = Instant::now();
    let mut last: Vec<(PathBuf, u64)> = Vec::new();
    let mut since = Instant::now();
    while start.elapsed() < PATIENCE {
        std::thread::sleep(LOOK);
        let mut now: Vec<(PathBuf, u64)> = std::fs::read_dir(dir)
            .map(|entries| {
                entries.filter_map(Result::ok).filter_map(|e| Some((e.path(), e.metadata().ok().filter(|m| m.is_file())?.len()))).collect()
            })
            .unwrap_or_default();
        now.sort();
        if !now.is_empty() && now == last {
            if since.elapsed() >= SETTLED {
                return now.into_iter().map(|(p, _)| p).collect();
            }
        } else {
            last = now;
            since = Instant::now();
        }
    }
    Vec::new()
}

/// A name for a file of the cache: no folders, no control characters, nothing the system refuses,
/// and not too long (the end, where the kind is, is kept).
pub(crate) fn safe_name(name: &str) -> String {
    let cleaned: String =
        name.chars().map(|c| if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c }).collect();
    let cleaned = cleaned.trim().trim_matches('.').to_string();
    let chars: Vec<char> = cleaned.chars().collect();
    let kept: String = if chars.len() > 120 { chars.get(chars.len() - 120..).map(|c| c.iter().collect()).unwrap_or_default() } else { cleaned };
    if kept.is_empty() { "file".into() } else { kept }
}

fn display_name(env: &mut jni::Env, document: &str) -> jni::errors::Result<Option<String>> {
    let class = platform_class(env)?;
    let uri = env.new_string(document)?;
    let name =
        env.call_static_method(&class, jni_str!("displayName"), jni_sig!("(Ljava/lang/String;)Ljava/lang/String;"), &[JValue::Object(&uri)])?.l()?;
    if name.is_null() {
        return Ok(None);
    }
    env.cast_local::<JString>(name)?.try_to_string(env).map(Some)
}

fn copy_in(env: &mut jni::Env, document: &str, path: &Path, most: i64) -> jni::errors::Result<i64> {
    let class = platform_class(env)?;
    let uri = env.new_string(document)?;
    let path = env.new_string(path.to_string_lossy())?;
    env.call_static_method(
        &class,
        jni_str!("copyIn"),
        jni_sig!("(Ljava/lang/String;Ljava/lang/String;J)J"),
        &[JValue::Object(&uri), JValue::Object(&path), JValue::Long(most)],
    )?
    .j()
}

fn copy_out(path: &Path, document: &str) {
    let done = with_env(|env| {
        let class = platform_class(env)?;
        let path = env.new_string(path.to_string_lossy())?;
        let uri = env.new_string(document)?;
        env.call_static_method(
            &class,
            jni_str!("copyOut"),
            jni_sig!("(Ljava/lang/String;Ljava/lang/String;)Z"),
            &[JValue::Object(&path), JValue::Object(&uri)],
        )?
        .z()
    });
    if !matches!(done, Ok(true)) {
        log::warn!("what was saved couldn't be written where the owner chose ({done:?})");
    }
}

fn copy_into_folder(path: &Path, tree: &str) {
    let done = with_env(|env| {
        let class = platform_class(env)?;
        let path = env.new_string(path.to_string_lossy())?;
        let uri = env.new_string(tree)?;
        env.call_static_method(
            &class,
            jni_str!("copyIntoFolder"),
            jni_sig!("(Ljava/lang/String;Ljava/lang/String;)Z"),
            &[JValue::Object(&path), JValue::Object(&uri)],
        )?
        .z()
    });
    if !matches!(done, Ok(true)) {
        log::warn!("a file couldn't be written into the folder the owner chose ({done:?})");
    }
}
