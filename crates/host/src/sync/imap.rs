// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! An IMAP account's run in a host with no window (the phone's IMAP accounts): the engine's
//! `sync.request` for the account ([`mailcraft_engine::cmd::account::sync_request`]), the run
//! itself on a thread of the host's (`mailcraft_net::sync_with`: the Outbox through SMTP, then
//! IMAP both ways), and its pieces taken in as they come
//! ([`mailcraft_engine::cmd::account::apply_sync_part`]), as the desktop's window does it.
//!
//! Only an account that signs in with a password is run here (one that signs in on a provider's
//! page is the window's), and only for a host that asks for it ([`SendReceive::with_imap`]).
//! Its password lives in this session's memory and, when the owner lets sign-ins be remembered,
//! in the platform's credential store under [`secret_key`]`("password", account)`, and nowhere
//! else: never in an error, a log line or `Debug` output. A server that turns it down
//! ([`mailcraft_model::sync::SyncResult::sign_in_refused`]) has it forgotten in both, and the run
//! ends as [`Taken::SignInAgain`]: the owner gives it again.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};

use mailcraft_engine::Session;
use mailcraft_engine::cmd::account::{SyncTotals, apply_sync_part, sync_request};
use mailcraft_engine::sync_driver::waiting_to_go;
use mailcraft_model::sync::{SyncPhase, SyncRequest, SyncResult};
use mailcraft_model::{Account, AccountKind, Id};

use super::{Adopted, Context, Left, Leg, Running, SendReceive, Step, Taken};
use crate::Host;
use crate::secrets::secret_key;

/// How an IMAP run is done: the request, the flag that calls it off, and where its pieces go.
pub(super) type ImapRunner = Arc<dyn Fn(SyncRequest, Arc<AtomicBool>, SyncSender<SyncResult>) + Send + Sync>;

/// The real network (the tests' servers are on this machine, over the same code).
pub(super) fn real_runner() -> ImapRunner {
    #[cfg(not(target_arch = "wasm32"))]
    return Arc::new(|request: SyncRequest, cancel: Arc<AtomicBool>, pieces: SyncSender<SyncResult>| {
        mailcraft_net::sync_with(&request, &cancel, &mut |piece| {
            // Nobody takes the pieces in any more (the run was let go of): stop.
            if pieces.send(piece).is_err() {
                cancel.store(true, Ordering::Relaxed);
            }
        });
    });
    #[cfg(target_arch = "wasm32")]
    Arc::new(|request: SyncRequest, _cancel: Arc<AtomicBool>, pieces: SyncSender<SyncResult>| {
        let _ = pieces.send(SyncResult {
            account: request.account.id,
            email: request.account.email.clone(),
            errors: vec!["this build can't connect to mail servers".into()],
            ..Default::default()
        });
    })
}

/// What an IMAP run under way has brought so far.
pub(super) struct ImapLeg {
    pieces: Receiver<SyncResult>,
    /// What its pieces changed, added up.
    totals: SyncTotals,
    /// A server turned the password down.
    refused: bool,
}

impl SendReceive {
    /// Run IMAP accounts that sign in with a password too (the phone), alongside those kept in
    /// step through Microsoft Graph. Off by default: the window runs them its own way.
    #[must_use]
    pub fn with_imap(mut self) -> Self {
        self.imap = true;
        self
    }

    /// Whether `a` is an IMAP account this state runs: one of its own that signs in with a
    /// password, for a host that runs them.
    pub(super) fn runs_imap(&self, a: &Account) -> bool {
        self.imap && a.kind == AccountKind::Imap && a.oauth.is_none() && !a.is_shared()
    }

