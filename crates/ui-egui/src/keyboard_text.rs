// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The text an on-screen keyboard keeps, as the events a field takes (fork-only: MarsInsanity/mailcraft,
//! FORK.md). Android's input connection (GameActivity's) holds what the keyboard typed as a text
//! with a caret, which it changes as the owner types, swipes, picks a suggestion or an emoji, or a
//! word is corrected; the window takes keys and text. Each change becomes what takes the field from
//! the one to the other, wherever in it the change is. Used by the Android build
//! (`apps/mailcraft/src/android/`); here, with no platform in it, so that it is tested everywhere.

/// The caret `units` UTF-16 units into `text` (Android's editor counts so), in characters; at or
/// past the end, the end.
pub fn caret_chars(text: &str, units: usize) -> usize {
    let mut counted = 0;
    for (i, c) in text.chars().enumerate() {
        if counted >= units {
            return i;
        }
        counted += c.len_utf16();
    }
    text.chars().count()
}

/// The events that take a field from what the keyboard had typed (`before`) to what it has now
/// (`after`, its caret `caret` characters in): the field's caret stands where the keyboard's does,
/// so what changed is reached with the arrows (when it is before the caret), taken away with
/// Backspace and typed again; a new line is Enter.
pub fn events(before: &str, after: &str, caret: usize) -> Vec<egui::Event> {
    let (old, new): (Vec<char>, Vec<char>) = (before.chars().collect(), after.chars().collect());
    let same_start = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let room = old.len().min(new.len()) - same_start;
    let same_end = old.iter().rev().zip(new.iter().rev()).take(room).take_while(|(a, b)| a == b).count();
    let removed = old.len() - same_start - same_end;
    let added: String = new.get(same_start..new.len() - same_end).map(|c| c.iter().collect()).unwrap_or_default();
    // The caret stands this far after the change (in what neither text changed), and the field's
    // caret with it: reached with the arrows first, and gone back to after.
    let after_change = new.len().saturating_sub(same_end);
    let left = caret.saturating_sub(after_change).min(same_end);
    let mut events = Vec::new();
    let key = |key: egui::Key, events: &mut Vec<egui::Event>| {
        for pressed in [true, false] {
            events.push(egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE });
        }
    };
    for _ in 0..left.min(4096) {
        key(egui::Key::ArrowLeft, &mut events);
    }
    for _ in 0..removed.min(4096) {
        key(egui::Key::Backspace, &mut events);
    }
    for (i, line) in added.split('\n').enumerate() {
        if i > 0 {
            key(egui::Key::Enter, &mut events);
        }
        if !line.is_empty() {
            events.push(egui::Event::Text(line.to_string()));
        }
    }
    for _ in 0..left.min(4096) {
        key(egui::Key::ArrowRight, &mut events);
    }
    events
}
