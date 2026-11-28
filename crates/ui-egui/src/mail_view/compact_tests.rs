// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Mail in a narrow window (fork-only, FORK.md): one pane at a time, and the desktop's own view
//! settings left as they are.

use egui::{Key, PointerButton, vec2};
use mailcraft_engine::Pane;
use mailcraft_model::Id;

use crate::people_view::testing;

/// The main window at `width` points, Mail in front, the reminders out of the way, one pane at a
/// time allowed as the Android build allows it.
fn window(width: f32) -> testing::Window {
    let mut w = testing::window("view.mail");
    super::allow_compact(&w.ctx);
    w.set_size(vec2(width, 800.0));
    let _ = w.state_mut().execute("ui.dismissReminder", serde_json::json!({"all": true}));
    w.run_steps(6);
    w
}

fn shown(w: &testing::Window, kind: &str) -> bool {
    w.state().hit.rect(kind, 0).is_some()
}

fn tap(w: &mut testing::Window, kind: &str, id: Id) {
    let pos = w.state().hit.rect(kind, id).unwrap_or_else(|| panic!("no {kind} {id} drawn")).center();
    testing::click(w, pos, PointerButton::Primary, 1);
    w.run_steps(3);
}

/// The first message the list shows.
fn first(w: &mut testing::Window) -> Id {
    w.state_mut().session.rows().first().map(|r| r.id).unwrap_or_else(|| panic!("no message listed"))
}

#[test]
fn a_narrow_window_keeps_the_desktop_panes_unless_the_host_allows_one_at_a_time() {
    let mut w = testing::window("view.mail");
    w.set_size(vec2(400.0, 800.0));
    let _ = w.state_mut().execute("ui.dismissReminder", serde_json::json!({"all": true}));
    w.run_steps(6);
    assert!(!shown(&w, "compactFolders"), "a desktop window keeps its panes however narrow");
    assert!(shown(&w, "folderPaneHide"));
}

#[test]
fn a_wide_window_keeps_the_desktop_panes() {
    let w = window(1280.0);
    assert!(!shown(&w, "compactFolders"), "no strip of its own in a wide window");
    assert!(!shown(&w, "compactBack"));
    assert!(shown(&w, "folderPaneHide"), "the desktop's folder pane is there");
}

#[test]
fn a_narrow_window_shows_the_list_with_the_folders_a_touch_away() {
    let w = window(400.0);
    assert!(shown(&w, "compactFolders"), "the strip that opens the folders");
    assert!(!shown(&w, "folderPaneHide"), "no folder pane beside the list");
    assert!(!shown(&w, "compactBack"), "no message open over the list");
}

#[test]
fn a_message_touched_in_the_list_fills_the_window_and_back_leaves_it() {
    let mut w = window(400.0);
    let (pane, folders) = (w.state().session.view.reading_pane, w.state().session.view.folder_pane);
    let id = first(&mut w);
    tap(&mut w, "message", id);
    assert!(shown(&w, "compactBack"), "the message, under its bar with Back");
    assert!(!shown(&w, "compactFolders"));
    tap(&mut w, "compactBack", 0);
    assert!(shown(&w, "compactFolders"), "back at the list");
    // Touched again (it is still the one chosen), it opens again.
    tap(&mut w, "message", id);
    assert!(shown(&w, "compactBack"), "the chosen message opens again");
    // Escape (the system's Back on Android) goes back too.
    testing::key(&mut w, Key::Escape);
    w.run_steps(3);
    assert!(shown(&w, "compactFolders"));
    // The desktop's settings are as they were.
    assert_eq!(w.state().session.view.reading_pane, pane);
    assert_eq!(w.state().session.view.folder_pane, folders);
}

#[test]
fn the_folders_open_as_a_drawer_and_close_without_changing_the_desktop_setting() {
    let mut w = window(400.0);
    assert!(w.state().session.view.folder_pane);
    tap(&mut w, "compactFolders", 0);
    assert!(shown(&w, "folderPaneHide"), "the folder pane, over the list");
    // The pane's own button closes the drawer, and leaves the pane shown in a wide window.
    tap(&mut w, "folderPaneHide", 0);
    assert!(shown(&w, "compactFolders"), "back at the list");
    assert!(w.state().session.view.folder_pane, "the desktop setting is unchanged");
    assert_ne!(w.state().session.view.reading_pane, Pane::Off, "nor the reading pane's");
}
