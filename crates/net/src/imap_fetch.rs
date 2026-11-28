// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! One message of an IMAP account fetched whole, on the owner's open (MB3.17 for a phone's IMAP
//! accounts): a device that keeps only so much has some of its mail as headers alone (too large
//! for what it takes whole, or taken back to its headers to keep within its storage), and this
//! brings the one the owner opens.
//!
//! The mailbox is opened to read only (`EXAMINE`) and the message asked for with `BODY.PEEK[]`,
//! so that fetching it marks nothing as read. It is the message the device knows only while the
//! mailbox's `UIDVALIDITY` is still the one its UID was learned under. Its size is asked first:
//! one larger than what is taken is never downloaded, and what comes is held to that size too,
//! whatever the server said. The password or token goes only where [`crate::sync`] sends it, and
//! never appears in an error.

use std::sync::atomic::AtomicBool;

use mailcraft_i18n::said;
use mailcraft_model::Account;

use crate::NetError;
use crate::kinds;
use crate::sync::open_imap_with;
use crate::transport::Patience;

/// What a fetch found.
#[derive(Clone, PartialEq, Eq)]
pub enum Fetched {
    /// The whole message, as the server keeps it.
    Whole(Vec<u8>),
    /// The server no longer has it under that UID: deleted, moved, or the mailbox renumbered.
    Gone,
    /// It is larger than what is taken (its size on the server, in bytes).
    TooLarge(u64),
}

/// Messages are long: only their size goes in debug output.
impl std::fmt::Debug for Fetched {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Fetched::Whole(bytes) => write!(f, "Whole({} bytes)", bytes.len()),
            Fetched::Gone => write!(f, "Gone"),
            Fetched::TooLarge(size) => write!(f, "TooLarge({size})"),
        }
    }
}

/// Fetch the message that is `uid` in the mailbox known here as `remote` (learned under
/// `uid_validity`) of `account`, signing in with `secret` (its password, or its access token),
/// when it is at most `most` bytes. Blocks; gives up at once when `cancel` is set.
pub fn fetch(
    account: &Account,
    secret: &str,
    remote: &str,
    uid_validity: u32,
    uid: u32,
    most: u64,
    cancel: &AtomicBool,
) -> Result<Fetched, NetError> {
    if uid == 0 || uid_validity == 0 || remote.trim().is_empty() {
        return Ok(Fetched::Gone);
    }
    let mut imap = open_imap_with(account, secret, &Patience::default(), Some(cancel)).map_err(|e| e.without(secret))?;
    let found = fetch_in(&mut imap, remote, uid_validity, uid, most);
    let _ = imap.logout();
    found.map_err(|e| e.without(secret))
}

fn fetch_in(
    imap: &mut mailcraft_proto::imap::Imap<crate::transport::Stream<'_>>,
    remote: &str,
    uid_validity: u32,
    uid: u32,
    most: u64,
) -> Result<Fetched, NetError> {
    let mailboxes = imap.list()?;
    let Some(mailbox) = mailboxes.iter().find(|m| kinds::selectable(m) && kinds::remote_name(m) == remote) else {
        return Ok(Fetched::Gone);
    };
    let selected = imap.select(&mailbox.raw, true)?;
    if selected.uid_validity != uid_validity {
        return Ok(Fetched::Gone);
    }
    let Some(size) = imap.uid_fetch_sizes(&uid.to_string())?.into_iter().find(|(at, _)| *at == uid).map(|(_, size)| size) else {
        return Ok(Fetched::Gone);
    };
    if size > most {
        return Ok(Fetched::TooLarge(size));
    }
    let Some(bytes) = imap.uid_fetch_message(uid)?.and_then(|m| m.body) else { return Ok(Fetched::Gone) };
    // (What came is held to the size too, whatever the server said of it.)
    let came = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if came > most {
        return Ok(Fetched::TooLarge(came));
    }
    if bytes.is_empty() {
        return Err(NetError::Config(said!("the server sent the message empty")));
    }
    Ok(Fetched::Whole(bytes))
}
