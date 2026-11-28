// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The keyboard's text as a field's events (fork-only, FORK.md).

use egui::{Event, Key};

use crate::keyboard_text::{caret_chars, events};

/// What a field holding `before`, its caret where the keyboard's was, holds after `events`.
fn typed(before: &str, caret_before: usize, events: &[Event]) -> String {
    let mut text: Vec<char> = before.chars().collect();
    let mut caret = caret_before;
    for e in events {
        match e {
            Event::Text(t) => {
                for c in t.chars() {
                    text.insert(caret, c);
                    caret += 1;
                }
            }
            Event::Key { key, pressed: true, .. } => match key {
                Key::Backspace if caret > 0 => {
                    caret -= 1;
                    text.remove(caret);
                }
                Key::ArrowLeft => caret = caret.saturating_sub(1),
                Key::ArrowRight => caret = (caret + 1).min(text.len()),
                Key::Enter => {
                    text.insert(caret, '\n');
                    caret += 1;
                }
                _ => {}
            },
            _ => {}
        }
    }
    text.into_iter().collect()
}

fn check(before: &str, after: &str, caret_after: usize) {
    let caret_before = before.chars().count() - (after.chars().count() - caret_after);
    let made = typed(before, caret_before, &events(before, after, caret_after));
    assert_eq!(made, after, "{before:?} → {after:?}");
}

#[test]
fn typing_at_the_end_is_text() {
    assert_eq!(events("", "h", 1), vec![Event::Text("h".into())]);
    check("hel", "hello", 5);
}

#[test]
fn any_script_and_emoji_arrive_whole() {
    check("", "é", 1);
    check("Gr", "Grüße", 5);
    check("", "中文", 2);
    check("ok ", "ok 😀", 4);
}

#[test]
fn a_corrected_word_is_taken_back_and_typed_again() {
    // "teh" corrected to "the": two keys back, then the rest.
    check("teh", "the", 3);
    check("I liek ", "I like ", 7);
}

#[test]
fn deleting_is_backspace() {
    check("hello", "hell", 4);
    check("a b c", "", 0);
}

#[test]
fn a_change_before_the_caret_is_reached_with_the_arrows() {
    // A word corrected behind a caret that has moved on: the arrows go to it and come back.
    check("teh cat", "the cat", 7);
}

#[test]
fn a_new_line_is_enter() {
    let e = events("Hi", "Hi\nthere", 8);
    assert!(e.iter().any(|e| matches!(e, Event::Key { key: Key::Enter, pressed: true, .. })));
    check("Hi", "Hi\nthere", 8);
}

#[test]
fn nothing_changed_is_nothing() {
    assert!(events("same", "same", 4).is_empty());
}

#[test]
fn the_caret_is_counted_in_characters_from_utf16_units() {
    assert_eq!(caret_chars("abc", 2), 2);
    assert_eq!(caret_chars("é!", 1), 1);
    // An emoji is two units of UTF-16 and one character.
    assert_eq!(caret_chars("😀x", 2), 1);
    // At or past the end: the end.
    assert_eq!(caret_chars("abc", 99), 3);
    assert_eq!(caret_chars("", 0), 0);
}
