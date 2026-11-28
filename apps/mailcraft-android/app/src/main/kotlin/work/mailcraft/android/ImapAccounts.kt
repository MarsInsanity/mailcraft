// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
@file:Suppress("MaxLineLength")

package work.mailcraft.android

import uniffi.mailcraft_mobile.Core
import uniffi.mailcraft_mobile.CoreException
import uniffi.mailcraft_mobile.ImapOutcome
import uniffi.mailcraft_mobile.ImapSettings
import uniffi.mailcraft_mobile.MailServer
import uniffi.mailcraft_mobile.ServerSecurity
import uniffi.mailcraft_mobile.ServersFrom

/**
 * A password the owner typed: held in memory only, for as long as the form or the question is on
 * screen, then handed to the core, which checks it with the servers and keeps it in the platform's
 * credential store. It never prints itself, so that no log line, crash report or test failure can
 * carry it, and it is never put in saved state.
 */
internal class Secret(val value: String = "") {
    override fun toString(): String = if (value.isEmpty()) "Secret()" else "Secret(…)"

    override fun equals(other: Any?): Boolean = other is Secret && other.value == value

    override fun hashCode(): Int = value.hashCode()

    fun isEmpty(): Boolean = value.isEmpty()
}

/** How a connection to a mail server is encrypted: the only two ways offered. Never plain. */
internal enum class Encryption {
    Tls,
    StartTls,
    ;

    fun label(texts: Texts): String = when (this) {
        Tls -> texts.t("SSL/TLS")
        StartTls -> texts.t("STARTTLS")
    }

    fun toCore(): ServerSecurity = when (this) {
        Tls -> ServerSecurity.TLS
        StartTls -> ServerSecurity.START_TLS
    }

    companion object {
        fun of(security: ServerSecurity): Encryption = when (security) {
            ServerSecurity.TLS -> Tls
            ServerSecurity.START_TLS -> StartTls
        }
    }
}

/** A mail server as the form holds it: what the owner typed, the port as text. */
internal data class ServerFields(val host: String = "", val port: String = "", val encryption: Encryption = Encryption.Tls) {
    /** The port the core is given: 0 (the usual one of its encryption) for none or a number that isn't one. */
    fun portNumber(): UShort = port.trim().toIntOrNull()?.takeIf { it in 1..MAX_PORT }?.toUShort() ?: 0u

    fun toCore(): MailServer = MailServer(host.trim(), portNumber(), encryption.toCore())

    companion object {
        const val MAX_PORT = 65_535

        fun of(server: MailServer): ServerFields =
            ServerFields(server.host, if (server.port.toInt() == 0) "" else server.port.toString(), Encryption.of(server.security))
    }
}

/** Where the servers on the form came from. */
internal enum class Found {
    /** A provider MailCraft knows. */
    Known,

    /** What the domain publishes for mail programs. */
    Published,

    /** The usual names at the domain: the owner checks them. */
    Guessed,
}

/** The IMAP form of Add Account, as the owner fills it in. */
internal data class ImapForm(
    val email: String = "",
    val name: String = "",
    val username: String = "",
    val password: Secret = Secret(),
    val incoming: ServerFields = ServerFields(),
    val outgoing: ServerFields = ServerFields(),
    /** The provider's name, when MailCraft knows it (`Gmail`). */
    val service: String = "",
    val found: Found = Found.Guessed,
    /** What the provider asks of the owner (an app password), in the interface language. */
    val note: String = "",
    /** Found servers outside the address's own domain: the owner says yes before the password goes there. */
    val outside: List<String> = emptyList(),
    val outsideConfirmed: Boolean = false,
    val keep: KeepChoice = KeepChoice(),
    val notice: ImapNotice? = null,
) {
    fun toCore(): ImapSettings = ImapSettings(email.trim(), name.trim(), username.trim(), incoming.toCore(), outgoing.toCore())

    /** What is missing before Connect can go, or null when nothing is. */
    fun missing(): ImapNotice? = when {
        email.trim().let { '@' !in it || it.startsWith('@') || it.endsWith('@') } -> ImapNotice.NoAddress
        incoming.host.isBlank() || outgoing.host.isBlank() -> ImapNotice.NoServer
        password.isEmpty() -> ImapNotice.NoPassword
        outside.isNotEmpty() && !outsideConfirmed -> ImapNotice.Outside
        else -> null
    }
}

/** Where the IMAP part of Add Account has got to. */
internal enum class ImapStep {
    /** Only the address, and Connect. */
    Address,

    /** The servers of the address are being looked up. */
    LookingUp,

    /** The servers, the user name and the password, for the owner to check and fill in. */
    Details,

    /** The servers are being signed in to. */
    Checking,
}

/** Why the IMAP form says something, in plain words with what to do next. */
internal sealed interface ImapNotice {
    data object NoAddress : ImapNotice

    data object NoServer : ImapNotice

    data object NoPassword : ImapNotice

    data object Outside : ImapNotice

