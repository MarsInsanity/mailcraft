// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
@file:Suppress("MaxLineLength")

package work.mailcraft.android

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/**
 * The IMAP part of the account screens, over the same state as [AccountsController]: Add Account's
 * other mail account (the address, its servers looked up on Connect, the details checked with the
 * servers) and the password typed again for an account whose server turned it down. The password
 * is in [ui] only while the form or the question is on screen; the core checks it and keeps it.
 *
 * [changed] and [signedIn] are the controller's: the mailbox's accounts changed, and an account
 * can be sent and received now (a new one, or one whose password was given again).
 */
@Suppress("TooManyFunctions")
internal class ImapController(
    private val api: AccountsApi,
    private val scope: CoroutineScope,
    private val ui: MutableStateFlow<AccountsUi>,
    private val accounts: () -> List<AccountItem>,
    private val changed: suspend () -> Unit,
    private val signedIn: suspend (account: ULong, keep: KeepChoice, added: Boolean) -> Unit,
) {
    /** Which lookup or check owns the form: the answer of an earlier one is never shown. */
    private var operation = 0L
    private var job: Job? = null

    /** From the Microsoft form to the other mail account's, the address and the choices kept. */
    fun otherAccount() = ui.update { state ->
        val add = state.add
        if (add is AddAccountState.Form) state.copy(add = AddAccountState.Imap(ImapForm(email = add.email, keep = add.keep))) else state
    }

    /** Back to the Microsoft form, the address kept; not while the servers are being asked. */
    fun microsoftInstead() = ui.update { state ->
        val add = state.add
        if (add is AddAccountState.Imap && add.step.editable()) {
            state.copy(add = AddAccountState.Form(add.form.email, keep = add.form.keep))
        } else {
            state
        }
    }

    /** From the details back to the address, to look up another. */
    fun backToAddress() = ui.update { state ->
        val add = state.add
        if (add is AddAccountState.Imap && add.step == ImapStep.Details) {
            state.copy(add = AddAccountState.Imap(ImapForm(email = add.form.email, name = add.form.name, keep = add.form.keep)))
        } else {
            state
        }
    }

    /** A field of the form changed; what was said of the last try goes. */
    fun edit(change: (ImapForm) -> ImapForm) = ui.update { state ->
        val add = state.add
        if (add is AddAccountState.Imap && add.step.editable()) {
            state.copy(add = add.copy(form = bounded(change(add.form)).copy(notice = null)))
        } else {
            state
        }
    }

    /** Connect on the address: its servers are looked up (only its domain goes out). */
    fun lookUp() {
        val add = ui.value.add as? AddAccountState.Imap ?: return
        if (add.step != ImapStep.Address) return
        if (add.form.missing() == ImapNotice.NoAddress) return say(ImapNotice.NoAddress)
        val email = add.form.email.trim()
        val mine = ++operation
        ui.update { it.copy(add = add.copy(step = ImapStep.LookingUp)) }
        job = scope.launch {
            val result = api.lookUp(email, add.form.keep, add.form.name)
            ui.update { state ->
                val now = state.add as? AddAccountState.Imap
                if (mine != operation || now?.step != ImapStep.LookingUp) state else state.copy(add = afterLookup(email, now.form, result))
            }
        }
    }

    /** Connect on the details: the servers are signed in to, and the account is added when they take it. */
    fun connect() {
        val add = ui.value.add as? AddAccountState.Imap ?: return
        if (add.step != ImapStep.Details) return
        add.form.missing()?.let { return say(it) }
        val mine = ++operation
        val form = add.form
        ui.update { it.copy(add = add.copy(step = ImapStep.Checking)) }
        job = scope.launch {
            val before = accounts().map { it.id }.toSet()
            val result = api.addImap(form)
            if (result is ImapResult.Added) changed()
            ui.update { state ->
                val now = state.add as? AddAccountState.Imap
                if (mine != operation || now?.step != ImapStep.Checking) state else state.copy(add = afterCheck(now, result))
            }
            // Mail starts to come at once, as after a Microsoft sign-in (the screen has closed).
            if (result is ImapResult.Added) scope.launch { signedIn(result.account, form.keep, result.account !in before) }
        }
    }

    /** Add Account is left: a lookup or a check under way is called off, and nothing it brings is shown. */
    fun leave() {
        operation++
        job?.cancel()
        job = null
    }

    /** The core says an account's sign-in is over: an IMAP account's password is asked for again. */
    fun passwordNeeded(account: ULong) = ui.update { it.copy(passwordNeeded = it.passwordNeeded + account) }

    fun passwordAsk(account: AccountItem) = ui.update { if (it.passwordAgain != null) it else it.copy(passwordAgain = PasswordAgain(account)) }

    fun passwordTyped(text: String) = ui.update { state ->
        val asked = state.passwordAgain
        if (asked == null || asked.checking) state else state.copy(passwordAgain = asked.copy(password = Secret(text.take(MAX_PASSWORD)), notice = null))
    }

    fun passwordCancel() = ui.update { if (it.passwordAgain?.checking == true) it else it.copy(passwordAgain = null) }

    /** The password typed again goes to the core, which checks it with the servers before it keeps it. */
    fun passwordGive() {
        val asked = ui.value.passwordAgain ?: return
        if (asked.checking) return
        if (asked.password.isEmpty()) {
            ui.update { it.copy(passwordAgain = asked.copy(notice = ImapNotice.NoPassword)) }
            return
        }
        ui.update { it.copy(passwordAgain = asked.copy(checking = true, notice = null)) }
        scope.launch {
            val result = api.givePassword(asked.account.id, asked.password)
            ui.update { state ->
                val now = state.passwordAgain?.takeIf { it.account.id == asked.account.id } ?: return@update state
                when (result) {
                    ImapResult.Accepted -> state.copy(
                        passwordAgain = null,
                        passwordNeeded = state.passwordNeeded - asked.account.id,
                        statuses = state.statuses.filterKeys { it.account != asked.account.id },
                    )
                    else -> state.copy(passwordAgain = now.copy(checking = false, notice = noticeOf(result)))
                }
            }
            if (result is ImapResult.Accepted) scope.launch { signedIn(asked.account.id, KeepChoice(), false) }
        }
    }

    private fun say(notice: ImapNotice) = ui.update { state ->
        val add = state.add
        if (add is AddAccountState.Imap) state.copy(add = add.copy(form = add.form.copy(notice = notice))) else state
    }

    private companion object {
        const val MAX_EMAIL = 254
        const val MAX_NAME = 128
        const val MAX_HOST = 253
        const val MAX_PORT_DIGITS = 5
        const val MAX_PASSWORD = 1024

        fun ImapStep.editable(): Boolean = this == ImapStep.Address || this == ImapStep.Details

        /** What the owner can type, held to what the core takes. */
        fun bounded(form: ImapForm): ImapForm = form.copy(
            email = form.email.take(MAX_EMAIL),
            name = form.name.take(MAX_NAME),
            username = form.username.take(MAX_EMAIL),
            password = if (form.password.value.length > MAX_PASSWORD) Secret(form.password.value.take(MAX_PASSWORD)) else form.password,
            incoming = server(form.incoming),
            outgoing = server(form.outgoing),
        )

        fun server(s: ServerFields) = s.copy(host = s.host.take(MAX_HOST), port = s.port.filter(Char::isDigit).take(MAX_PORT_DIGITS))

        fun afterLookup(email: String, form: ImapForm, result: LookupResult): AddAccountState = when (result) {
            LookupResult.Microsoft -> AddAccountState.Form(email, Notice.IsMicrosoft, form.keep)
            is LookupResult.Servers -> AddAccountState.Imap(result.form.copy(password = form.password), ImapStep.Details)
            is LookupResult.Failed -> AddAccountState.Imap(form.copy(notice = ImapNotice.Failed(result.reason)), ImapStep.Address)
        }

        fun afterCheck(now: AddAccountState.Imap, result: ImapResult): AddAccountState = when (result) {
            is ImapResult.Added -> AddAccountState.Done(result.account)
            else -> now.copy(step = ImapStep.Details, form = now.form.copy(notice = noticeOf(result)))
        }

        fun noticeOf(result: ImapResult): ImapNotice = when (result) {
            ImapResult.PasswordRefused -> ImapNotice.PasswordRefused
            is ImapResult.Unreachable -> ImapNotice.Unreachable(result.reason)
            is ImapResult.AlreadyAdded -> ImapNotice.AlreadyAdded
            is ImapResult.Failed -> ImapNotice.Failed(result.reason)
            is ImapResult.Added, ImapResult.Accepted -> ImapNotice.Failed("")
        }
    }
}
