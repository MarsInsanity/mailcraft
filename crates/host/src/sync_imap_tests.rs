// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! An IMAP account's Send/Receive in a host with no window (the phone's), against the fake IMAP
//! and SMTP servers on loopback. Nothing here leaves this machine.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mailcraft_engine::Session;
use mailcraft_engine::sync_driver::ClientIds;
use mailcraft_model::{Address, FolderKind, Mailbox, Message};
use mailcraft_net::fake::{Fake, FakeImap, FakeMailbox, FakeMessage, FakeSmtp, ImapWorld, SmtpWorld};
use serde_json::json;

use crate::secrets::{SecretError, SecretStore, secret_key};
use crate::sync::{Adopted, Context, Left, SendReceive, Step, Taken};
use crate::{Host, Platform, init};

const PASSWORD: &str = "app-password-1";

struct Quiet;
impl Platform for Quiet {}

#[derive(Default)]
struct Store(Mutex<HashMap<String, String>>);
impl SecretStore for Store {
    fn get(&self, key: &str) -> Option<String> {
        self.0.lock().unwrap().get(key).cloned()
    }
    fn set(&self, key: &str, secret: &str) -> Result<(), SecretError> {
        self.0.lock().unwrap().insert(key.into(), secret.into());
        Ok(())
    }
    fn delete(&self, key: &str) {
        self.0.lock().unwrap().remove(key);
    }
}

fn host() -> Host {
    init(Arc::new(Quiet)).unwrap()
}

fn ctx(store: &Store, remember: bool) -> Context<'_> {
    Context {
        secrets: Some(store),
        remember,
        ids: ClientIds::default(),
        now_ms: 10_000.0,
        now_s: 1_000,
        minutes: 5.0,
        persist: None,
        unconfirmed: false,
        data_removed: false,
        job_busy: None,
    }
}

fn eml(subject: &str) -> Vec<u8> {
    format!(
        "From: Bob <bob@example.org>\r\nTo: Ada <ada@example.org>\r\nSubject: {subject}\r\nDate: Wed, 14 Oct 2026 10:00:00 +0000\r\n\
         Message-ID: <{}@example.org>\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nThe body of {subject}.\r\n",
        subject.to_lowercase().replace(' ', "-")
    )
    .into_bytes()
}

fn servers() -> (FakeImap, FakeSmtp) {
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
    let imap = Fake::imap(ImapWorld {
        user: "ada".into(),
        password: PASSWORD.into(),
        mailboxes: vec![mailbox("INBOX", "\\HasNoChildren", vec![message(1, "Hello"), message(2, "Lunch")]), mailbox("Sent", "\\Sent", Vec::new())],
        ..Default::default()
    });
    let smtp = Fake::smtp(SmtpWorld { user: "ada".into(), password: PASSWORD.into(), auth: true, ..Default::default() });
    (imap, smtp)
}

/// A mailbox with one IMAP account at the fake servers, signing in with a password.
fn session(imap: &FakeImap, smtp: &FakeSmtp) -> (Session, u64) {
    let mut s = Session::new(Mailbox::with_local_account("", ""));
    let added = s
        .run(
            "account.add",
            &json!({
                "email": "ada@example.org", "username": "ada", "kind": "imap",
                "incoming": {"host": "127.0.0.1", "port": imap.port, "security": "none"},
                "outgoing": {"host": "127.0.0.1", "port": smtp.port, "security": "none"},
            }),
        )
        .unwrap();
    (s, added["id"].as_u64().unwrap())
}

