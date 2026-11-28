// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Device limits (MB3.16) for an IMAP account (a phone's): what its runs ask for, and how its
//! mail is kept within them.

use mailcraft_model::device_limits::{MIN_STORAGE, PHONE_STORAGE};
use mailcraft_model::{FolderKind, Mailbox, Message, Pending};
use serde_json::json;

use super::device_limits_tests::NOW;
use crate::Session;

const DAY: i64 = 86_400;

/// A session at [`NOW`] with an IMAP account keeping a month, whose Inbox follows the server's.
fn imap_session() -> (Session, u64, u64) {
    let mut s = Session::at(Mailbox::with_local_account("", ""), NOW, 0);
    let account = s
        .run("account.add", &json!({"email": "ada@example.org", "incoming": {"host": "imap.example.org"}, "outgoing": {"host": "smtp.example.org"}}))
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    s.run("account.edit", &json!({"id": account, "keepOffline": "1m", "downloadInFull": "upTo1Mb"})).unwrap();
    let inbox = s.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    let folder = s.mailbox.folder_mut(inbox).unwrap();
    (folder.remote, folder.uid_validity, folder.uid_seen) = ("INBOX".into(), 11, 100);
    (s, account, inbox)
}

/// A message of the Inbox the server has under `uid`, received `days` ago, of `bytes` of text.
fn on_server(s: &mut Session, account: u64, inbox: u64, uid: u32, days: i64, bytes: usize) -> u64 {
    let m = Message { account, folder: inbox, uid, received: NOW - days * DAY, subject: format!("{uid}"), ..Default::default() };
    let id = s.mailbox.add_message(m).unwrap();
    let m = s.mailbox.message_mut(id).unwrap();
    m.body.text = "x".repeat(bytes);
    m.synced = Some(mailcraft_model::sync::RemoteFlags::of(m, uid));
    id
}

#[test]
fn only_a_phone_asks_an_imap_server_for_the_windows_mail_and_small_messages_whole() {
    let (mut s, account, _) = imap_session();
    let request = super::account::sync_request(&s, account).unwrap();
    assert_eq!((request.since, request.largest), (None, 0), "a computer asks for what it always did");
    s.run("account.deviceLimits", &json!({"storage": PHONE_STORAGE})).unwrap();
    let request = super::account::sync_request(&s, account).unwrap();
    assert_eq!(request.since, mailcraft_model::KeepOffline::Month1.since(NOW));
    assert_eq!(request.largest, 1 << 20);
    // A window of All lists everything; Everything takes every message whole, up to the program's own.
    s.run("account.edit", &json!({"id": account, "keepOffline": "all", "downloadInFull": "everything"})).unwrap();
    let request = super::account::sync_request(&s, account).unwrap();
    assert_eq!((request.since, request.largest), (None, 0));
}

#[test]
fn imap_mail_older_than_the_window_leaves_the_phone_but_not_what_waits_to_go() {
    let (mut s, account, inbox) = imap_session();
    let recent = on_server(&mut s, account, inbox, 9, 2, 10);
    let old = on_server(&mut s, account, inbox, 3, 60, 10);
    let flagged_here = on_server(&mut s, account, inbox, 4, 61, 10);
    s.mailbox.message_mut(flagged_here).unwrap().flag = mailcraft_model::FlagStatus::Flagged;
    let moving = on_server(&mut s, account, inbox, 5, 62, 10);
    s.mailbox.pending.push(Pending::Delete { account, from: "INBOX".into(), uid: 5, message_id: String::new(), seen: None });
    let not_on_server = s.mailbox.add_message(Message { account, folder: inbox, received: NOW - 90 * DAY, ..Default::default() }).unwrap();
    // A computer keeps everything.
    assert_eq!(s.run("account.trimDevice", &json!({})).unwrap()["dropped"], 0);
    s.run("account.deviceLimits", &json!({"storage": PHONE_STORAGE})).unwrap();
    let said = s.run("account.trimDevice", &json!({})).unwrap();
    assert_eq!(said["dropped"], 1);
    assert!(s.mailbox.message(old).is_none());
    for kept in [recent, flagged_here, moving, not_on_server] {
        assert!(s.mailbox.message(kept).is_some(), "{kept}");
    }
}

#[test]
fn past_the_storage_cap_the_oldest_imap_mail_goes_back_to_its_headers_first() {
    let (mut s, account, inbox) = imap_session();
    s.run("account.edit", &json!({"id": account, "keepOffline": "all"})).unwrap();
    let big = usize::try_from(MIN_STORAGE / 2).unwrap();
    let oldest = on_server(&mut s, account, inbox, 1, 30, big);
    let middle = on_server(&mut s, account, inbox, 2, 20, big);
    let newest = on_server(&mut s, account, inbox, 3, 10, big);
    s.run("account.deviceLimits", &json!({"storage": MIN_STORAGE})).unwrap();
    let said = s.run("account.trimDevice", &json!({})).unwrap();
    assert_eq!((said["thinned"].clone(), said["dropped"].clone()), (json!(2), json!(0)), "{said}");
    assert!(s.mailbox.message(oldest).unwrap().unfetched && s.mailbox.message(middle).unwrap().unfetched);
    assert!(!s.mailbox.message(newest).unwrap().unfetched);
}
