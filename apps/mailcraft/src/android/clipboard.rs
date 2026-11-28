// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The system's clipboard on Android (fork-only; FORK.md), in place of the desktop's `clipboard.rs`
//! (`arboard`, which has no Android): Android's `ClipboardManager` through JNI. A copy puts the
//! selection there as HTML and as text (`ClipData.newHtmlText`), and a paste takes the HTML of the
//! first item when it has some (the engine reduces it to its set: nothing in it runs or is
//! fetched), else its text. Pictures are not read from it yet.
//!
//! Android reads the clipboard only for the app in front, which is the one asking here.

use mailcraft_ui_egui::RichClipboard;

use jni::objects::{JObject, JString, JValue};
use jni::{Env, jni_sig, jni_str};

use crate::android::{application, with_env};

/// The most HTML one paste takes, in bytes (the engine's own limit, as on the desktop).
const MAX_HTML: usize = 4 << 20;

/// The system's clipboard. (`display` is the desktop's Wayland display; there is none here.)
pub fn board(display: Option<std::ptr::NonNull<std::ffi::c_void>>) -> Option<Box<dyn RichClipboard>> {
    let _ = display;
    Some(Box::new(Board))
}

struct Board;

/// Text copied in the window (egui's own copy, which reaches no system clipboard on Android), put
/// on the system's clipboard as plain text.
pub fn copy_text(text: &str) {
    let copied = with_env(|env| {
        let manager = manager(env)?;
        let label = env.new_string("MailCraft")?;
        let text = env.new_string(text)?;
        let clip = env
            .call_static_method(
                jni_str!("android/content/ClipData"),
                jni_str!("newPlainText"),
                jni_sig!((java.lang.CharSequence, java.lang.CharSequence) -> android.content.ClipData),
                &[JValue::Object(&label), JValue::Object(&text)],
            )?
            .l()?;
        env.call_method(&manager, jni_str!("setPrimaryClip"), jni_sig!((android.content.ClipData) -> void), &[JValue::Object(&clip)])?.v()
    });
    if let Err(e) = copied {
        log::warn!("the clipboard took nothing: {e}");
    }
}

impl RichClipboard for Board {
    fn put(&self, html: &str, text: &str) -> Result<(), String> {
        with_env(|env| {
            let manager = manager(env)?;
            let label = env.new_string("MailCraft")?;
            let text = env.new_string(text)?;
            let html = env.new_string(html)?;
            let clip = env
                .call_static_method(
                    jni_str!("android/content/ClipData"),
                    jni_str!("newHtmlText"),
                    jni_sig!((java.lang.CharSequence, java.lang.CharSequence, java.lang.String) -> android.content.ClipData),
                    &[JValue::Object(&label), JValue::Object(&text), JValue::Object(&html)],
                )?
                .l()?;
            env.call_method(&manager, jni_str!("setPrimaryClip"), jni_sig!((android.content.ClipData) -> void), &[JValue::Object(&clip)])?.v()
        })
        .inspect_err(|e| log::warn!("the clipboard took nothing: {e}"))
    }

    fn html(&self) -> Option<String> {
        let html = with_env(|env| {
            let Some(item) = first_item(env)? else { return Ok(None) };
            let html = env.call_method(&item, jni_str!("getHtmlText"), jni_sig!(() -> java.lang.String), &[])?.l()?;
            string(env, html)
        })
        .ok()
        .flatten()?;
        (html.len() <= MAX_HTML && !html.trim().is_empty()).then_some(html)
    }

    fn text(&self) -> Option<String> {
        with_env(|env| {
            let Some(item) = first_item(env)? else { return Ok(None) };
            let context = application(env)?;
            let text = env
                .call_method(
                    &item,
                    jni_str!("coerceToText"),
                    jni_sig!((android.content.Context) -> java.lang.CharSequence),
                    &[JValue::Object(&context)],
                )?
                .l()?;
            if text.is_null() {
                return Ok(None);
            }
            let text = env.call_method(&text, jni_str!("toString"), jni_sig!(() -> java.lang.String), &[])?.l()?;
            string(env, text)
        })
        .ok()
        .flatten()
    }
}

/// `context.getSystemService("clipboard")`.
fn manager<'local>(env: &mut Env<'local>) -> jni::errors::Result<JObject<'local>> {
    let context = application(env)?;
    let name = env.new_string("clipboard")?;
    env.call_method(&context, jni_str!("getSystemService"), jni_sig!((java.lang.String) -> java.lang.Object), &[JValue::Object(&name)])?.l()
}

/// The first item of the clip on the clipboard, if there is one.
fn first_item<'local>(env: &mut Env<'local>) -> jni::errors::Result<Option<JObject<'local>>> {
    let manager = manager(env)?;
    let clip = env.call_method(&manager, jni_str!("getPrimaryClip"), jni_sig!(() -> android.content.ClipData), &[])?.l()?;
    if clip.is_null() {
        return Ok(None);
    }
    let count = env.call_method(&clip, jni_str!("getItemCount"), jni_sig!(() -> int), &[])?.i()?;
    if count < 1 {
        return Ok(None);
    }
    let item = env.call_method(&clip, jni_str!("getItemAt"), jni_sig!("(I)Landroid/content/ClipData$Item;"), &[JValue::Int(0)])?.l()?;
    Ok((!item.is_null()).then_some(item))
}

/// A Java string as Rust's, none for `null`.
fn string(env: &mut Env, object: JObject) -> jni::errors::Result<Option<String>> {
    if object.is_null() {
        return Ok(None);
    }
    let text = env.cast_local::<JString>(object)?;
    text.try_to_string(env).map(Some)
}
