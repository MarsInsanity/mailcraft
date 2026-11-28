// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What a device that keeps only so much asks of an IMAP run (MB3.16, a phone's IMAP accounts):
//! no mail from before its window, and messages whole only up to its size.

use mailcraft_model::sync::{FolderState, SyncRequest};
use mailcraft_model::{Account, AccountKind, FolderKind, Security, Server};
use mailcraft_time::{Date, DateTime};

use crate::fake::{Fake, FakeImap, FakeMailbox, FakeMessage, ImapWorld};
use crate::sync;

const PASSWORD: &str = "hunter2";

fn eml(subject: &str) -> Vec<u8> {
    format!(
        "From: Bob <bob@example.org>\r\nTo: Ada <ada@example.org>\r\nSubject: {subject}\r\nDate: Wed, 14 Oct 2026 10:00:00 +0000\r\n\
         Message-ID: <{}@example.org>\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nThe body of {subject}.\r\n",
        subject.to_lowercase().replace(' ', "-")
    )
    .into_bytes()
}

/// A message that arrived on `day` (`4-Oct-2026`).
fn arrived(uid: u32, day: &str, subject: &str) -> FakeMessage {
    FakeMessage { uid, flags: String::new(), internal_date: format!("{day} 09:00:00 +0000"), body: eml(subject), claimed_size: None }
}

/// An Inbox whose mail arrived over a few months, older first.
fn server() -> FakeImap {
    let inbox = FakeMailbox {
        raw: "INBOX".into(),
        flags: "\\HasNoChildren".into(),
        uid_validity: 11,
        messages: vec![
            arrived(3, "2-Jun-2026", "June"),
            arrived(4, "20-Aug-2026", "August"),
            arrived(8, "1-Oct-2026", "First of October"),
            arrived(9, "13-Oct-2026", "Yesterday"),
        ],
        refuse_open: false,
        next_uid: 0,
    };
    Fake::imap(ImapWorld { user: "ada".into(), password: PASSWORD.into(), mailboxes: vec![inbox], ..Default::default() })
}

fn request(imap: &FakeImap) -> SyncRequest {
    let account = Account {
        id: 7,
        email: "ada@example.org".into(),
        kind: AccountKind::Imap,
        incoming: Some(Server { host: "127.0.0.1".into(), port: imap.port, security: Security::None }),
        username: "ada".into(),
        ..Default::default()
    };
    let folders = vec![FolderState { id: 100, kind: FolderKind::Inbox, ..Default::default() }];
    SyncRequest { account, password: PASSWORD.into(), folders, ..Default::default() }
}

fn subjects(result: &mailcraft_model::sync::SyncResult) -> Vec<String> {
    let mut found: Vec<String> = result.folders.iter().flat_map(|f| &f.new).map(|m| m.subject.clone()).collect();
    found.sort();
    found
}

#[test]
fn mail_from_before_the_window_is_not_listed() {
    let imap = server();
    // The window starts on the first of October: what came that day and after comes down.
    let since = DateTime::new(Date::new(2026, 10, 1).unwrap(), 12, 0, 0).unwrap().to_timestamp(0);
    let result = sync(&SyncRequest { since: Some(since), ..request(&imap) });
    assert_eq!(result.errors, Vec::<String>::new());
    assert_eq!(subjects(&result), ["First of October", "Yesterday"]);
    assert_eq!(imap.world().sent("UID SEARCH SINCE 1-Oct-2026"), 1);
    // What is older is below how far down the folder was read: a longer window brings it.
    let inbox = result.folders.iter().find(|f| f.remote == "INBOX").unwrap();
    assert_eq!((inbox.uid_from, inbox.uid_seen), (8, 9));
    // Nothing since then: nothing comes, and nothing is taken for gone.
    let imap = server();
    let later = DateTime::new(Date::new(2026, 12, 1).unwrap(), 0, 0, 0).unwrap().to_timestamp(0);
    let result = sync(&SyncRequest { since: Some(later), ..request(&imap) });
    assert_eq!((result.errors.len(), result.new_count()), (0, 0));
    // Without a window (a computer), everything as before, and the server isn't asked.
    let imap = server();
    let result = sync(&request(&imap));
    assert_eq!(subjects(&result).len(), 4);
    assert_eq!(imap.world().sent("SEARCH"), 0);
}

#[test]
fn a_server_that_cant_search_leaves_the_count_alone() {
    let imap = server();
    imap.world().refuse = vec!["SEARCH SINCE".into()];
    let since = DateTime::new(Date::new(2026, 10, 1).unwrap(), 0, 0, 0).unwrap().to_timestamp(0);
    let result = sync(&SyncRequest { since: Some(since), max_per_folder: 3, ..request(&imap) });
    assert_eq!(result.errors, Vec::<String>::new());
    assert_eq!(subjects(&result), ["August", "First of October", "Yesterday"]);
}

#[test]
fn messages_are_whole_only_up_to_the_size_asked_for() {
    let imap = server();
    let result = sync(&SyncRequest { largest: 100, ..request(&imap) });
    assert_eq!(result.errors, Vec::<String>::new());
    let new: Vec<_> = result.folders.iter().flat_map(|f| &f.new).collect();
    assert_eq!(new.len(), 4);
    assert!(new.iter().all(|m| m.not_downloaded > 0 && !m.subject.is_empty()), "headers only");
    // Never more than the program's own largest, however much is asked for.
    let imap = server();
    let result = sync(&SyncRequest { largest: u64::MAX, ..request(&imap) });
    assert!(result.folders.iter().flat_map(|f| &f.new).all(|m| m.not_downloaded == 0));
}
