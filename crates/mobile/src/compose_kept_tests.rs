// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A message the app was writing when Android ended it: each save answers the draft the message is
//! kept as, and that draft opens again where it was left, from what the core wrote to disk, with
//! Don't Save taking out of Drafts what only the app's own saves put there. Invented text in a
//! directory of the test's own; nothing leaves the process.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::fake_tests::{FakePlatform, block_on};
use crate::{ComposeKind, ComposeStart, ComposeView, Core, CoreError};

/// A directory of this test's own, removed afterwards.
struct Dir(PathBuf);

impl Dir {
    fn new() -> Dir {
        static N: AtomicU32 = AtomicU32::new(0);
        let p = std::env::temp_dir().join(format!("mc-kept-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&p);
        Dir(p)
    }

    fn path(&self) -> &str {
        self.0.to_str().unwrap()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn open(dir: &Dir) -> Arc<Core> {
    Core::open(FakePlatform::new(), dir.path().to_string()).unwrap()
}

fn new(core: &Core) -> ComposeView {
    block_on(core.compose_start(ComposeStart::New { account: 0, mailto: None })).unwrap()
}

fn type_in(core: &Core, v: &ComposeView, text: &str) -> ComposeView {
    block_on(core.compose_edit(v.compose, 0, 0, text.to_string())).unwrap()
}

/// The ids of the messages in Drafts.
fn drafts(core: &Core) -> Vec<u64> {
    let folders = block_on(core.folders(0)).unwrap();
    let drafts = folders.folders.iter().find(|f| f.kind == "drafts").unwrap().id;
    block_on(core.messages(drafts, "all".into(), 0, 10)).unwrap().rows.iter().map(|r| r.id).collect()
}

/// A message written and saved by the app, never closed, in a core that then ends as Android ends
/// the process: no more than the core's own end, which writes what it holds. The draft's id.
fn kept_and_ended(dir: &Dir, subject: &str, text: &str) -> u64 {
    let core = open(dir);
    let v = new(&core);
    let v = block_on(core.compose_subject(v.compose, subject.into())).unwrap();
    let v = type_in(&core, &v, text);
    let draft = block_on(core.compose_save(v.compose)).unwrap();
    core.shutdown();
    draft
}

#[test]
fn a_save_answers_the_draft_and_the_same_one_every_time() {
    let dir = Dir::new();
    let core = open(&dir);
    let v = new(&core);
    let v = type_in(&core, &v, "First thoughts");
    let first = block_on(core.compose_save(v.compose)).unwrap();
    let v = type_in(&core, &v, "More, ");
    let again = block_on(core.compose_save(v.compose)).unwrap();
    assert_eq!(first, again, "saved again in place");
    assert_eq!(drafts(&core), [first]);
    // A message that isn't open has nothing to save.
    assert!(block_on(core.compose_save(v.compose.wrapping_add(7))).is_err());
}

#[test]
fn a_message_the_app_kept_opens_again_after_the_app_ended_where_it_was_left() {
    let dir = Dir::new();
    let draft = kept_and_ended(&dir, "Picnic", "Half a plan for Sunday");
    let core = open(&dir);
    let v = block_on(core.compose_start(ComposeStart::Kept { id: draft })).unwrap();
    assert_eq!(v.kind, ComposeKind::Draft);
    assert_eq!(v.subject, "Picnic");
    assert!(v.text.contains("Half a plan for Sunday"), "{:?}", v.text);
    // Written on and saved again: the same draft, still one.
    let v = type_in(&core, &v, "Bring bread. ");
    assert_eq!(block_on(core.compose_save(v.compose)).unwrap(), draft);
    assert_eq!(drafts(&core), [draft]);
}

#[test]
fn dont_save_takes_out_of_drafts_what_only_the_app_kept_there() {
    let dir = Dir::new();
    let draft = kept_and_ended(&dir, "Picnic", "Never mind");
    let core = open(&dir);
    let v = block_on(core.compose_start(ComposeStart::Kept { id: draft })).unwrap();
    block_on(core.compose_close(v.compose, true)).unwrap();
    assert!(drafts(&core).is_empty(), "as it would have before the app ended");
}

#[test]
fn a_draft_the_owner_opened_from_drafts_stays_there_with_dont_save() {
    let dir = Dir::new();
    let draft = kept_and_ended(&dir, "Picnic", "Kept on purpose");
    let core = open(&dir);
    let v = block_on(core.compose_start(ComposeStart::Draft { id: draft })).unwrap();
    block_on(core.compose_close(v.compose, true)).unwrap();
    assert_eq!(drafts(&core), [draft]);
}

#[test]
fn a_draft_already_open_from_drafts_is_not_made_the_apps_own() {
    let dir = Dir::new();
    let draft = kept_and_ended(&dir, "Picnic", "Open twice");
    let core = open(&dir);
    let v = block_on(core.compose_start(ComposeStart::Draft { id: draft })).unwrap();
    let again = block_on(core.compose_start(ComposeStart::Kept { id: draft })).unwrap();
    assert_eq!(again.compose, v.compose, "the one open");
    block_on(core.compose_close(v.compose, true)).unwrap();
    assert_eq!(drafts(&core), [draft]);
}

#[test]
fn only_a_draft_is_kept_open_again_and_a_refusal_opens_nothing() {
    let dir = Dir::new();
    let draft = kept_and_ended(&dir, "Picnic", "Sent from elsewhere");
    let core = open(&dir);
    // The draft went meanwhile (sent or deleted from another device, say).
    let v = block_on(core.compose_start(ComposeStart::Draft { id: draft })).unwrap();
    block_on(core.compose_close(v.compose, true)).unwrap();
    block_on(core.call(move |s| {
        s.mailbox.remove_message(draft).unwrap();
        Ok(())
    }))
    .unwrap();
    for id in [draft, 0, u64::MAX] {
        let r = block_on(core.compose_start(ComposeStart::Kept { id }));
        assert!(matches!(r, Err(CoreError::BadRequest { .. } | CoreError::Failed { .. })), "{id}: {r:?}");
    }
    assert!(block_on(core.compose_view(0)).is_err(), "nothing was left open");
}
