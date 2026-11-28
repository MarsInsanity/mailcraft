// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! One IMAP message fetched whole on the owner's open, against the fake server on loopback.

use std::sync::atomic::AtomicBool;

use mailcraft_model::{Account, AccountKind, Security, Server};

use crate::fake::{Fake, FakeImap, FakeMailbox, FakeMessage, ImapWorld};
use crate::imap_fetch::{Fetched, fetch};

const PASSWORD: &str = "hunter2";

fn eml(subject: &str) -> Vec<u8> {
    format!(
        "From: Bob <bob@example.org>\r\nTo: Ada <ada@example.org>\r\nSubject: {subject}\r\nMIME-Version: 1.0\r\n\
         Content-Type: text/plain; charset=utf-8\r\n\r\nThe body of {subject}.\r\n"
    )
    .into_bytes()
}

fn server() -> FakeImap {
    let message = |uid: u32, subject: &str| FakeMessage {
        uid,
        flags: String::new(),
        internal_date: "14-Oct-2026 09:00:00 +0000".into(),
        body: eml(subject),
        claimed_size: None,
    };
    let mailbox = |raw: &str, flags: &str, messages| FakeMailbox {
        raw: raw.into(),
        flags: flags.into(),
        uid_validity: 11,
        messages,
        refuse_open: false,
        next_uid: 0,
    };
    Fake::imap(ImapWorld {
        user: "ada".into(),
        password: PASSWORD.into(),
        mailboxes: vec![
            mailbox("INBOX", "\\HasNoChildren", vec![message(4, "Large"), message(9, "Other")]),
            mailbox("Archive", "\\HasNoChildren", Vec::new()),
        ],
        ..Default::default()
    })
}

fn account(imap: &FakeImap) -> Account {
    Account {
        id: 7,
        email: "ada@example.org".into(),
        kind: AccountKind::Imap,
        incoming: Some(Server { host: "127.0.0.1".into(), port: imap.port, security: Security::None }),
        username: "ada".into(),
        ..Default::default()
    }
}

#[test]
fn the_message_comes_whole_and_nothing_is_marked_read() {
    let imap = server();
    let got = fetch(&account(&imap), PASSWORD, "INBOX", 11, 4, 1 << 20, &AtomicBool::new(false)).unwrap();
    assert_eq!(got, Fetched::Whole(eml("Large")));
    let world = imap.world();
    assert_eq!((world.sent("EXAMINE"), world.sent("BODY.PEEK[]"), world.sent("SELECT")), (1, 1, 0));
    assert!(!world.mailboxes[0].messages[0].has("\\Seen"));
}

#[test]
fn what_is_no_longer_there_or_too_large_is_said_and_not_downloaded() {
    let imap = server();
    let account = account(&imap);
    let no = AtomicBool::new(false);
    // Another UIDVALIDITY: the UID means another message now.
    assert_eq!(fetch(&account, PASSWORD, "INBOX", 12, 4, 1 << 20, &no).unwrap(), Fetched::Gone);
    // A UID the mailbox doesn't have, a mailbox the server doesn't list, nothing to name.
    assert_eq!(fetch(&account, PASSWORD, "INBOX", 11, 5, 1 << 20, &no).unwrap(), Fetched::Gone);
    assert_eq!(fetch(&account, PASSWORD, "Gone away", 11, 4, 1 << 20, &no).unwrap(), Fetched::Gone);
    assert_eq!(fetch(&account, PASSWORD, "INBOX", 0, 4, 1 << 20, &no).unwrap(), Fetched::Gone);
    // Larger than what is taken: its size, and its bytes never asked for.
    let size = eml("Large").len() as u64;
    assert_eq!(fetch(&account, PASSWORD, "INBOX", 11, 4, 10, &no).unwrap(), Fetched::TooLarge(size));
    assert_eq!(imap.world().sent("BODY.PEEK[]"), 0);
    // A server that says it is smaller than it is: what comes is held to the size all the same.
    imap.world().mailboxes[0].messages[0].claimed_size = Some(5);
    assert_eq!(fetch(&account, PASSWORD, "INBOX", 11, 4, 10, &no).unwrap(), Fetched::TooLarge(size));
}

#[test]
fn a_refused_password_is_said_as_such_and_never_echoed() {
    let imap = server();
    let e = fetch(&account(&imap), "wrong-secret", "INBOX", 11, 4, 1 << 20, &AtomicBool::new(false)).unwrap_err();
    assert!(e.is_refused_sign_in(), "{e}");
    assert!(!e.to_string().contains("wrong-secret"), "{e}");
}
