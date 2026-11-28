// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
@file:Suppress("MaxLineLength")

package work.mailcraft.android

import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.cancel
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotSame
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.mailcraft_mobile.ComposeStart

/**
 * The message being written outlives its window: the draft it is kept as is recorded for the window's saved
 * state, it opens again from that draft after Android ended the app, and the save asked for when the window is
 * left reaches the core even when the window goes for good. A stand-in for the core; nothing is sent anywhere.
 */
class ComposeKeepTest {
    private val source = FakeCompose(composeView(text = "Hello"))

    /** The window's scope, cancelled when the window goes; the application's, which outlives it. */
    private val window = CoroutineScope(Job() + Dispatchers.Unconfined)
    private val lasting = CoroutineScope(Dispatchers.Unconfined)

    /** What the window recorded, latest last. */
    private val recorded = ArrayList<KeptCompose?>()

    // Unconfined: the stand-in never suspends unless a gate holds it, so each step runs to its end where it is made.
    private val host = ComposeHost({ source }, EnglishTexts, window, lasting, Dispatchers.Unconfined) { recorded.add(it) }

    private fun ComposeHost.type(text: String) = actions().onBody(TextFieldValue(text, TextRange(text.length)))

    @Test
    fun theFirstChangeIsKeptAtOnceSoTheWindowHasItsDraftToRecord() = inOwnSnapshot {
        host.newMessage()
        assertNull(recorded.last())
        assertTrue("nothing changed, nothing saved", source.calls.none { it == "save" })
        host.type("Hello!")
        assertEquals(listOf("start New", "edit 5-5:!", "save", "saved"), source.calls)
        assertEquals(KeptCompose(40uL, own = true), recorded.last())
        // Later changes wait for the autosave as before.
        host.type("Hello!!")
        assertEquals(1, source.calls.count { it == "save" })
        assertEquals(KeptCompose(40uL, own = true), recorded.last())
    }

    @Test
    fun aDraftOpenedFromDraftsIsRecordedAsItIsFromTheStart() = inOwnSnapshot {
        host.begin(ComposeStart.Draft(7uL))
        assertEquals(KeptCompose(7uL, own = false), recorded.last())
        host.type("Hello!")
        assertTrue("its draft is known, so no save is needed for it", source.calls.none { it == "save" })
        // Saved by the autosave or on leaving: still the owner's draft, which Don't Save leaves in Drafts.
        source.draftId = 7uL
        host.actions().onSave()
        assertEquals(KeptCompose(7uL, own = false), recorded.last())
    }

    @Test
    fun aMessageThatEndsIsSaidOnceAndItsRecordGoes() = inOwnSnapshot {
        host.newMessage()
        host.type("Hello!")
        assertEquals(KeptCompose(40uL, own = true), recorded.last())
        host.actions().onClose()
        assertEquals("Draft saved.", host.snack)
        assertNull(recorded.last())
        assertSame(ComposerActions.None, host.actions())
        // Another can be started.
        host.newMessage()
        assertEquals(2, source.calls.count { it == "start New" })
    }

    @Test
    fun theSaveAskedWhenTheWindowIsLeftCompletesWhenTheWindowGoesForGood() = inOwnSnapshot {
        host.newMessage()
        host.type("Hello!")
        val gate = CompletableDeferred<Unit>()
        source.saveGate = gate
        host.type("Hello!!")
        // The window is left (ON_STOP): the save is on its way to the core, behind what was typed.
        host.actions().onSave()
        assertEquals("save", source.calls.last())
        // The window goes for good a moment later: its scope ends and its model lets go of the message.
        window.cancel()
        host.release()
        assertSame(ComposerActions.None, host.actions())
        gate.complete(Unit)
        assertEquals(listOf("edit 6-6:!", "save", "saved", "close discard=false"), source.calls.takeLast(4))
    }

    @Test
    fun whatWasTypedJustBeforeTheWindowWentReachesTheCoreAndIsKept() = inOwnSnapshot {
        host.newMessage()
        val gate = CompletableDeferred<Unit>()
        source.saveGate = gate
        // The first change's save is held; more is typed behind it, then the window goes.
        host.type("Hello!")
        host.type("Hello!!")
        host.release()
        gate.complete(Unit)
        assertEquals(listOf("start New", "edit 5-5:!", "save", "saved", "edit 6-6:!", "close discard=false"), source.calls)
        assertEquals("Hello!!", source.view.text)
    }

    @Test
    fun aMessageStillOpeningWhenTheWindowGoesIsClosedAsItWas() = inOwnSnapshot {
        val gate = CompletableDeferred<Unit>()
        source.startGate = gate
        host.restore(KeptCompose(40uL, own = true))
        host.release()
        gate.complete(Unit)
        // A draft continued is closed as it is: Don't Save would take the app's own out of Drafts.
        assertEquals(listOf("start Kept", "close discard=false"), source.calls)
    }

    @Test
    fun aMessageOpensAgainFromTheDraftTheAppKept() = inOwnSnapshot {
        host.restore(KeptCompose(40uL, own = true))
        assertEquals(listOf("start Kept"), source.calls)
        assertEquals(KeptCompose(40uL, own = true), recorded.last())
        assertNotSame(ComposerActions.None, host.actions())
        host.type("Hello!")
        assertEquals("edit 5-5:!", source.calls.last())
        assertNull("nothing is said", host.snack)
    }

    @Test
    fun aDraftTheOwnerOpenedOpensAgainAsTheirs() = inOwnSnapshot {
        host.restore(KeptCompose(9uL, own = false))
        assertEquals(listOf("start Draft"), source.calls)
        assertEquals(KeptCompose(9uL, own = false), recorded.last())
    }

    @Test
    fun aDraftGoneMeanwhileOpensNothingAndNothingIsSaid() = inOwnSnapshot {
        source.startAnswer = ComposeResult.Failed("that message isn't a draft")
        host.restore(KeptCompose(40uL, own = true))
        assertSame(ComposerActions.None, host.actions())
        assertNull(host.snack)
        assertNull(host.blocked)
        assertNull(recorded.last())
        source.startAnswer = null
        host.newMessage()
        assertEquals("start New", source.calls.last())
    }

    @Test
    fun aRestoreWaitsForAMessageAlreadyOpen() = inOwnSnapshot {
        host.newMessage()
        host.restore(KeptCompose(40uL, own = true))
        assertEquals(listOf("start New"), source.calls)
    }

    @Test
    fun whatWasRecordedIsReadBackOnlyAsADraftsId() {
        assertNull(KeptCompose.read(null, null))
        assertNull(KeptCompose.read(0L, true))
        assertEquals(KeptCompose(42uL, own = false), KeptCompose.read(42L, false))
        // An older record without the second value is the app's own.
        assertEquals(ComposeStart.Kept(42uL), KeptCompose.read(42L, null)?.start)
        assertEquals(ComposeStart.Draft(42uL), KeptCompose.read(42L, false)?.start)
        // A u64 id round-trips through the Long the saved state holds.
        assertEquals(ULong.MAX_VALUE, KeptCompose.read(ULong.MAX_VALUE.toLong(), true)?.draft)
    }
}
