// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! IMAP accounts through the binding: Add Account's lookup and check, Send/Receive, the password
//! given again, Remove Account, and a message opened whole, against the fake IMAP and SMTP
//! servers on loopback. Nothing here leaves this machine; every address is `example.org`'s.

use std::sync::Arc;
use std::time::{Duration, Instant};

use mailcraft_engine::Session;
use mailcraft_host::secrets::secret_key;
use mailcraft_model::{Address, DownloadInFull, FolderKind, KeepOffline, Mailbox, Message};
use mailcraft_net::fake::{Fake, FakeImap, FakeMailbox, FakeMessage, FakeSmtp, ImapWorld, SmtpWorld};

use crate::fake_tests::{FakePlatform, block_on, now};
use crate::sync_tests::drain;
use crate::{Core, CoreError, DownloadSettings, Event, ImapOutcome, ImapSettings, KeepWindow, MailServer, OpenState, ServerSecurity, ServersFrom};

const PASSWORD: &str = "app-password-1";
const EMAIL: &str = "ada@example.org";

fn eml(subject: &str, text: &str) -> Vec<u8> {
    format!(
        "From: Bob <bob@example.org>\r\nTo: Ada <ada@example.org>\r\nSubject: {subject}\r\nDate: Tue, 13 Oct 2026 09:00:00 +0000\r\n\
         Message-ID: <{}@example.org>\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n{text}\r\n",
        subject.to_lowercase().replace(' ', "-")
    )
    .into_bytes()
}

/// A message of the fake server that arrived on `day` (`13-Oct-2026`).
fn arrived(uid: u32, day: &str, subject: &str, text: &str) -> FakeMessage {
    FakeMessage { uid, flags: String::new(), internal_date: format!("{day} 09:00:00 +0000"), body: eml(subject, text), claimed_size: None }
}

/// An Inbox with yesterday's mail, last month's, and June's; a Sent folder; and SMTP.
fn servers() -> (FakeImap, FakeSmtp) {
    let mailbox = |raw: &str, flags: &str, messages| FakeMailbox {
        raw: raw.into(),
        flags: flags.into(),
        uid_validity: 11,
        messages,
        refuse_open: false,
        next_uid: 0,
    };
    let inbox = vec![
        arrived(1, "2-Jun-2026", "June news", "Old."),
        arrived(4, "1-Oct-2026", "Early October", "Within the month."),
        arrived(7, "13-Oct-2026", "Yesterday", "Hello Ada."),
    ];
    let imap = Fake::imap(ImapWorld {
        user: "ada".into(),
        password: PASSWORD.into(),
        mailboxes: vec![mailbox("INBOX", "\\HasNoChildren", inbox), mailbox("Sent", "\\Sent", Vec::new())],
        ..Default::default()
    });
    let smtp = Fake::smtp(SmtpWorld { user: "ada".into(), password: PASSWORD.into(), auth: true, ..Default::default() });
    (imap, smtp)
}

fn settings(imap: &FakeImap, smtp: &FakeSmtp) -> ImapSettings {
    ImapSettings {
        email: EMAIL.into(),
        name: "Ada Lovelace".into(),
        username: "ada".into(),
        incoming: MailServer { host: "127.0.0.1".into(), port: imap.port, security: ServerSecurity::Tls },
        outgoing: MailServer { host: "127.0.0.1".into(), port: smtp.port, security: ServerSecurity::StartTls },
    }
}

fn download() -> DownloadSettings {
    DownloadSettings { window: KeepWindow::Month1, storage_mb: 500 }
}

/// A core over an empty mailbox at the tests' clock, rounds only when asked.
fn core() -> (Arc<Core>, Arc<FakePlatform>) {
    let platform = FakePlatform::new();
    let core = Core::start(platform.clone(), || {
        let mut s = Session::at(Mailbox::with_local_account("", ""), now(), 0);
        s.prefs.sync_minutes = 0;
        s
    })
    .unwrap();
    (core, platform)
}

