// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! IMAP accounts on the phone: Add Account for an address that isn't Microsoft's (its servers,
//! looked up on Connect as the desktop does, and a password or an app password), the password
//! given again when a server turns it down, and what the phone runs of them (Send/Receive in the
//! host's [`mailcraft_host::sync::SendReceive`], a message opened whole in `imap_open`).
//!
//! - **Encrypt or refuse.** A server is reached over TLS from the first byte or with STARTTLS,
//!   and nothing else ([`ServerSecurity`] has no plain way); a server that doesn't offer STARTTLS
//!   when it was asked for is an error (`mailcraft-net`), never a fall back to plain text. Only a
//!   test's build speaks plainly, to the fake servers on its own machine.
//! - **The lookup** sends only the address's domain, and only on Connect: a provider this program
//!   knows by the domain needs nothing sent at all; for any other the domain's mail exchangers and
//!   records are asked (`mailcraft_net::discover`). What comes back is for the owner to confirm,
//!   and a host outside the address's own domain is named ([`ServerLookup::outside`]) so that the
//!   app asks before the password goes there.
//! - **The password** is checked with the servers before the account is added, then lives in the
//!   session's memory and, when the owner lets sign-ins be remembered, in the platform's
//!   credential store (the app seals it with its Keystore key): never in a file, an error, a log
//!   line or `Debug` output.
//! - **Gmail** with an app password needs no OAuth client: its servers are known by the domain,
//!   and the preset says an app password is wanted. Signing in with Google on its page is not
//!   offered here: this build has no Google client of its own.

use mailcraft_host::NetworkState;
use mailcraft_host::sync::Adopted;
use mailcraft_i18n::Lang;
use mailcraft_model::provider::Discovered;
use mailcraft_model::{Account, AccountKind, Security, Server};
use serde_json::{Map, Value, json};

use crate::queue::{Queue, Shed, Weight};
use crate::{Core, CoreError};

/// The longest address, host, user name, name and password taken.
const LONGEST_ADDRESS: usize = 254;
const LONGEST_HOST: usize = 253;
const LONGEST_NAME: usize = 128;
const LONGEST_PASSWORD: usize = 1024;

/// How a connection to a mail server is encrypted: TLS from the first byte, or a plain start
/// upgraded with STARTTLS (which the server must offer: a missing offer is an error).
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ServerSecurity {
    Tls,
    StartTls,
}

/// A mail server: its host name, its port (0 for the usual one of its security), and how the
/// connection is encrypted.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct MailServer {
    pub host: String,
    pub port: u16,
    pub security: ServerSecurity,
}

/// What an IMAP account is set up with: Add Account's fields.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ImapSettings {
    pub email: String,
    /// The owner's name, as the mail they send shows it; empty for none.
    pub name: String,
    /// What the servers know the owner by; empty for the address.
    pub username: String,
    /// Where mail comes from (IMAP).
    pub incoming: MailServer,
    /// Where mail goes out (SMTP).
    pub outgoing: MailServer,
}

/// Where the servers of a lookup came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ServersFrom {
    /// A provider this program knows (by the domain, or by its mail exchangers).
    Known,
    /// What the domain publishes: its SRV records, its settings document, or the ISP database.
    Found,
    /// The usual names at the domain, for the owner to check.
    Guess,
}

/// What Connect found for an address: the servers to show the owner, to confirm or correct.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ServerLookup {
    /// The address is a Microsoft account's: it signs in on Microsoft's page
    /// (`sign_in_microsoft`), not with a password typed here.
    pub microsoft: bool,
    /// The provider's name when it is one this program knows (`Gmail`); empty otherwise.
    pub service: String,
    /// The servers, the user name and the address, ready for [`Core::add_imap_account`].
    pub settings: ImapSettings,
    pub from: ServersFrom,
    /// Found hosts that lie outside the address's own domain: the owner is asked before the
    /// password goes to them.
    pub outside: Vec<String>,
    /// What the provider asks of the owner (an app password, not the everyday one), in the
    /// interface language; empty for nothing.
    pub note: String,
    /// The domain's records couldn't be asked (no network, Work Offline, no answer): the servers
    /// are the usual names, for the owner to check.
    pub unasked: bool,
}

/// How adding an IMAP account, or giving its password again, ended.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ImapOutcome {
    /// The account is on the phone: its first Send/Receive is the app's to start.
    Added { account: u64 },
    /// The password was taken: the account is sent and received again.
    Accepted,
    /// The servers turned the user name and password down (Gmail and others want an app password).
    PasswordRefused,
    /// A server couldn't be reached, or no secure connection could be made to it: `reason` says
    /// which and why, in the interface language.
    Unreachable { reason: String },
    /// That account is on the phone already.
    AlreadyAdded { account: u64 },
    /// Anything else; `reason` is for the owner.
    Failed { reason: String },
}

