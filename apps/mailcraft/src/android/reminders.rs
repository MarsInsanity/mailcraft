// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Reminders while the window is in the background (fork-only; FORK.md).
//!
//! The window raises a reminder itself when it is due (`mailcraft_ui_egui::reminders`), but only
//! while it runs: on Android the window's work stops when it goes to the background. So the
//! reminders still to come (the engine's `view::upcoming_reminders`, which is there for a phone to
//! have the system raise them) are handed to the system's alarms through the app's Kotlin
//! (`Platform.scheduleReminders`), looked at again every few seconds while the window runs and
//! handed over again when they changed. An alarm that goes off while the window is showing does
//! nothing (the window has its own); otherwise it raises the reminder's notification, which says
//! only "Reminder" on a locked screen. Nothing of it leaves the tablet.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use jni::objects::JValue;
use jni::{jni_sig, jni_str};
use mailcraft_engine::cmd::view::{UpcomingFor, upcoming_reminders};
use mailcraft_ui_egui::MailApp;

use crate::android::{platform_class, with_env};

/// The most reminders handed to the system at once (the next ones; looked at again later).
const MOST: usize = 64;
/// How often what is to come is worked out again while the window runs.
const EVERY: Duration = Duration::from_secs(15);
/// The longest title or place shown in a notification, in characters.
const LONGEST: usize = 120;

/// One reminder for the system: when it is due and when its event starts (milliseconds since
/// 1970), what it is (0 an event, 1 an all-day event, 2 a task), its title and its place.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Alarm {
    at: i64,
    starts: i64,
    kind: i32,
    title: String,
    place: String,
}

/// When what is to come was last worked out (and for which state of the mailbox), and what was
/// handed to the system then.
struct Handed {
    looked: Instant,
    rev: u64,
    alarms: Vec<Alarm>,
}

/// How much sooner than its time an event's reminder is due in the window: it is due once fewer
/// than its minutes plus one are left (whole minutes, rounded down), so the alarm goes off then
/// too, and a reminder the window raised just before it was put away isn't raised a second time.
const WINDOW_EARLY: i64 = 59;

static HANDED: Mutex<Option<Handed>> = Mutex::new(None);

/// Called with each frame of the window: when the mailbox changed, and every [`EVERY`] besides,
/// the reminders still to come are worked out, and handed to the system when they aren't what it
/// has.
pub fn follow(app: &MailApp) {
    let Ok(mut handed) = HANDED.lock() else { return };
    let rev = app.session.rev();
    if handed.as_ref().is_some_and(|h| h.rev == rev && h.looked.elapsed() < EVERY) {
        return;
    }
    let now = app.session.now();
    let alarms: Vec<Alarm> = upcoming_reminders(&app.session, now, MOST)
        .into_iter()
        .filter_map(|u| {
            let (kind, place, early) = match &u.what {
                UpcomingFor::Event { all_day, location, .. } => (i32::from(*all_day), shown(location), WINDOW_EARLY),
                UpcomingFor::Task { .. } => (2, String::new(), 0),
            };
            let at = u.at.saturating_sub(early);
            // One due already is the window's to show (it is showing it, or will when it opens).
            (at > now).then(|| Alarm { at: at.saturating_mul(1000), starts: u.starts.saturating_mul(1000), kind, title: shown(&u.title), place })
        })
        .collect();
    let same = handed.as_ref().is_some_and(|h| h.alarms == alarms);
    if !same && let Err(e) = with_env(|env| schedule(env, &alarms)) {
        log::warn!("reminders won't be raised while MailCraft is in the background: {e}");
        // (Tried again at the next look.)
        *handed = Some(Handed { looked: Instant::now(), rev, alarms: Vec::new() });
        return;
    }
    if !same {
        // (How many, never what: the titles are the owner's.)
        log::info!("{} reminders handed to the system's alarms", alarms.len());
    }
    *handed = Some(Handed { looked: Instant::now(), rev, alarms });
}

/// A title or a place as a notification shows it: one line, nothing that shows nothing, not too
/// long (`mailcraft_names::shown`).
fn shown(text: &str) -> String {
    mailcraft_names::shown(text, LONGEST)
}

/// A Java `long[]` of `values`.
fn longs<'local>(env: &mut jni::Env<'local>, values: &[i64]) -> jni::errors::Result<jni::objects::JLongArray<'local>> {
    let array = env.new_long_array(values.len())?;
    array.set_region(env, 0, values)?;
    Ok(array)
}

/// `Platform.scheduleReminders(at, starts, kinds, titles, places)`.
fn schedule(env: &mut jni::Env, alarms: &[Alarm]) -> jni::errors::Result<()> {
    let n = i32::try_from(alarms.len()).unwrap_or(0);
    let at = longs(env, &alarms.iter().map(|a| a.at).collect::<Vec<_>>())?;
    let starts = longs(env, &alarms.iter().map(|a| a.starts).collect::<Vec<_>>())?;
    let kinds = env.new_int_array(alarms.len())?;
    kinds.set_region(env, 0, &alarms.iter().map(|a| a.kind).collect::<Vec<_>>())?;
    let empty = env.new_string("")?;
    let titles = env.new_object_array(n, jni_str!("java/lang/String"), &empty)?;
    let places = env.new_object_array(n, jni_str!("java/lang/String"), &empty)?;
    for (i, alarm) in alarms.iter().enumerate() {
        let title = env.new_string(&alarm.title)?;
        titles.set_element(env, i, &title)?;
        let place = env.new_string(&alarm.place)?;
        places.set_element(env, i, &place)?;
    }
    let class = platform_class(env)?;
    env.call_static_method(
        &class,
        jni_str!("scheduleReminders"),
        jni_sig!("([J[J[I[Ljava/lang/String;[Ljava/lang/String;)V"),
        &[JValue::Object(&at), JValue::Object(&starts), JValue::Object(&kinds), JValue::Object(&titles), JValue::Object(&places)],
    )?
    .v()
}
