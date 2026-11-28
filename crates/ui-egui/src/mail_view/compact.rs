// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Mail in a narrow window (fork-only: MarsInsanity/mailcraft, FORK.md): a phone, or a tablet's
//! split screen, pop-up or free-form window narrower than [`COMPACT_WIDTH`]. The desktop's three
//! panes side by side don't fit there (the folder pane alone would take half of it, and the reading
//! pane none), so one is shown at a time:
//!
//! - the message list, the whole width, with the strip at its left that opens the folders;
//! - the folder pane as a drawer over the list: choosing a folder, or a touch on the list beside
//!   it, closes it;
//! - a message chosen in the list fills the window, under a bar with Back; Back (the bar's, or the
//!   system's) goes back to the list.
//!
//! A message being written in the reading pane (a reply) takes the whole window too. Nothing of it
//! is kept: the page lives in egui's memory for the window, and the desktop's own view settings
//! (the folder pane shown or hidden, the reading pane's place) are left as they are, so a window
//! made wide again is laid out as before.
//!
//! The host turns it on for its window ([`allow_compact`]): the Android build does. A desktop window
//! is never laid out so (it can't be made that narrow, and a narrow window keeps the desktop's panes
//! where it is asked for, as in the tests of how a message reads in a narrow pane).

use egui::{Align2, Rect, Sense, Shape, Stroke, Ui, pos2, vec2};

use crate::MailApp;
use crate::theme::{Tokens, semibold};

/// Narrower than this (in points, the whole window), Mail shows one pane at a time.
pub const COMPACT_WIDTH: f32 = 720.0;
/// The strip at the list's left with the button that opens the folders.
const STRIP_W: f32 = 36.0;
/// The bar over a message, with Back.
const BAR_H: f32 = 44.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Page {
    #[default]
    List,
    Folders,
    Reading,
}

fn allowed_id() -> egui::Id {
    egui::Id::unique("compact_mail_allowed")
}

/// Lets Mail show one pane at a time in this window whenever it is narrow (the Android build).
pub fn allow_compact(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(allowed_id(), true));
}

/// Whether Mail shows one pane at a time: allowed in this window, and the window narrow enough.
pub fn is_compact(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(allowed_id())).unwrap_or(false) && ctx.content_rect().width() < COMPACT_WIDTH
}

fn page_id() -> egui::Id {
    egui::Id::unique("compact_mail_page")
}

/// Shows Mail one pane at a time when the window is narrow; `false` (and nothing shown) when it
/// is wide enough for the desktop's panes.
pub(super) fn show(app: &mut MailApp, ui: &mut Ui) -> bool {
    let ctx = ui.ctx().clone();
    if !is_compact(&ctx) {
        return false;
    }
    let t = Tokens::get(&ctx);
    let mut page = ctx.data(|d| d.get_temp::<Page>(page_id())).unwrap_or_default();
    // A message chosen elsewhere (a search, a reminder, the keyboard) is read where it is; with
    // none chosen there is nothing to read.
    if page == Page::Reading && app.session.sel.focus().is_none() {
        page = Page::List;
    }
    // Escape (and the system's Back, which the Android build turns into Escape) that nothing over
    // the window takes: one step back towards the list.
    if page != Page::List && crate::keys::take_escape(&ctx, crate::keys::main_layer()) {
        page = Page::List;
    }
    let composing = crate::windows::compose_window::pane_compose(app).is_some_and(|c| app.session.compose_id() == Some(c));
    if composing {
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(t.surface)).show(ui, |ui| {
            let compose = app.session.compose_id();
            ui.push_id(("compose", compose), |ui| crate::compose::show(app, ui));
        });
        store(&ctx, page);
        return true;
    }
    match page {
        Page::Folders => {
            let (folder, pane) = (app.session.view.folder, app.session.view.folder_pane);
            crate::nav::folder_pane(app, ui);
            // The pane's own button that hides it closes the drawer here, and the desktop's
            // setting (the pane shown or hidden in a wide window) stays as it was.
            if pane && !app.session.view.folder_pane {
                let _ = app.run("view.folderPane", serde_json::json!({"value": true}));
                page = Page::List;
            }
            // The list beside the drawer, dimmed; a touch on it closes the drawer.
            egui::CentralPanel::default().frame(egui::Frame::NONE.fill(t.surface)).show(ui, |ui| {
                let rect = ui.max_rect();
                ui.add_enabled_ui(false, |ui| super::list(app, ui));
                ui.painter().rect_filled(rect, 0.0, t.text.gamma_multiply(0.18));
                if ui.interact(rect, ui.scope_id().with("close_drawer"), Sense::click()).clicked() {
                    page = Page::List;
                }
            });
            if app.session.view.folder != folder {
                page = Page::List;
            }
        }
        Page::List => {
            if strip(app, ui, &t) {
                page = Page::Folders;
            }
            let before = app.session.sel.focus();
            egui::CentralPanel::default().frame(egui::Frame::NONE.fill(t.surface)).show(ui, |ui| super::list(app, ui));
            // A message the owner chose in the list opens over it: one newly chosen, or the one
            // already chosen touched again (as after Back).
            let now = app.session.sel.focus();
            let touched = now
                .and_then(|id| app.hit.rect("message", id))
                .is_some_and(|row| ctx.input(|i| i.pointer.primary_clicked() && i.pointer.interact_pos().is_some_and(|p| row.contains(p))));
            if app.by_hand && now.is_some() && (now != before || touched) && app.session.sel.messages.len() == 1 {
                page = Page::Reading;
            }
        }
        Page::Reading => {
            if back_bar(app, ui, &t) {
                page = Page::List;
            }
            egui::CentralPanel::default().frame(egui::Frame::NONE.fill(t.surface)).show(ui, |ui| crate::reading::show(app, ui));
        }
    }
    store(&ctx, page);
    true
}