    data object PasswordRefused : ImapNotice

    data object AlreadyAdded : ImapNotice

    class Unreachable(val reason: String) : ImapNotice

    class Failed(val reason: String) : ImapNotice

    fun text(texts: Texts): String = when (this) {
        NoAddress -> texts.t("Type your whole e-mail address.")
        NoServer -> texts.t("Type the names of both mail servers.")
        NoPassword -> texts.t("Type the account's password.")
        Outside -> texts.t("Say whether your password may go to these servers first.")
        PasswordRefused -> texts.t("The server didn't accept the user name and password. Gmail, iCloud, Yahoo and some others want an app password, made in your account's security settings, not your everyday one.")
        AlreadyAdded -> texts.t("This account is on this phone already.")
        is Unreachable -> texts.t("MailCraft couldn't reach the mail server securely. Check the server's name, its port and its encryption.") + reason.takeIf { it.isNotBlank() }?.let { "\n$it" }.orEmpty()
        is Failed -> texts.t("The account couldn't be added.") + reason.takeIf { it.isNotBlank() }?.let { "\n$it" }.orEmpty()
    }
}

/** What a lookup of an address's servers came to. */
internal sealed interface LookupResult {
    /** The address is a Microsoft account's: it signs in on Microsoft's page. */
    data object Microsoft : LookupResult

    /** The servers to show, the form filled in from them. */
    class Servers(val form: ImapForm, val unasked: Boolean) : LookupResult

    class Failed(val reason: String) : LookupResult
}

/** How adding an IMAP account, or giving its password again, ended (the core's words, without its types). */
internal sealed interface ImapResult {
    class Added(val account: ULong) : ImapResult

    data object Accepted : ImapResult

    data object PasswordRefused : ImapResult

    class Unreachable(val reason: String) : ImapResult

    class AlreadyAdded(val account: ULong) : ImapResult

    class Failed(val reason: String) : ImapResult
}

/** The password asked for again, for an IMAP account whose server turned it down. */
internal data class PasswordAgain(
    val account: AccountItem,
    val password: Secret = Secret(),
    val checking: Boolean = false,
    val notice: ImapNotice? = null,
)

/** Whether [account] signs in with a password (an IMAP account) rather than on Microsoft's page. */
internal fun signsInWithPassword(account: AccountItem): Boolean = account.kind == "imap"

/** The form after a lookup for [email] found [lookup] (the core's answer), what the owner chose kept. */
internal fun formOf(email: String, keep: KeepChoice, name: String, lookup: uniffi.mailcraft_mobile.ServerLookup): ImapForm = ImapForm(
    email = email,
    name = name,
    username = lookup.settings.username.ifBlank { email },
    incoming = ServerFields.of(lookup.settings.incoming),
    outgoing = ServerFields.of(lookup.settings.outgoing),
    service = lookup.service,
    found = when (lookup.from) {
        ServersFrom.KNOWN -> Found.Known
        ServersFrom.FOUND -> Found.Published
        ServersFrom.GUESS -> Found.Guessed
    },
    note = lookup.note,
    outside = lookup.outside,
    keep = keep,
)

/** [ImapResult] of the core's outcome. */
internal fun resultOf(outcome: ImapOutcome): ImapResult = when (outcome) {
    is ImapOutcome.Added -> ImapResult.Added(outcome.account)
    is ImapOutcome.Accepted -> ImapResult.Accepted
    is ImapOutcome.PasswordRefused -> ImapResult.PasswordRefused
    is ImapOutcome.Unreachable -> ImapResult.Unreachable(outcome.reason)
    is ImapOutcome.AlreadyAdded -> ImapResult.AlreadyAdded(outcome.account)
    is ImapOutcome.Failed -> ImapResult.Failed(outcome.reason)
}

/** The IMAP calls of [AccountsApi] over the Rust core. */
internal class CoreImap(private val core: Core) {
    suspend fun lookUp(email: String, keep: KeepChoice, name: String): LookupResult =
        try {
            val lookup = core.lookUpServers(email)
            if (lookup.microsoft) LookupResult.Microsoft else LookupResult.Servers(formOf(lookup.settings.email, keep, name, lookup), lookup.unasked)
        } catch (e: CoreException) {
            LookupResult.Failed(reasonOf(e))
        }

    suspend fun add(form: ImapForm): ImapResult =
        try {
            resultOf(core.addImapAccount(form.toCore(), form.password.value, form.keep.toCore()))
        } catch (e: CoreException) {
            ImapResult.Failed(reasonOf(e))
        }

    suspend fun givePassword(account: ULong, password: Secret): ImapResult =
        try {
            resultOf(core.givePassword(account, password.value))
        } catch (e: CoreException) {
            ImapResult.Failed(reasonOf(e))
        }

    private fun reasonOf(e: CoreException): String = when (e) {
        is CoreException.BadRequest -> e.reason
        is CoreException.Failed -> e.reason
        else -> ""
    }
}
