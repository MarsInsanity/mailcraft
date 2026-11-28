// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! File dialogs on Android (fork-only; FORK.md), in place of the desktop's `file_dialogs.rs`
//! (`rfd`, which has no Android). The system's own picker answers through an activity result that
//! a NativeActivity never receives, so for now every dialog answers as cancelled: the window then
//! carries on as when the owner closes a dialog without choosing. Same interface as the desktop's.

use std::sync::mpsc::{Receiver, channel};

use mailcraft_ui_egui::FileDialogRequest;

/// The `Services::file_dialog` hook.
pub type Hook = Box<dyn Fn(FileDialogRequest) -> Receiver<Option<Vec<String>>>>;

/// Shows the dialogs the app queued (none to show on Android yet).
pub struct Launcher;

/// The hook for [`Services::file_dialog`](mailcraft_ui_egui::Services::file_dialog) and its launcher.
pub fn hook(ctx: &egui::Context) -> (Hook, Launcher) {
    let wake = ctx.clone();
    let hook: Hook = Box::new(move |request| {
        log::info!("no file picker on Android yet: {request:?} answered as cancelled");
        let (answer, rx) = channel();
        let _ = answer.send(None);
        wake.request_repaint();
        rx
    });
    (hook, Launcher)
}

impl Launcher {
    /// Nothing is queued on Android: each request was answered when it was made.
    pub fn show(&self, parent: &eframe::Frame) {
        let _ = parent;
    }
}
