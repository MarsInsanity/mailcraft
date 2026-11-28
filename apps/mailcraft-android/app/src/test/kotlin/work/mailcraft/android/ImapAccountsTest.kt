// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
@file:Suppress("MaxLineLength")

package work.mailcraft.android

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The servers a lookup finds for the tests' address (invented: example.org). */
private val found = ImapForm(
    email = "ada@example.org",
    username = "ada@example.org",
    incoming = ServerFields("imap.example.org", "993", Encryption.Tls),
    outgoing = ServerFields("smtp.example.org", "587", Encryption.StartTls),
    found = Found.Published,
)

/** An [AccountsApi] whose IMAP calls answer as the test says; nothing reaches a server. */
private class FakeImapApi : AccountsApi {
    var lookup: LookupResult = LookupResult.Servers(found, unasked = false)
    var added: ImapResult = ImapResult.Added(9u)
    var given: ImapResult = ImapResult.Accepted
    val lookedUp = mutableListOf<String>()
    val forms = mutableListOf<ImapForm>()
    val passwords = mutableListOf<Pair<ULong, Secret>>()
    var gate: CompletableDeferred<Unit>? = null

    override suspend fun signIn(email: String, keep: KeepChoice): SignInResult = SignInResult.Cancelled

    override suspend fun grant(account: ULong, permission: PermissionKind): GrantResult = GrantResult.Cancelled

    override suspend fun status(account: ULong, permission: PermissionKind): PermissionStatus = PermissionStatus.Unknown

    override suspend fun remove(account: ULong): Boolean = true

    override fun approvalLink(email: String): String? = null

    override fun cancel() = Unit

    override suspend fun lookUp(email: String, keep: KeepChoice, name: String): LookupResult {
        lookedUp.add(email)
        gate?.await()
        return when (val l = lookup) {
            is LookupResult.Servers -> LookupResult.Servers(l.form.copy(keep = keep, name = name), l.unasked)
            else -> l
        }
    }

    override suspend fun addImap(form: ImapForm): ImapResult {
        forms.add(form)
        gate?.await()
        return added
    }

    override suspend fun givePassword(account: ULong, password: Secret): ImapResult {
        passwords.add(account to password)
        gate?.await()
        return given
    }
}

private val bo = AccountItem(4u, "Bo Example", "bo@example.org", emptyList(), kind = "imap")

private class ImapRig(val api: FakeImapApi = FakeImapApi()) {
    var accounts = listOf(bo)
    var changes = 0
    val first = mutableListOf<Triple<ULong, KeepChoice, Boolean>>()
    val controller = AccountsController(
        api = api,
        scope = CoroutineScope(Dispatchers.Unconfined),
        texts = EnglishTexts,
        accounts = { accounts },
        changed = { changes++ },
        copy = {},
        signedIn = { account, keep, added -> first.add(Triple(account, keep, added)) },
    )
    val ui get() = controller.ui.value
    val actions = controller.actions()
    val imap get() = ui.add as AddAccountState.Imap

    /** The form, the address typed, its servers looked up. */
    fun details(): ImapRig {
        actions.onEmail("ada@example.org")
        actions.onOtherAccount()
        actions.onLookUp()
        return this
    }
}

class ImapAccountsTest {
    @Test
    fun theOtherAccountKeepsTheAddressAndTheChoicesAndGoesBackToMicrosoft() {
        val rig = ImapRig()
        rig.actions.onEmail("ada@example.org")
        rig.actions.onKeepSpan(KeepSpan.Months3)
        rig.actions.onOtherAccount()
        assertEquals(ImapStep.Address, rig.imap.step)
        assertEquals("ada@example.org", rig.imap.form.email)
        assertEquals(KeepSpan.Months3, rig.imap.form.keep.span)
        rig.actions.onMicrosoftInstead()
        val form = rig.ui.add as AddAccountState.Form
        assertEquals("ada@example.org", form.email)
        assertEquals(KeepSpan.Months3, form.keep.span)
    }

    @Test
    fun connectLooksUpTheServersAndFillsInTheDetails() {
        val rig = ImapRig().details()
        assertEquals(listOf("ada@example.org"), rig.api.lookedUp)
        assertEquals(ImapStep.Details, rig.imap.step)
        assertEquals("imap.example.org", rig.imap.form.incoming.host)
        assertEquals(Encryption.StartTls, rig.imap.form.outgoing.encryption)
        assertEquals(Found.Published, rig.imap.form.found)
    }

    @Test
    fun anAddressThatIsNoAddressIsNotLookedUp() {
        val rig = ImapRig()
        rig.actions.onOtherAccount()
        rig.actions.onImap { it.copy(email = "ada") }
        rig.actions.onLookUp()
        assertTrue(rig.api.lookedUp.isEmpty())
        assertEquals(ImapNotice.NoAddress, rig.imap.form.notice)
        // Typing takes the notice away.
        rig.actions.onImap { it.copy(email = "ada@example.org") }
        assertNull(rig.imap.form.notice)
    }

    @Test
    fun aMicrosoftAddressGoesToMicrosoftsSignIn() {
        val rig = ImapRig()
        rig.api.lookup = LookupResult.Microsoft
        rig.details()
        val form = rig.ui.add as AddAccountState.Form
        assertEquals(Notice.IsMicrosoft, form.notice)
        assertEquals("ada@example.org", form.email)
    }