/// What a check of the servers came to, from its thread.
enum Checked {
    Ok,
    Refused,
    Unreachable(String),
    Failed(String),
}

impl Shed for Checked {
    fn weight(&self) -> Weight {
        Weight::Actionable
    }
}

/// What a lookup of the domain came to, from its thread.
struct Looked(Option<Discovered>);

impl Shed for Looked {
    fn weight(&self) -> Weight {
        Weight::Actionable
    }
}

/// Marks a sentence for the catalogue (`cargo xtask i18n` gathers what is passed to it).
fn words(text: &'static str) -> &'static str {
    text
}

/// Whether `host` is a host name and nothing more: no path, user, space or line end can ride in it.
fn host_name(host: &str) -> Option<String> {
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    let fits = !host.is_empty() && host.len() <= LONGEST_HOST && host.chars().all(|c| c.is_ascii_alphanumeric() || ".-:[]".contains(c));
    fits.then_some(host)
}

/// A line of text the owner typed, without the characters that end a line or a protocol word,
/// cut to `most` characters.
fn one_line(text: &str, most: usize) -> String {
    text.trim().chars().filter(|c| !c.is_control()).take(most).collect()
}

/// The address and its domain, when `email` is one.
fn address(email: &str) -> Option<(String, String)> {
    let email = one_line(email, LONGEST_ADDRESS);
    let (user, domain) = email.rsplit_once('@')?;
    (!user.is_empty() && mailcraft_model::provider::is_domain(domain)).then(|| (email.clone(), domain.to_ascii_lowercase()))
}

/// The usual port of an IMAP or SMTP server encrypted so.
fn usual_port(incoming: bool, security: ServerSecurity) -> u16 {
    match (incoming, security) {
        (true, ServerSecurity::Tls) => 993,
        (true, ServerSecurity::StartTls) => 143,
        (false, ServerSecurity::Tls) => 465,
        (false, ServerSecurity::StartTls) => 587,
    }
}

/// How the model says `security` to `host`. Only a test's build speaks plainly, and only to its
/// own machine (the fake servers): nothing else is ever unencrypted.
fn security_to(host: &str, security: ServerSecurity) -> Security {
    #[cfg(test)]
    if host == "127.0.0.1" {
        return Security::None;
    }
    let _ = host;
    match security {
        ServerSecurity::Tls => Security::Tls,
        ServerSecurity::StartTls => Security::StartTls,
    }
}

/// A server as the model has it, checked: a host name, a port (the usual one for 0).
fn server_of(s: &MailServer, incoming: bool) -> Option<Server> {
    let host = host_name(&s.host)?;
    let port = if s.port == 0 { usual_port(incoming, s.security) } else { s.port };
    Some(Server { security: security_to(&host, s.security), host, port })
}

/// A server of `account.preset`'s answer, as the app shows it: only an encrypted one.
fn server_from(v: &Value, incoming: bool) -> MailServer {
    let security = match v.get("security").and_then(Value::as_str) {
        Some("starttls") => ServerSecurity::StartTls,
        _ => ServerSecurity::Tls,
    };
    let port = v.get("port").and_then(Value::as_u64).and_then(|p| u16::try_from(p).ok()).filter(|p| *p != 0);
    MailServer {
        host: v.get("host").and_then(Value::as_str).and_then(host_name).unwrap_or_default(),
        port: port.unwrap_or_else(|| usual_port(incoming, security)),
        security,
    }
}

/// The account `settings` describe, checked, as `mailcraft-net` checks it with its servers (no
/// id yet), and the parameters of `account.add` that make it.
fn account_of(lang: Lang, settings: &ImapSettings) -> Result<(Account, Value), String> {
    let Some((email, _)) = address(&settings.email) else { return Err(lang.t(words("Type your whole e-mail address.")).to_string()) };
    let (Some(incoming), Some(outgoing)) = (server_of(&settings.incoming, true), server_of(&settings.outgoing, false)) else {
        return Err(lang.t(words("A server's name is a host name, such as imap.example.org.")).to_string());
    };
    let username = one_line(&settings.username, LONGEST_ADDRESS);
    let name = one_line(&settings.name, LONGEST_NAME);
    let server = |s: &Server| json!({"host": s.host, "port": s.port, "security": s.security.code()});
    let params = json!({
        "email": email, "displayName": name, "username": username, "kind": "imap", "auth": "password",
        "incoming": server(&incoming), "outgoing": server(&outgoing),
    });
    let account = Account {
        email,
        display_name: name,
        kind: AccountKind::Imap,
        username,
        incoming: Some(incoming),
        outgoing: Some(outgoing),
        ..Default::default()
    };
    Ok((account, params))
}

/// A password as it is taken: not empty, no NUL (no IMAP string carries one), not past the longest.
fn password_ok(lang: Lang, password: &str) -> Result<(), String> {
    if password.is_empty() {
        return Err(lang.t(words("Type the account's password.")).to_string());
    }
    if password.contains('\0') || password.len() > LONGEST_PASSWORD {
        return Err(lang.t(words("That password can't be used.")).to_string());
    }
    Ok(())
}

/// The account of the mailbox with `account`'s address that the phone runs as IMAP, if one is.
fn same_account(session: &mailcraft_engine::Session, account: &Account) -> Option<u64> {
    session
        .mailbox
        .accounts
        .iter()
        .find(|a| a.kind == AccountKind::Imap && !a.is_shared() && a.email.trim().eq_ignore_ascii_case(account.email.trim()))
        .map(|a| a.id)
}

/// Check `account`'s servers with `password` on this thread: both signed in to, over TLS.
fn check(lang: Lang, account: &Account, password: &str) -> Checked {
    #[cfg(not(target_arch = "wasm32"))]
    match mailcraft_net::test_account(account, password) {
        Ok(()) => Checked::Ok,
        Err(e) if e.is_refused_sign_in() => Checked::Refused,
        Err(e @ (mailcraft_net::NetError::Connect { .. } | mailcraft_net::NetError::Tls { .. } | mailcraft_net::NetError::Certificate(_))) => {
            Checked::Unreachable(e.said().in_lang(lang))
        }
        Err(e) => Checked::Failed(e.said().in_lang(lang)),
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (account, password);
        Checked::Failed(lang.t(words("This build can't connect to mail servers.")).to_string())
    }
}

/// What the domain's records say of its servers (only the domain goes out). A test's build asks
/// nobody.
fn discover(domain: &str) -> Option<Discovered> {
    #[cfg(any(test, target_arch = "wasm32"))]
    {
        let _ = domain;
        None
    }
    #[cfg(not(any(test, target_arch = "wasm32")))]
    match mailcraft_net::discover(domain) {
        Ok(found) => Some(found),
        Err(e) => {
            log::info!("accounts: the domain's mail servers couldn't be looked up: {e}");
            None
        }
    }
}

/// `account.preset`'s parameters for `email`, with what was found of its domain.
fn preset_params(email: &str, found: Option<&Discovered>) -> Value {
    let mut m = Map::new();
    m.insert("email".into(), json!(email));
    if let Some(found) = found {
        m.insert("mx".into(), json!(found.exchangers.iter().take(20).map(|h| one_line(h, LONGEST_HOST)).collect::<Vec<_>>()));
        let server = |s: &mailcraft_model::provider::FoundServer| json!({"host": one_line(&s.server.host, LONGEST_HOST), "port": s.server.port, "security": s.server.security.code(), "via": s.via.code()});
        let mut records = Map::new();
        if let Some(incoming) = &found.incoming {
            records.insert("incoming".into(), server(incoming));
        }
        if let Some(outgoing) = &found.outgoing {
            records.insert("outgoing".into(), server(outgoing));
        }
        if !records.is_empty() {
            records.insert("username".into(), json!(one_line(&found.username, LONGEST_ADDRESS)));
            m.insert("found".into(), Value::Object(records));
        }
    }
    Value::Object(m)
}

/// `account.preset`'s answer for `email`, as the app shows it.
fn lookup_of(lang: Lang, email: &str, v: &Value, unasked: bool) -> ServerLookup {
    let text = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default();
    let (incoming, outgoing) = (v.get("incoming").cloned().unwrap_or(Value::Null), v.get("outgoing").cloned().unwrap_or(Value::Null));
    let known = v.get("known").and_then(Value::as_bool).unwrap_or(false);
    let from = match text("via") {
        _ if known => ServersFrom::Known,
        "srv" | "autoconfig" | "ispdb" => ServersFrom::Found,
        _ => ServersFrom::Guess,
    };
    let outside: Vec<String> = [&incoming, &outgoing]
        .iter()
        .filter(|s| s.get("outside").and_then(Value::as_bool).unwrap_or(false))
        .filter_map(|s| s.get("host").and_then(Value::as_str).and_then(host_name))
        .collect();
    let note = text("note");
    ServerLookup {
        microsoft: text("auth") == "oauth2" && text("provider") == "microsoft",
        service: one_line(text("service"), LONGEST_NAME),
        settings: ImapSettings {
            email: email.to_string(),
            name: String::new(),
            username: one_line(text("username"), LONGEST_ADDRESS),
            incoming: server_from(&incoming, true),
            outgoing: server_from(&outgoing, false),
        },
        from,
        outside,
        note: if note.is_empty() { String::new() } else { lang.t(note).to_string() },
        unasked: unasked && !known,
    }
}

impl Core {
    /// Run `job` on a thread of its own and give its answer (`None` when it stopped unexpectedly).
    async fn blocking<T: Shed + Send + 'static>(&self, name: &str, job: impl FnOnce() -> T + Send + 'static) -> Option<T> {
        let reply = Queue::<T>::new();
        let job_reply = reply.clone();
        let spawned = std::thread::Builder::new().name(name.to_string()).spawn(move || {
            if let Ok(answer) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)) {
                job_reply.push(answer);
            } else {
                job_reply.close();
            }
        });
        if spawned.is_err() {
            return None;
        }
        reply.next().await
    }

    /// Whether the phone has a network and Work Offline is off.
    async fn online(&self) -> Result<bool, CoreError> {
        let no_network = matches!(self.sync.host.platform().network(), NetworkState::Offline);
        let offline = self.call(|s| Ok(s.prefs.offline)).await?;
        Ok(!no_network && !offline)
    }
}

