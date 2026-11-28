// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! An IMAP message opened whole on the phone (MB3.17 for IMAP accounts). The phone keeps an IMAP
//! account's messages whole only up to its Download messages in full (1 MB unless the owner
//! chooses more: a larger one comes as its header, MB3.16), and takes the oldest back to their
//! headers to keep within its storage; the owner's open brings such a message whole, up to
//! [`OPEN_MOST_BYTES`] (`mailcraft_net::imap_fetch`, which marks nothing as read).
//!
//! One job at a time, on a thread of the host's, the owner's later opens waiting in a small queue
//! ([`QUEUE`]); its answer is taken in on the session's thread at the driver's next wake, so the
//! mailbox has one writer. It signs in with the password Send/Receive has for the account
//! ([`mailcraft_host::sync::SendReceive::imap_access`]). The app hears `MessageFetched` or
//! `FetchFailed`, and whoever waits for the message (an attachment of it) is answered, as for a
//! Microsoft account's message (`fetch.rs`). A job called off (shutdown, the account removed,
//! the sign-ins forgotten, another mailbox) is let go of, and its answer is never taken in.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};

use mailcraft_engine::Session;
use mailcraft_engine::cmd::imap_again::{headers_alone, take_whole};
use mailcraft_model::Id;

use crate::CoreError;
use crate::fetch::{FetchFailure, OPEN_MOST_BYTES, OpenState, QUEUE, failure_words};
use crate::sync::{Inner, SyncHost};

/// What a job brought, from its thread.
type Answer = Result<Fetched, Failed>;

/// A message that came, or why not.
enum Fetched {
    Whole(Vec<u8>),
    Gone,
    TooLarge,
}

/// Why a job brought nothing.
enum Failed {
    /// The server turned the password down.
    SignIn,
    /// The server couldn't be reached.
    Unreachable,
    Other,
}

struct Job {
    account: Id,
    message: Id,
    /// The opening of the mailbox it was asked in ([`Session::openings`]).
    opening: u64,
    cancel: Arc<AtomicBool>,
    answer: Receiver<Answer>,
}

/// The IMAP opens, in the Send/Receive state's lock.
#[derive(Default)]
pub(crate) struct ImapOpening {
    running: Option<Job>,
    /// Messages waiting for the job under way, by account, oldest first.
    wanted: VecDeque<(Id, Id)>,
}

impl ImapOpening {
    /// Whether a job is under way or waiting (the driver then wakes often).
    pub(crate) fn busy(&self) -> bool {
        self.running.is_some() || !self.wanted.is_empty()
    }

    fn has(&self, message: Id) -> bool {
        self.running.as_ref().is_some_and(|j| j.message == message) || self.wanted.iter().any(|(_, m)| *m == message)
    }
}