    @Test
    fun theAccountIsAddedOnceTheServersTakeThePasswordAndItsMailComesAtOnce() {
        val rig = ImapRig().details()
        rig.actions.onImap { it.copy(password = Secret("app-password-1"), name = "Ada Example") }
        rig.actions.onConnectImap()
        assertEquals(1, rig.api.forms.size)
        assertEquals("app-password-1", rig.api.forms[0].password.value)
        assertEquals(AddAccountState.Done(9u), rig.ui.add)
        assertEquals(1, rig.changes)
        assertEquals(listOf(Triple(9uL, KeepChoice(), true)), rig.first)
    }

    @Test
    fun nothingGoesWithoutAPasswordOrTheOwnersYesToServersElsewhere() {
        val rig = ImapRig()
        rig.api.lookup = LookupResult.Servers(found.copy(outside = listOf("mail.hoster.example")), unasked = false)
        rig.details()
        rig.actions.onConnectImap()
        assertEquals(ImapNotice.NoPassword, rig.imap.form.notice)
        rig.actions.onImap { it.copy(password = Secret("app-password-1")) }
        rig.actions.onConnectImap()
        assertEquals(ImapNotice.Outside, rig.imap.form.notice)
        assertTrue(rig.api.forms.isEmpty())
        rig.actions.onImap { it.copy(outsideConfirmed = true) }
        rig.actions.onConnectImap()
        assertEquals(1, rig.api.forms.size)
    }

    @Test
    fun aRefusedPasswordStaysOnTheDetailsAndSaysWhatToDo() {
        val rig = ImapRig()
        rig.api.added = ImapResult.PasswordRefused
        rig.details()
        rig.actions.onImap { it.copy(password = Secret("everyday-password")) }
        rig.actions.onConnectImap()
        assertEquals(ImapStep.Details, rig.imap.step)
        assertEquals(ImapNotice.PasswordRefused, rig.imap.form.notice)
        assertTrue(rig.imap.form.notice?.text(EnglishTexts).orEmpty().contains("app password"))
        assertEquals(0, rig.changes)
        assertTrue(rig.first.isEmpty())
    }

    @Test
    fun leavingWhileTheServersAreAskedShowsNothingOfTheAnswer() {
        val rig = ImapRig().details()
        rig.actions.onImap { it.copy(password = Secret("app-password-1")) }
        val gate = CompletableDeferred<Unit>()
        rig.api.gate = gate
        rig.actions.onConnectImap()
        assertEquals(ImapStep.Checking, rig.imap.step)
        rig.actions.onLeaveAdd()
        gate.complete(Unit)
        assertEquals(AddAccountState.Form(), rig.ui.add)
        assertTrue(rig.first.isEmpty())
    }

    @Test
    fun whatIsTypedIsHeldToWhatTheCoreTakes() {
        val rig = ImapRig().details()
        rig.actions.onImap { it.copy(name = "n".repeat(500), incoming = it.incoming.copy(port = "99a3x9999", host = "h".repeat(400))) }
        assertEquals(128, rig.imap.form.name.length)
        assertEquals("99399", rig.imap.form.incoming.port)
        assertEquals(253, rig.imap.form.incoming.host.length)
        // A port that isn't one is the usual one's 0 for the core.
        assertEquals(0u.toUShort(), ServerFields(port = "99399").portNumber())
        assertEquals(993u.toUShort(), ServerFields(port = "993").portNumber())
    }

    @Test
    fun aSignInOverForAnImapAccountAsksForItsPasswordAndNotMicrosoftsPage() {
        val rig = ImapRig()
        rig.controller.signInNeeded(bo.id)
        assertEquals(setOf(bo.id), rig.ui.passwordNeeded)
        assertTrue(rig.ui.statuses.isEmpty())
        rig.actions.onPasswordAsk(bo)
        rig.actions.onPasswordGive()
        assertEquals(ImapNotice.NoPassword, rig.ui.passwordAgain?.notice)
        rig.actions.onPasswordTyped("a-new-one")
        rig.actions.onPasswordGive()
        assertEquals(listOf(bo.id to Secret("a-new-one")), rig.api.passwords)
        assertNull(rig.ui.passwordAgain)
        assertTrue(rig.ui.passwordNeeded.isEmpty())
        assertEquals(listOf(Triple(bo.id, KeepChoice(), false)), rig.first)
    }

    @Test
    fun aPasswordTypedAgainThatIsRefusedStaysAskedFor() {
        val rig = ImapRig()
        rig.api.given = ImapResult.PasswordRefused
        rig.controller.signInNeeded(bo.id)
        rig.actions.onPasswordAsk(bo)
        rig.actions.onPasswordTyped("wrong")
        rig.actions.onPasswordGive()
        assertEquals(ImapNotice.PasswordRefused, rig.ui.passwordAgain?.notice)
        assertFalse(rig.ui.passwordAgain?.checking ?: true)
        rig.actions.onPasswordCancel()
        assertNull(rig.ui.passwordAgain)
        assertEquals(setOf(bo.id), rig.ui.passwordNeeded)
    }

    @Test
    fun aPasswordNeverPrintsItself() {
        val secret = Secret("app-password-1")
        val form = found.copy(password = secret)
        assertFalse(secret.toString().contains("app-password-1"))
        assertFalse(form.toString().contains("app-password-1"))
        assertFalse(PasswordAgain(bo, secret).toString().contains("app-password-1"))
    }
}
