// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! New mail while the window is in the background (fork-only; FORK.md).
//!
//! On Android the window's own work (Send/Receive on its timer, the alerts after it) stops when the
//! window goes to the background: eframe draws nothing without a window, and Android freezes an app
//! it has put away. What keeps going are the connections that wait for new mail on an IMAP account's
//! Inbox (IDLE, `Services::idle`), on threads of their own, as long as the program runs. So:
//!
//! - once one waits, the app is asked to keep the program running in the background (its Kotlin
//!   keep-alive service, with a quiet "Checking for new mail" notification);
//! - when one says mail came while the window is in the background, a notification says so, for the
//!   account (its address, the owner's own: nothing of the message, which hasn't been fetched);
//! - what it says reaches the window as before, which brings the mail in when it is in front again.

use std::sync::mpsc::{TrySendError, sync_channel};

use jni::objects::JValue;
use jni::{jni_sig, jni_str};
use mailcraft_model::sync::{IdleNote, SyncRequest};
use mailcraft_ui_egui::{IdleWatch, Services};

use crate::android::{platform_class, with_env};

/// Wraps the host's IDLE watches (`Services::idle`) as the module says.
pub fn adapt(services: &mut Services) {
    let Some(inner) = services.idle.take() else { return };
    services.idle = Some(Box::new(move |request: SyncRequest| {
        let address = request.account.email.clone();
        let watch = inner(request);
        keep_alive();
        let (tx, notes) = sync_channel(16);
        let source = watch.notes;
        let spawned = std::thread::Builder::new().name("idle (android)".into()).spawn(move || {
            while let Ok(note) = source.recv() {
                let arrived = matches!(note, IdleNote::Arrived);
                if arrived && in_background() {
                    new_mail(&address);
                }
                // (News that there is news may be dropped when some is waiting; an end never is.)
                let gone = if arrived { matches!(tx.try_send(note), Err(TrySendError::Disconnected(_))) } else { tx.send(note).is_err() };
                if gone {
                    return;
                }
            }
        });
        if let Err(e) = spawned {
            log::warn!("new mail won't be told of in the background: {e}");
        }
        IdleWatch { stop: watch.stop, notes }
    }));
}

/// Asks the app to keep the program running while its window is in the background.
fn keep_alive() {
    let asked = with_env(|env| {
        let class = platform_class(env)?;
        env.call_static_method(&class, jni_str!("setKeepAlive"), jni_sig!("(Z)V"), &[JValue::Bool(true)])?.v()
    });
    if let Err(e) = asked {
        log::warn!("the program won't be kept running in the background: {e}");
    }
}

fn in_background() -> bool {
    with_env(|env| {
        let class = platform_class(env)?;
        env.call_static_method(&class, jni_str!("isInBackground"), jni_sig!("()Z"), &[])?.z()
    })
    .unwrap_or(false)
}

/// "New mail" for the account `address`, one notification for each account, replaced as more comes.
fn new_mail(address: &str) {
    let number = 0x4000_0000 | (address.bytes().fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b))) & 0x0FFF_FFFF);
    let shown = with_env(|env| {
        let class = platform_class(env)?;
        let title = env.new_string("New mail")?;
        let body = env.new_string(address)?;
        env.call_static_method(
            &class,
            jni_str!("notify"),
            jni_sig!("(IZLjava/lang/String;Ljava/lang/String;J)Z"),
            &[JValue::Int(i32::try_from(number).unwrap_or(2)), JValue::Bool(false), JValue::Object(&title), JValue::Object(&body), JValue::Long(-1)],
        )?
        .z()
    });
    if let Err(e) = shown {
        log::warn!("new mail couldn't be told of: {e}");
    }
}
