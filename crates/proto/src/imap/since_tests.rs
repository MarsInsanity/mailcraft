// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `UID SEARCH SINCE`: where a mailbox's mail of a window starts (MB3.16, a phone's IMAP accounts).

use super::*;
use crate::script::Script;

#[test]
fn the_lowest_uid_since_a_day_is_found() {
    let mut s = Script::new("* SEARCH 40 12 x 0 977\r\n* SEARCH 15\r\nA0001 OK done\r\nA0002 OK done\r\n");
    let mut imap = Imap::resume(&mut s);
    // The lowest of what is named, however the server orders it or splits it; 0 and words aren't UIDs.
    assert_eq!(imap.lowest_uid_since(2026, 10, 4), Ok(Some(12)));
    // Nothing since then: none.
    assert_eq!(imap.lowest_uid_since(2026, 12, 31), Ok(None));
    assert_eq!(s.sent(), "A0001 UID SEARCH SINCE 4-Oct-2026\r\nA0002 UID SEARCH SINCE 31-Dec-2026\r\n");
}

#[test]
fn a_day_that_is_no_day_is_refused_unsent() {
    for (year, month, day) in [(2026, 0, 1), (2026, 13, 1), (2026, 1, 0), (2026, 1, 32), (1899, 1, 1), (10_000, 1, 1), (-5, 1, 1)] {
        let mut s = Script::new("A0001 OK done\r\n");
        assert!(matches!(Imap::resume(&mut s).lowest_uid_since(year, month, day), Err(ProtoError::Protocol(_))), "{year}-{month}-{day}");
        assert_eq!(s.sent(), "", "{year}-{month}-{day}");
    }
}

#[test]
fn a_refusal_or_an_answer_too_long_is_said_and_the_session_goes_on() {
    let mut s = Script::new("A0001 BAD what\r\n");
    assert!(matches!(Imap::resume(&mut s).lowest_uid_since(2026, 10, 4), Err(ProtoError::Rejected(_))));
    // More UIDs than a line holds: read past, refused, and the next command is answered.
    let many: String = (1..=20_000).map(|n| format!(" {n}")).collect();
    let mut s = Script::new(format!("* SEARCH{many}\r\nA0001 OK done\r\n* SEARCH 7\r\nA0002 OK done\r\n"));
    let mut imap = Imap::resume(&mut s);
    assert!(matches!(imap.lowest_uid_since(2026, 10, 4), Err(ProtoError::Rejected(_))));
    assert_eq!(imap.lowest_uid_since(2026, 10, 4), Ok(Some(7)));
}