#[uniffi::export]
impl Core {
    /// Look up the servers of `email` for Add Account, on the owner's Connect. A provider this
    /// program knows by the domain is answered at once, sending nothing; for any other domain its
    /// mail exchangers and records are asked (only the domain goes out). Says when the address is
    /// a Microsoft account's (it signs in on Microsoft's page instead). Changes nothing.
    pub async fn look_up_servers(&self, email: String) -> Result<ServerLookup, CoreError> {
        let lang = self.lang();
        let Some((email, domain)) = address(&email) else {
            return Err(CoreError::BadRequest { reason: lang.t(words("Type your whole e-mail address.")).to_string() });
        };
        let params = preset_params(&email, None);
        let first = self.call(move |s| s.run("account.preset", &params).map_err(CoreError::from)).await?;
        if first.get("known").and_then(Value::as_bool).unwrap_or(false) {
            return Ok(lookup_of(lang, &email, &first, false));
        }
        if !self.online().await? {
            return Ok(lookup_of(lang, &email, &first, true));
        }
        let looked = self.blocking("mailcraft-lookup", move || Looked(discover(&domain))).await;
        let Some(Looked(Some(found))) = looked else { return Ok(lookup_of(lang, &email, &first, true)) };
        let params = preset_params(&email, Some(&found));
        let answer = self.call(move |s| s.run("account.preset", &params).map_err(CoreError::from)).await?;
        Ok(lookup_of(lang, &email, &answer, false))
    }