/// Take in until the run is over (ten seconds at most).
fn until_over(sr: &mut SendReceive, s: &mut Session, c: &Context) -> Taken {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match sr.take_result(s, c) {
            Taken::Piece | Taken::Pending => {}
            other => return other,
        }
        assert!(Instant::now() < deadline, "the run never ended");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn subjects(s: &Session, account: u64, kind: FolderKind) -> Vec<String> {
    let folder = s.mailbox.folder_of_kind(account, kind).unwrap();
    let mut found: Vec<String> = s.mailbox.messages_in(folder).map(|m| m.subject.clone()).collect();
    found.sort();
    found
}

#[test]
fn an_imap_account_sends_its_outbox_and_brings_its_mail() {
    let (imap, smtp) = servers();
    let (mut s, account) = session(&imap, &smtp);
    let outbox = s.mailbox.folder_of_kind(account, FolderKind::Outbox).unwrap();
    s.mailbox
        .add_message(Message {
            account,
            folder: outbox,
            to: vec![Address::new("Bob", "bob@example.org")],
            subject: "Going out".into(),
            ..Default::default()
        })
        .unwrap();
    let store = Store::default();
    let c = ctx(&store, true);
    let mut sr = SendReceive::new().graph_only().with_imap();
    assert!(sr.eligible(&s, account));
    assert_eq!(sr.adopt_password(&s, &c, account, PASSWORD), Adopted::Kept);
    let key = secret_key("password", s.mailbox.account(account).unwrap());
    assert_eq!(store.get(&key).as_deref(), Some(PASSWORD), "kept where the owner lets it be");
    assert_eq!(sr.take_written_keys(), [key], "and named for the index of what was written");
    let h = host();
    assert!(sr.start_round(&mut s, &c, &[account]));
    assert!(matches!(sr.what_to_run(&h, &mut s, &c), Step::Started { account: a } if a == account));
    assert!(matches!(until_over(&mut sr, &mut s, &c), Taken::Done { account: a, errors } if a == account && errors.is_empty()));
    assert_eq!(subjects(&s, account, FolderKind::Inbox), ["Hello", "Lunch"]);
    assert_eq!(smtp.world().delivered.len(), 1, "the Outbox went through SMTP");
    assert!(s.mailbox.messages_in(outbox).next().is_none(), "and left the Outbox");
}

#[test]
fn a_password_is_asked_for_only_when_the_owner_asked_for_the_run() {
    let (imap, smtp) = servers();
    let (mut s, account) = session(&imap, &smtp);
    let store = Store::default();
    let c = ctx(&store, true);
    let mut sr = SendReceive::new().graph_only().with_imap();
    let h = host();
    // A round the owner asked for, without a password: it is wanted.
    assert!(sr.start_round(&mut s, &c, &[account]));
    assert!(matches!(sr.what_to_run(&h, &mut s, &c), Step::Password { account: a } if a == account));
    // One by itself leaves the account out, quietly.
    s.driver.round.begin_round(&[account], true);
    assert!(matches!(sr.what_to_run(&h, &mut s, &c), Step::LeftOut { why: Left::NoSignIn, .. }));
    assert_eq!(imap.world().connections, 0, "no server was asked anything");
    // A password remembered from before is found in the store.
    store.set(&secret_key("password", s.mailbox.account(account).unwrap()), PASSWORD).unwrap();
    assert_eq!(sr.password_for(&s, &c, account).as_deref(), Some(PASSWORD));
    // But not when the owner doesn't let sign-ins be remembered.
    assert_eq!(sr.password_for(&s, &ctx(&store, false), account), None);
}

#[test]
fn a_password_the_server_turns_down_is_forgotten_and_asked_for_again() {
    let (imap, smtp) = servers();
    let (mut s, account) = session(&imap, &smtp);
    let store = Store::default();
    let c = ctx(&store, true);
    let mut sr = SendReceive::new().graph_only().with_imap();
    sr.adopt_password(&s, &c, account, "not-the-password");
    let h = host();
    assert!(sr.start_round(&mut s, &c, &[account]));
    assert!(matches!(sr.what_to_run(&h, &mut s, &c), Step::Started { .. }));
    assert!(matches!(until_over(&mut sr, &mut s, &c), Taken::SignInAgain { account: a, consent: false } if a == account));
    assert_eq!(sr.password_for(&s, &c, account), None, "forgotten for the session");
    assert_eq!(store.get(&secret_key("password", s.mailbox.account(account).unwrap())), None, "and in the store");
}

#[test]
fn without_imap_an_imap_account_is_the_front_ends_and_a_shared_or_oauth_one_is_never_run_here() {
    let (imap, smtp) = servers();
    let (mut s, account) = session(&imap, &smtp);
    let store = Store::default();
    let c = ctx(&store, true);
    let graph_only = SendReceive::new().graph_only();
    assert!(!graph_only.eligible(&s, account));
    let mut sr = SendReceive::new().graph_only().with_imap();
    assert_eq!(sr.adopt_password(&s, &c, account, ""), Adopted::Refused, "no password, nothing kept");
    // An account that signs in on a provider's page is the window's.
    s.run("account.edit", &json!({"id": account, "auth": "oauth2", "provider": "google"})).unwrap();
    assert!(!sr.eligible(&s, account));
    assert_eq!(sr.adopt_password(&s, &c, account, PASSWORD), Adopted::Refused);
    let h = host();
    s.driver.round.begin_round(&[account], false);
    assert!(matches!(sr.what_to_run(&h, &mut s, &c), Step::Unsupported { .. }));
}

#[test]
fn forgetting_the_sign_ins_forgets_the_passwords_and_nothing_is_kept_unconfirmed() {
    let (imap, smtp) = servers();
    let (s, account) = session(&imap, &smtp);
    let store = Store::default();
    let c = ctx(&store, false);
    let mut sr = SendReceive::new().graph_only().with_imap();
    assert_eq!(sr.adopt_password(&s, &c, account, PASSWORD), Adopted::Kept);
    assert!(store.0.lock().unwrap().is_empty(), "not remembered: in memory alone");
    assert_eq!(sr.password_for(&s, &c, account).as_deref(), Some(PASSWORD));
    assert!(sr.imap_access(&s, &c, account).is_some_and(|(a, p)| a.id == account && p == PASSWORD));
    sr.forget();
    assert_eq!(sr.password_for(&s, &c, account), None);
    let unconfirmed = Context { unconfirmed: true, ..ctx(&store, true) };
    assert_eq!(sr.adopt_password(&s, &unconfirmed, account, PASSWORD), Adopted::Refused);
    assert!(store.0.lock().unwrap().is_empty());
}