    /// Take in the password the owner gave for IMAP account `account` (Add Account checked it
    /// with the server, or the owner typed it again): kept for the session, and in the credential
    /// store when the owner lets sign-ins be remembered. Refused when the account is gone, isn't
    /// one this state runs, or the mailbox is unconfirmed or its data removed.
    pub fn adopt_password(&mut self, session: &Session, ctx: &Context, account: Id, password: &str) -> Adopted {
        self.follow_opening(session);
        let Some(a) = session.mailbox.account(account) else { return Adopted::Refused };
        if ctx.held() || !self.runs_imap(a) || password.is_empty() {
            return Adopted::Refused;
        }
        if ctx.remember
            && let Some(store) = ctx.secrets
        {
            let key = secret_key("password", a);
            if self.written.len() >= 1000 && !self.written.contains(&key) {
                log::warn!("couldn't keep a password in the operating system's credential store: too many entries are waiting to be reported");
            } else if store.set(&key, password).is_err() {
                // (A store error can echo its input: nothing of it is logged.)
                log::warn!("couldn't keep a password in the operating system's credential store");
                store.delete(&key);
            } else if !self.written.contains(&key) {
                self.written.push(key);
            }
        }
        self.passwords.insert(account, password.to_string());
        Adopted::Kept
    }

    /// IMAP account `account`'s password as a run finds it: this session's, else the credential
    /// store's when the owner lets sign-ins be remembered. Nothing while the mailbox is
    /// unconfirmed or its data removed.
    pub fn password_for(&self, session: &Session, ctx: &Context, account: Id) -> Option<String> {
        if ctx.held() {
            return None;
        }
        if let Some(kept) = self.passwords.get(&account).filter(|p| !p.is_empty()) {
            return Some(kept.clone());
        }
        let (store, a) = (ctx.secrets?, session.mailbox.account(account)?);
        if !ctx.remember || !self.runs_imap(a) {
            return None;
        }
        store.get(&secret_key("password", a)).filter(|p| !p.is_empty())
    }

    /// Forget IMAP account `a`'s password: this session's, and the credential store's (its server
    /// turned it down, or the account is going: `a` is the account as it was, so that its entry is
    /// found once it is gone from the mailbox too).
    pub fn forget_password(&mut self, ctx: &Context, a: &Account) {
        self.passwords.remove(&a.id);
        if let Some(store) = ctx.secrets {
            store.delete(&secret_key("password", a));
        }
    }

    /// What a job that fetches IMAP account `account`'s mail signs in with: the account and its
    /// password. `None` when there is none, the account isn't one a round may include, Work
    /// Offline is on, or the mailbox is unconfirmed or its data removed.
    pub fn imap_access(&mut self, session: &Session, ctx: &Context, account: Id) -> Option<(Account, String)> {
        self.follow_opening(session);
        if session.prefs.offline || ctx.held() || !self.eligible(session, account) {
            return None;
        }
        let a = session.mailbox.account(account).filter(|a| self.runs_imap(a))?.clone();
        let password = self.password_for(session, ctx, account)?;
        Some((a, password))
    }

    /// Start `account`'s IMAP run: what waits in its Outbox goes first, then the changes made
    /// here, then new mail comes. A run nobody asked for, without a password at hand, is left out
    /// quietly; one somebody asked for says the password is wanted.
    pub(super) fn start_imap(&mut self, host: &Host, session: &mut Session, ctx: &Context, account: Id, quiet: bool) -> Step {
        // A message an earlier run handed over, whose answer never came back, may have gone: it
        // is held for the owner, never sent again by itself (AU3-26).
        let _ = session.send_hold_unanswered(account);
        let Some(password) = self.password_for(session, ctx, account) else {
            session.sync_progress.leave_out(account);
            return if quiet { Step::LeftOut { account, why: Left::NoSignIn } } else { Step::Password { account } };
        };
        let mut request = match sync_request(session, account) {
            Ok(request) => request,
            Err(e) => {
                log::warn!("send/receive: an IMAP account's request couldn't be made: {e}");
                session.sync_progress.leave_out(account);
                return Step::LeftOut { account, why: Left::Refused };
            }
        };
        // A run that only tells the server what changed here, when that is all it was started for.
        request.push_only = session.driver.round.push_only_next.remove(&account) && quiet && request.outbox.is_empty();
        request.password = password;
        // What it sends is marked so, on disk, before it leaves (AU3-26).
        let going: Vec<Id> = request.outbox.iter().map(|m| m.id).collect();
        if let Some(rev) = session.send_marking(account, &going)
            && let Some(persist) = ctx.persist
            && let Err(e) = persist(session, rev)
        {
            log::warn!("send/receive: the mailbox couldn't be saved before sending; nothing is sent: {e}");
            session.sending_answered(account);
            session.sync_progress.leave_out(account);
            return Step::LeftOut { account, why: Left::NotSaved };
        }
        let full = !request.push_only;
        let (tx, pieces) = sync_channel(8);
        // A flag of this run's own: an earlier job that is still winding down can't call it off.
        self.cancel = Arc::new(AtomicBool::new(false));
        let (runner, cancel) = (self.imap_runner.clone(), self.cancel.clone());
        session.sync_progress.phase(account, SyncPhase::Sending);
        // (The pieces are the answer: the job's own return says nothing more.)
        let _done = host.run_job("send-receive", move |_platform| runner(request, cancel, tx), || {});
        self.running = Some(Running {
            account,
            quiet,
            opening: session.openings(),
            leg: Leg::Imap(ImapLeg { pieces, totals: SyncTotals::default(), refused: false }),
            baseline: None,
            called_off: false,
            stopped: false,
            errors: Vec::new(),
            full,
        });
        Step::Started { account }
    }