    /// Add an IMAP account: its servers are signed in to with `password` (TLS or STARTTLS only)
    /// before anything is kept, then the account is in the mailbox with what the owner chose the
    /// phone keeps of its mail (`download`), and its password is with Send/Receive for the session
    /// and in the platform's credential store when the owner lets sign-ins be remembered. Nothing
    /// is kept when the servers refuse, can't be reached, or the call is dropped before the
    /// account is in.
    pub async fn add_imap_account(
        &self,
        settings: ImapSettings,
        password: String,
        download: crate::limits::DownloadSettings,
    ) -> Result<ImapOutcome, CoreError> {
        let lang = self.lang();
        let (account, params) = match account_of(lang, &settings) {
            Ok(made) => made,
            Err(reason) => return Ok(ImapOutcome::Failed { reason }),
        };
        if let Err(reason) = password_ok(lang, &password) {
            return Ok(ImapOutcome::Failed { reason });
        }
        let probe = account.clone();
        if let Some(account) = self.call(move |s| Ok(same_account(s, &probe))).await? {
            return Ok(ImapOutcome::AlreadyAdded { account });
        }
        if !self.online().await? {
            return Ok(ImapOutcome::Unreachable { reason: lang.t(words("There is no network connection.")).to_string() });
        }
        let (checking, secret) = (account.clone(), password.clone());
        match self.blocking("mailcraft-account-check", move || check(lang, &checking, &secret)).await {
            Some(Checked::Ok) => {}
            Some(Checked::Refused) => return Ok(ImapOutcome::PasswordRefused),
            Some(Checked::Unreachable(reason)) => return Ok(ImapOutcome::Unreachable { reason }),
            Some(Checked::Failed(reason)) => return Ok(ImapOutcome::Failed { reason }),
            None => return Ok(ImapOutcome::Failed { reason: lang.t(words("The account couldn't be checked. Try again.")).to_string() }),
        }
        // One job on the session's thread: the account is added, it keeps what the owner chose,
        // and Send/Receive takes its password, or none of it.
        let sync = self.sync.clone();
        let added = self
            .call(move |s| {
                if let Some(id) = same_account(s, &account) {
                    return Ok(ImapOutcome::AlreadyAdded { account: id });
                }
                let limits_before = s.mailbox.device_limits;
                let made = s.run("account.add", &params).map_err(CoreError::from)?;
                let id = made.get("id").and_then(Value::as_u64).ok_or(CoreError::Internal)?;
                let undo = |s: &mut mailcraft_engine::Session| {
                    if s.run("account.remove", &json!({"id": id})).is_err() {
                        log::warn!("accounts: an IMAP account that couldn't be set up couldn't be removed again");
                    }
                    if s.mailbox.device_limits != limits_before {
                        s.mailbox.device_limits = limits_before;
                        s.mailbox_changed();
                    }
                };
                // The phone keeps what the owner chose of a new account's mail (MB3.16).
                if let Err(e) = crate::limits::apply_to(s, id, download) {
                    undo(s);
                    return Err(CoreError::from(e));
                }
                if sync.adopt_password(s, id, &password) != Adopted::Kept {
                    undo(s);
                    return Ok(ImapOutcome::Failed { reason: s.interface_language.t(words("The account can't be signed in now.")).to_string() });
                }
                Ok(ImapOutcome::Added { account: id })
            })
            .await;
        match added {
            Ok(outcome) => Ok(outcome),
            Err(CoreError::Cancelled) => Err(CoreError::Cancelled),
            Err(CoreError::Failed { reason } | CoreError::BadRequest { reason }) => Ok(ImapOutcome::Failed { reason }),
            Err(_) => Ok(ImapOutcome::Failed { reason: lang.t(words("The account couldn't be added.")).to_string() }),
        }
    }