/// Fetch one message whole on this thread (blocks).
fn run(account: mailcraft_model::Account, password: String, remote: String, uid_validity: u32, uid: u32, cancel: Arc<AtomicBool>) -> Answer {
    #[cfg(not(target_arch = "wasm32"))]
    {
        use mailcraft_net::NetError;
        use mailcraft_net::imap_fetch::{self, Fetched as Came};
        match imap_fetch::fetch(&account, &password, &remote, uid_validity, uid, OPEN_MOST_BYTES, &cancel) {
            Ok(Came::Whole(bytes)) => Ok(Fetched::Whole(bytes)),
            Ok(Came::Gone) => Ok(Fetched::Gone),
            Ok(Came::TooLarge(_)) => Ok(Fetched::TooLarge),
            Err(e) if e.is_refused_sign_in() => Err(Failed::SignIn),
            Err(NetError::Connect { .. }) => Err(Failed::Unreachable),
            Err(e) => {
                log::info!("fetch: an IMAP message couldn't be fetched: {e}");
                Err(Failed::Other)
            }
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (account, password, remote, uid_validity, uid, cancel);
        Err(Failed::Other)
    }
}

impl SyncHost {
    /// The owner opened IMAP message `message` (shown already): fetched whole when it is here as
    /// its headers alone.
    pub(crate) fn open_imap(&self, session: &mut Session, message: Id) -> Result<OpenState, CoreError> {
        let lang = session.interface_language;
        let m = session.mailbox.message(message).ok_or_else(|| CoreError::BadRequest { reason: "there is no such message".to_string() })?;
        if !headers_alone(m) {
            return Ok(OpenState::Here);
        }
        let account = m.account;
        if session.prefs.offline || matches!(self.host.platform().network(), mailcraft_host::NetworkState::Offline) {
            return Ok(OpenState::Offline);
        }
        let mut inner = self.lock();
        if !inner.imap_open.has(message) {
            // Past the queue's room, the oldest waiting is called off: the owner has moved on.
            if inner.imap_open.wanted.len() >= QUEUE
                && let Some((_, old)) = inner.imap_open.wanted.pop_front()
            {
                self.failed(&mut inner, old, FetchFailure::Cancelled);
            }
            inner.imap_open.wanted.push_back((account, message));
        }
        self.start_imap_open(&mut inner, session);
        let under_way = inner.imap_open.has(message);
        let failure = inner.fetch.last_failure.filter(|(m, _)| *m == message).map(|(_, why)| why);
        self.fetch_busy.store(inner.fetch.busy() || inner.imap_open.busy(), Ordering::Relaxed);
        drop(inner);
        self.pacer.poke();
        if under_way {
            return Ok(OpenState::Fetching);
        }
        Ok(OpenState::Unavailable { reason: failure_words(lang, failure.unwrap_or(FetchFailure::Failed)) })
    }

    /// Start the next waiting open when none is under way.
    fn start_imap_open(&self, inner: &mut Inner, session: &Session) {
        while inner.imap_open.running.is_none() {
            let Some((account, message)) = inner.imap_open.wanted.pop_front() else { return };
            let Some(m) = session.mailbox.message(message).filter(|m| m.account == account) else {
                self.failed(inner, message, FetchFailure::Gone);
                continue;
            };
            if !headers_alone(m) {
                // Whole by now.
                self.fetched(inner, message);
                continue;
            }
            let Some(folder) = session.mailbox.folder(m.folder).filter(|f| !f.remote.is_empty() && f.uid_validity != 0) else {
                self.failed(inner, message, FetchFailure::Gone);
                continue;
            };
            let (remote, uid_validity, uid) = (folder.remote.clone(), folder.uid_validity, m.uid);
            let secrets = self.host.platform().secrets();
            let ctx = self.context(session, secrets.as_deref());
            let Some((record, password)) = inner.sr.imap_access(session, &ctx, account) else {
                self.no_sign_in(inner, account);
                self.failed(inner, message, FetchFailure::SignInNeeded);
                continue;
            };
            let cancel = Arc::new(AtomicBool::new(false));
            let flag = cancel.clone();
            let answer = self.host.run_job("mailcraft-fetch", move |_| run(record, password, remote, uid_validity, uid, flag), || {});
            inner.imap_open.running = Some(Job { account, message, opening: session.openings(), cancel, answer });
        }
    }

    /// One wake of the IMAP opens, on the session's thread: the answer that came taken in, the
    /// next waiting started.
    pub(crate) fn imap_open_step(&self, inner: &mut Inner, session: &mut Session) {
        let done = match inner.imap_open.running.as_ref().map(|job| job.answer.try_recv()) {
            Some(Ok(answer)) => Some(Some(answer)),
            // The job's thread ended without an answer (or never started).
            Some(Err(TryRecvError::Disconnected)) => Some(None),
            Some(Err(TryRecvError::Empty)) | None => None,
        };
        if let Some(answer) = done
            && let Some(job) = inner.imap_open.running.take()
        {
            self.took_imap_open(inner, session, job, answer);
        }
        if self.offline_now(session) {
            for (_, message) in std::mem::take(&mut inner.imap_open.wanted) {
                self.failed(inner, message, FetchFailure::Offline);
            }
        } else {
            self.start_imap_open(inner, session);
        }
        if inner.imap_open.busy() {
            self.fetch_busy.store(true, Ordering::Relaxed);
        }
    }

    fn took_imap_open(&self, inner: &mut Inner, session: &mut Session, job: Job, answer: Option<Answer>) {
        let Job { account, message, opening, cancel, .. } = job;
        if opening != session.openings() || cancel.load(Ordering::Relaxed) {
            log::info!("fetch: an answer for an IMAP open that was called off, or for another mailbox, is let go of");
            return self.failed(inner, message, FetchFailure::Cancelled);
        }
        match answer {
            Some(Ok(Fetched::Whole(bytes))) => {
                if take_whole(&mut session.mailbox, message, &bytes) {
                    // Opened: kept on the phone for the session whatever its limits say.
                    session.keep_for_now([message]);
                    session.mailbox_changed();
                    inner.trim.due = true;
                }
                if session.mailbox.message(message).is_some_and(|m| !headers_alone(m)) {
                    self.fetched(inner, message);
                } else {
                    self.failed(inner, message, FetchFailure::Gone);
                }
            }
            Some(Ok(Fetched::Gone)) => self.failed(inner, message, FetchFailure::Gone),
            Some(Ok(Fetched::TooLarge)) => self.failed(inner, message, FetchFailure::TooLarge),
            Some(Err(Failed::SignIn)) => {
                self.no_sign_in(inner, account);
                self.failed(inner, message, FetchFailure::SignInNeeded);
            }
            Some(Err(Failed::Unreachable)) => self.failed(inner, message, FetchFailure::Offline),
            Some(Err(Failed::Other)) | None => self.failed(inner, message, FetchFailure::Failed),
        }
    }

    /// Call off the IMAP opens under way and waiting: `account`'s, or all of them.
    pub(crate) fn cancel_imap_opens(&self, inner: &mut Inner, account: Option<Id>) {
        let of = |a: Id| account.is_none_or(|x| x == a);
        if inner.imap_open.running.as_ref().is_some_and(|j| of(j.account))
            && let Some(job) = inner.imap_open.running.take()
        {
            job.cancel.store(true, Ordering::Relaxed);
            self.failed(inner, job.message, FetchFailure::Cancelled);
        }
        let wanted = std::mem::take(&mut inner.imap_open.wanted);
        for (a, message) in wanted {
            if of(a) {
                self.failed(inner, message, FetchFailure::Cancelled);
            } else {
                inner.imap_open.wanted.push_back((a, message));
            }
        }
    }

    /// Whether the phone has no network or Work Offline is on.
    fn offline_now(&self, session: &Session) -> bool {
        session.prefs.offline || matches!(self.host.platform().network(), mailcraft_host::NetworkState::Offline)
    }
}