fn store(ctx: &egui::Context, page: Page) {
    ctx.data_mut(|d| d.insert_temp(page_id(), page));
}

/// The strip at the list's left with the button that opens the folders. Whether it was pressed.
fn strip(app: &mut MailApp, ui: &mut Ui, t: &Tokens) -> bool {
    let mut open = false;
    egui::Panel::left("compact_folders_strip").exact_size(STRIP_W).resizable(false).frame(egui::Frame::NONE.fill(t.canvas)).show(ui, |ui| {
        let top = ui.max_rect().min;
        let button = Rect::from_min_size(pos2(top.x + 4.0, top.y + 6.0), vec2(STRIP_W - 8.0, 32.0));
        let resp = ui.interact(button, ui.scope_id().with("open_folders"), Sense::click());
        if resp.hovered() || resp.is_pointer_button_down_on() {
            ui.painter().rect_filled(button, 4.0, if resp.is_pointer_button_down_on() { t.pressed } else { t.hover });
        }
        // Three lines: the folders.
        let c = button.center();
        for dy in [-5.0, 0.0, 5.0] {
            ui.painter().add(Shape::line_segment([pos2(c.x - 7.0, c.y + dy), pos2(c.x + 7.0, c.y + dy)], Stroke::new(1.5, t.text)));
        }
        app.hit.add("compactFolders", 0, button);
        open = resp.on_hover_text(tl!("Folders")).clicked();
    });
    open
}

/// The bar over a message: Back, and the folder it is in. Whether Back was pressed.
fn back_bar(app: &mut MailApp, ui: &mut Ui, t: &Tokens) -> bool {
    let mut back = false;
    let folder = app.session.mailbox.folder(app.session.view.folder).map(|f| f.name.clone()).unwrap_or_default();
    egui::Panel::top("compact_reading_bar").exact_size(BAR_H).resizable(false).frame(egui::Frame::NONE.fill(t.canvas)).show(ui, |ui| {
        let r = ui.max_rect();
        let button = Rect::from_min_size(pos2(r.min.x + 4.0, r.min.y + 4.0), vec2(BAR_H - 8.0, BAR_H - 8.0));
        let resp = ui.interact(button, ui.scope_id().with("back"), Sense::click());
        if resp.hovered() || resp.is_pointer_button_down_on() {
            ui.painter().rect_filled(button, 4.0, if resp.is_pointer_button_down_on() { t.pressed } else { t.hover });
        }
        let c = button.center();
        ui.painter().add(Shape::line(vec![pos2(c.x + 3.0, c.y - 7.0), pos2(c.x - 4.0, c.y), pos2(c.x + 3.0, c.y + 7.0)], Stroke::new(1.75, t.text)));
        app.hit.add("compactBack", 0, button);
        back = resp.on_hover_text(tl!("Back")).clicked();
        let text_left = button.max.x + 8.0;
        let name = if folder.is_empty() { tl!("Back").to_string() } else { folder };
        ui.painter().text(pos2(text_left, r.center().y), Align2::LEFT_CENTER, name, semibold(15.0), t.text);
        // The line under the bar.
        ui.painter().hline(r.x_range(), r.max.y - 0.5, Stroke::new(1.0, t.border));
    });
    back
}