/// The events until one `found` says so (ten seconds at most).
fn until(core: &Core, found: impl Fn(&Event) -> bool) -> Vec<Event> {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut all = Vec::new();
    loop {
        all.extend(drain(core));
        if all.iter().any(&found) {
            let _ = block_on(core.call(|_| Ok(())));
            all.extend(drain(core));
            return all;
        }
        assert!(Instant::now() < deadline, "it never came: {all:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn subjects(core: &Core, account: u64, kind: FolderKind) -> Vec<String> {
    block_on(core.call(move |s| {
        let folder = s.mailbox.folder_of_kind(account, kind).unwrap();
        let mut found: Vec<String> = s.mailbox.messages_in(folder).map(|m| m.subject.clone()).collect();
        found.sort();
        Ok(found)
    }))
    .unwrap()
}

fn password_key(core: &Core, account: u64) -> String {
    block_on(core.call(move |s| Ok(secret_key("password", s.mailbox.account(account).unwrap())))).unwrap()
}

fn kept(platform: &FakePlatform, key: &str) -> Option<String> {
    platform.secrets.kept.lock().unwrap().iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
}

fn added(core: &Core, imap: &FakeImap, smtp: &FakeSmtp) -> u64 {
    match block_on(core.add_imap_account(settings(imap, smtp), PASSWORD.into(), download())).unwrap() {
        ImapOutcome::Added { account } => account,
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_lookup_knows_gmail_and_microsoft_by_the_domain_and_guesses_the_rest() {
    let (core, _) = core();
    let gmail = block_on(core.look_up_servers("someone@gmail.com".into())).unwrap();
    assert!(!gmail.microsoft);
    assert_eq!((gmail.service.as_str(), gmail.from), ("Gmail", ServersFrom::Known));
    assert_eq!(gmail.settings.incoming, MailServer { host: "imap.gmail.com".into(), port: 993, security: ServerSecurity::Tls });
    assert_eq!(gmail.settings.outgoing, MailServer { host: "smtp.gmail.com".into(), port: 465, security: ServerSecurity::Tls });
    assert!(gmail.note.contains("app password"), "{gmail:?}");
    assert!(gmail.outside.is_empty() && !gmail.unasked);
    let outlook = block_on(core.look_up_servers("someone@outlook.com".into())).unwrap();
    assert!(outlook.microsoft, "{outlook:?}");
    // A domain nobody here knows: a test's build asks nobody, so the usual names are a guess.
    let other = block_on(core.look_up_servers(" Ada@Example.org ".into())).unwrap();
    assert_eq!((other.from, other.unasked), (ServersFrom::Guess, true));
    assert_eq!(other.settings.incoming.host, "imap.example.org");
    assert_eq!(other.settings.email, "Ada@Example.org");
    for junk in ["", "ada", "@example.org", "ada@", "ada@ex ample.org", "ada@\u{0}.org"] {
        assert!(matches!(block_on(core.look_up_servers(junk.into())), Err(CoreError::BadRequest { .. })), "{junk:?}");
    }
}

#[test]
fn an_account_is_checked_with_its_servers_added_and_its_password_kept() {
    let (imap, smtp) = servers();
    let (core, platform) = core();
    let account = added(&core, &imap, &smtp);
    // Both servers were signed in to before anything was kept.
    assert_eq!((imap.world().connections, smtp.world().sign_ins), (1, 1));
    let key = password_key(&core, account);
    assert_eq!(kept(&platform, &key).as_deref(), Some(PASSWORD));
    let (kind, keep, size, limits) = block_on(core.call(move |s| {
        let a = s.mailbox.account(account).unwrap();
        Ok((a.kind, a.keep_offline, a.download_in_full, s.mailbox.device_limits.is_some()))
    }))
    .unwrap();
    assert_eq!((kind, keep, size, limits), (mailcraft_model::AccountKind::Imap, KeepOffline::Month1, DownloadInFull::UpTo1Mb, true));
    assert!(block_on(core.has_password(account)).unwrap());
    // The same address again is the same account.
    let again = block_on(core.add_imap_account(settings(&imap, &smtp), PASSWORD.into(), download())).unwrap();
    assert_eq!(again, ImapOutcome::AlreadyAdded { account });
    // No secret in any event.
    assert!(!format!("{:?}", drain(&core)).contains(PASSWORD));
}

#[test]
fn a_refused_password_or_a_server_out_of_reach_keeps_nothing() {
    let (imap, smtp) = servers();
    let (core, platform) = core();
    let refused = block_on(core.add_imap_account(settings(&imap, &smtp), "not-it".into(), download())).unwrap();
    assert_eq!(refused, ImapOutcome::PasswordRefused);
    // A port nobody listens on.
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut nowhere = settings(&imap, &smtp);
    nowhere.incoming.port = closed;
    let unreachable = block_on(core.add_imap_account(nowhere, PASSWORD.into(), download())).unwrap();
    assert!(matches!(&unreachable, ImapOutcome::Unreachable { reason } if !reason.contains(PASSWORD)), "{unreachable:?}");
    // What can't be a server, an address or a password is refused before anything goes out.
    let mut bad_host = settings(&imap, &smtp);
    bad_host.incoming.host = "imap.example.org/../x y".into();
    let mut bad_address = settings(&imap, &smtp);
    bad_address.email = "not an address".into();
    for (settings, password) in [(bad_host, PASSWORD), (bad_address, PASSWORD), (settings(&imap, &smtp), ""), (settings(&imap, &smtp), "a\0b")] {
        let outcome = block_on(core.add_imap_account(settings, password.into(), download())).unwrap();
        assert!(matches!(outcome, ImapOutcome::Failed { .. }), "{outcome:?}");
    }
    let accounts = block_on(core.call(|s| Ok(s.mailbox.accounts.iter().filter(|a| a.kind == mailcraft_model::AccountKind::Imap).count()))).unwrap();
    assert_eq!(accounts, 0);
    assert!(platform.secrets.kept.lock().unwrap().iter().all(|(_, v)| v != PASSWORD && v != "not-it"));
}

#[test]
fn send_receive_sends_the_outbox_and_brings_only_the_windows_mail() {
    let (imap, smtp) = servers();
    let (core, _) = core();
    let account = added(&core, &imap, &smtp);
    block_on(core.call(move |s| {
        let outbox = s.mailbox.folder_of_kind(account, FolderKind::Outbox).unwrap();
        let to = vec![Address::new("Bob", "bob@example.org")];
        s.mailbox.add_message(Message { account, folder: outbox, to, subject: "Going out".into(), ..Default::default() }).unwrap();
        Ok(())
    }))
    .unwrap();
    assert!(block_on(core.sync_now()).unwrap().started);
    let events = until(&core, |e| matches!(e, Event::SyncFinished { .. }));
    assert!(events.iter().any(|e| matches!(e, Event::SyncFinished { finished: true, .. })), "{events:?}");
    // A month back from the fourteenth of October: June's mail isn't listed.
    assert_eq!(subjects(&core, account, FolderKind::Inbox), ["Early October", "Yesterday"]);
    assert_eq!(smtp.world().delivered.len(), 1, "the Outbox went through SMTP");
    assert!(subjects(&core, account, FolderKind::Outbox).is_empty());
    let status = block_on(core.sync_status()).unwrap();
    assert!(status.unsupported.is_empty() && status.needs_sign_in.is_empty(), "{status:?}");
    // A background run brings what came since.
    imap.world().mailboxes[0].messages.push(arrived(9, "14-Oct-2026", "Today", "New."));
    let summary = block_on(core.background_sync(10_000)).unwrap();
    assert!(summary.ran && summary.finished, "{summary:?}");
    assert!(subjects(&core, account, FolderKind::Inbox).contains(&"Today".to_string()));
}

#[test]
fn a_password_the_server_turns_down_is_asked_for_again_and_given() {
    let (imap, smtp) = servers();
    let (core, platform) = core();
    let account = added(&core, &imap, &smtp);
    let key = password_key(&core, account);
    // The owner changed it elsewhere.
    imap.world().password = "a-new-one".into();
    assert!(block_on(core.sync_now()).unwrap().started);
    let events = until(&core, |e| matches!(e, Event::SyncFinished { .. }));
    assert!(events.iter().any(|e| matches!(e, Event::SignInNeeded { account: a } if *a == account)), "{events:?}");
    assert_eq!(block_on(core.sync_status()).unwrap().needs_sign_in, [account]);
    assert_eq!(kept(&platform, &key), None, "a refused password is forgotten");
    assert!(!block_on(core.has_password(account)).unwrap());
    // `sign_in` is a Microsoft account's: this one says how it signs in.
    assert!(matches!(block_on(core.sign_in(account)), Err(CoreError::Failed { reason }) if reason.contains("password")));
    assert_eq!(block_on(core.give_password(account, "wrong".into())).unwrap(), ImapOutcome::PasswordRefused);
    smtp.world().password = "a-new-one".into();
    assert_eq!(block_on(core.give_password(account, "a-new-one".into())).unwrap(), ImapOutcome::Accepted);
    assert_eq!(kept(&platform, &key).as_deref(), Some("a-new-one"));
    assert!(block_on(core.sync_status()).unwrap().needs_sign_in.is_empty());
    assert!(block_on(core.sync_now()).unwrap().started);
    until(&core, |e| matches!(e, Event::SyncFinished { .. }));
    assert_eq!(subjects(&core, account, FolderKind::Inbox).len(), 2);
}

#[test]
fn removing_the_account_or_every_sign_in_takes_the_password_away() {
    let (imap, smtp) = servers();
    let (core, platform) = core();
    let account = added(&core, &imap, &smtp);
    let key = password_key(&core, account);
    block_on(core.forget_sign_ins()).unwrap();
    assert_eq!(kept(&platform, &key), None);
    assert!(!block_on(core.has_password(account)).unwrap());
    assert_eq!(block_on(core.give_password(account, PASSWORD.into())).unwrap(), ImapOutcome::Accepted);
    assert!(kept(&platform, &key).is_some());
    block_on(core.remove_account(account)).unwrap();
    assert_eq!(kept(&platform, &key), None);
    assert!(block_on(core.call(move |s| Ok(s.mailbox.account(account).is_none()))).unwrap());
    // (A password for an account that is gone has nowhere to go.)
    assert!(matches!(block_on(core.give_password(account, PASSWORD.into())), Err(CoreError::BadRequest { .. })));
}

#[test]
fn a_message_larger_than_the_phone_takes_whole_comes_whole_when_opened() {
    let (imap, smtp) = servers();
    let large = "x".repeat(1_200_000);
    imap.world().mailboxes[0].messages.push(arrived(8, "13-Oct-2026", "Large", &large));
    let (core, _) = core();
    let account = added(&core, &imap, &smtp);
    assert!(block_on(core.sync_now()).unwrap().started);
    until(&core, |e| matches!(e, Event::SyncFinished { .. }));
    let id = block_on(core.call(move |s| {
        let m = s.mailbox.messages.values().find(|m| m.account == account && m.subject == "Large").unwrap();
        Ok((m.id, m.not_downloaded > 0))
    }))
    .unwrap();
    assert!(id.1, "only its header came with the run (1 MB on the phone)");
    assert!(!block_on(core.message(id.0, 400.0, false)).unwrap().whole);
    assert_eq!(block_on(core.open_message(id.0)).unwrap(), OpenState::Fetching);
    let events = until(&core, |e| matches!(e, Event::MessageFetched { .. } | Event::FetchFailed { .. }));
    assert!(events.iter().any(|e| matches!(e, Event::MessageFetched { message } if *message == id.0)), "{events:?}");
    let view = block_on(core.message(id.0, 400.0, false)).unwrap();
    assert!(view.whole);
    // Fetched for reading: nothing on the server was marked as read.
    assert!(imap.world().mailboxes[0].messages.iter().all(|m| !m.has("\\Seen")));
    // Opened again, it is here.
    assert_eq!(block_on(core.open_message(id.0)).unwrap(), OpenState::Here);
}

#[test]
fn opening_without_a_password_says_the_account_has_to_be_signed_in() {
    let (imap, smtp) = servers();
    let large = "x".repeat(1_200_000);
    imap.world().mailboxes[0].messages.push(arrived(8, "13-Oct-2026", "Large", &large));
    let (core, _) = core();
    let account = added(&core, &imap, &smtp);
    assert!(block_on(core.sync_now()).unwrap().started);
    until(&core, |e| matches!(e, Event::SyncFinished { .. }));
    let id =
        block_on(core.call(move |s| Ok(s.mailbox.messages.values().find(|m| m.account == account && m.subject == "Large").unwrap().id))).unwrap();
    block_on(core.forget_sign_ins()).unwrap();
    let state = block_on(core.open_message(id)).unwrap();
    assert!(matches!(state, OpenState::Unavailable { .. }), "{state:?}");
    let events = drain(&core);
    assert!(events.iter().any(|e| matches!(e, Event::SignInNeeded { account: a } if *a == account)), "{events:?}");
}