    /// Give IMAP account `account`'s password again (its server turned the one it had down, or it
    /// was never remembered): it is checked with the servers first, then Send/Receive has it for
    /// the session and the credential store keeps it when the owner lets it. Run `sync_now` after.
    pub async fn give_password(&self, account: u64, password: String) -> Result<ImapOutcome, CoreError> {
        let lang = self.lang();
        if let Err(reason) = password_ok(lang, &password) {
            return Ok(ImapOutcome::Failed { reason });
        }
        let found = self
            .call(move |s| Ok(s.mailbox.account(account).filter(|a| a.kind == AccountKind::Imap && a.oauth.is_none() && !a.is_shared()).cloned()))
            .await?;
        let Some(record) = found else {
            return Err(CoreError::BadRequest { reason: "there is no such account".to_string() });
        };
        if !self.online().await? {
            return Ok(ImapOutcome::Unreachable { reason: lang.t(words("There is no network connection.")).to_string() });
        }
        let secret = password.clone();
        match self.blocking("mailcraft-account-check", move || check(lang, &record, &secret)).await {
            Some(Checked::Ok) => {}
            Some(Checked::Refused) => return Ok(ImapOutcome::PasswordRefused),
            Some(Checked::Unreachable(reason)) => return Ok(ImapOutcome::Unreachable { reason }),
            Some(Checked::Failed(reason)) => return Ok(ImapOutcome::Failed { reason }),
            None => return Ok(ImapOutcome::Failed { reason: lang.t(words("The account couldn't be checked. Try again.")).to_string() }),
        }
        let sync = self.sync.clone();
        self.call(move |s| {
            Ok(match sync.adopt_password(s, account, &password) {
                Adopted::Kept => ImapOutcome::Accepted,
                _ => ImapOutcome::Failed { reason: s.interface_language.t(words("The account can't be signed in now.")).to_string() },
            })
        })
        .await
    }

    /// Whether the phone keeps a password for IMAP account `account` (for this session, or in the
    /// credential store): when not, its Send/Receive asks for one. Nothing is read out.
    pub async fn has_password(&self, account: u64) -> Result<bool, CoreError> {
        let sync = self.sync.clone();
        self.call(move |s| Ok(sync.has_password(s, account))).await
    }
}

impl crate::sync::SyncHost {
    /// Whether Send/Receive has a password for IMAP account `account`.
    pub(crate) fn has_password(&self, session: &mailcraft_engine::Session, account: u64) -> bool {
        let inner = self.lock();
        let secrets = self.host.platform().secrets();
        let ctx = self.context(session, secrets.as_deref());
        inner.sr.password_for(session, &ctx, account).is_some()
    }
}
