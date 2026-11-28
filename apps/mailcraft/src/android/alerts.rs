// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Desktop Alerts on Android (fork-only; FORK.md): the window's new-mail and reminder alerts as
//! Android notifications, through the app's Kotlin `Platform` (`notify`, a channel for each kind).
//! The title and the body are the window's own, already cleaned (`DesktopAlert`); on a locked
//! screen a notification says only "New mail" or "Reminder". A touch on one opens the window on
//! what it is about, as a click on a desktop alert does ([`AlertHost::clicked`]).

use jni::objects::{JLongArray, JValue};
use jni::{jni_sig, jni_str};
use mailcraft_ui_egui::alerts::{AlertHost, AlertKind, AlertTrouble, DesktopAlert};

use crate::android::{platform_class, with_env};

/// The system's notifications for this window.
pub fn host(ctx: egui::Context) -> Option<Box<dyn AlertHost>> {
    let _ = ctx;
    Some(Box::new(Notices))
}

struct Notices;

/// A notification's number for alert `key` (1 is the keep-alive service's).
fn number(key: u64) -> i32 {
    2 + i32::try_from(key % 0x3FFF_FFF0).unwrap_or(0)
}

impl AlertHost for Notices {
    fn show(&self, alert: &DesktopAlert) -> Result<(), String> {
        let reminder = alert.kind == AlertKind::Reminder;
        let key = i64::try_from(alert.key).unwrap_or(i64::MAX);
        let shown = with_env(|env| {
            let class = platform_class(env)?;
            let title = env.new_string(&alert.title)?;
            let body = env.new_string(&alert.body)?;
            env.call_static_method(
                &class,
                jni_str!("notify"),
                jni_sig!("(IZLjava/lang/String;Ljava/lang/String;J)Z"),
                &[JValue::Int(number(alert.key)), JValue::Bool(reminder), JValue::Object(&title), JValue::Object(&body), JValue::Long(key)],
            )?
            .z()
        })?;
        if shown { Ok(()) } else { Err("notifications are turned off for MailCraft".into()) }
    }

    fn trouble(&self) -> Option<AlertTrouble> {
        let allowed = with_env(|env| {
            let class = platform_class(env)?;
            env.call_static_method(&class, jni_str!("notificationsAllowed"), jni_sig!("()Z"), &[])?.z()
        });
        match allowed {
            Ok(false) => Some(AlertTrouble::TurnedOff),
            _ => None,
        }
    }

    fn clicked(&self) -> Vec<u64> {
        with_env(|env| {
            let class = platform_class(env)?;
            let keys = env.call_static_method(&class, jni_str!("takeTouched"), jni_sig!("()[J"), &[])?.l()?;
            let keys = env.cast_local::<JLongArray>(keys)?;
            let n = keys.len(env)?;
            let mut out = vec![0i64; n];
            keys.get_region(env, 0, &mut out)?;
            Ok(out.into_iter().filter_map(|k| u64::try_from(k).ok()).collect())
        })
        .unwrap_or_default()
    }
}