    /// Take in what the IMAP run under way has brought so far: a few pieces at a time, and the
    /// end of the run with its last.
    pub(super) fn take_imap(&mut self, session: &mut Session, ctx: &Context) -> Taken {
        let Some(running) = self.running.as_mut() else { return Taken::Nothing };
        let (account, quiet) = (running.account, running.quiet);
        let Leg::Imap(leg) = &mut running.leg else { return Taken::Nothing };
        let (mut piece_taken, mut over, mut cut) = (false, false, false);
        // A few a call: each one changes the lists, and the caller should stay quick.
        for _ in 0..4 {
            match leg.pieces.try_recv() {
                Ok(piece) => {
                    piece_taken = true;
                    leg.refused |= piece.sign_in_refused;
                    let (last, downloading) = (!piece.partial, !piece.folders.is_empty());
                    if let Err(e) = apply_sync_part(session, &mut leg.totals, piece) {
                        running.errors.push(e.to_string());
                        session.driver.sending.doubted();
                    }
                    // Once it brings mail down, the run has told the server what there was to tell:
                    // what waits beyond what waits now was done here since.
                    if downloading && running.baseline.is_none() {
                        running.baseline = Some(waiting_to_go(session, account));
                    }
                    if last {
                        over = true;
                        break;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    log::warn!("send/receive: an IMAP run ended without its last piece (its thread ended early)");
                    (over, cut) = (true, true);
                    break;
                }
            }
        }
        // Something the owner did waits while a long run is still bringing mail down: the run is
        // called off, which loses nothing, and the next one tells the server first.
        if !over
            && !running.called_off
            && !running.stopped
            && let Some(baseline) = running.baseline
            && session.driver.auto_sync()
            && session.driver.round.run_look_due(true, ctx.now_ms)
            && waiting_to_go(session, account) > baseline
        {
            self.cancel.store(true, Ordering::Relaxed);
            running.called_off = true;
        }
        if !over {
            return if piece_taken { Taken::Piece } else { Taken::Pending };
        }
        let Some(Running { leg: Leg::Imap(leg), called_off, mut errors, .. }) = self.running.take() else { return Taken::Nothing };
        if cut {
            session.end_run_unfinished(account);
            session.sync_progress.end(account, false);
            errors.push("Send/Receive stopped unexpectedly".to_string());
        }
        // What it sent is filed, and what it didn't is known not to have gone (AU3-26).
        session.send_run_answered(account);
        // Called off so that what the owner did could go out: it goes on at once, as it was.
        if called_off {
            session.driver.round.put_back(account, quiet);
        }
        // What still waits after this run doesn't start another every few seconds.
        let waiting = waiting_to_go(session, account);
        session.driver.round.note_pushed(account, waiting, ctx.now_ms);
        if leg.refused {
            // Asking again with the same password changes nothing: the owner gives it again.
            if let Some(a) = session.mailbox.account(account).cloned() {
                self.forget_password(ctx, &a);
            }
            return Taken::SignInAgain { account, consent: false };
        }
        let mut all = leg.totals.errors;
        all.append(&mut errors);
        Taken::Done { account, errors: all }
    }
}
