// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
package work.mailcraft.android

import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotSame
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The window's model keeps the message being written while Android makes the window again (a change of theme,
 * language, font size or display size), records it with the window's saved state so that it opens again after
 * Android ended the app, and closes it, its changes kept, when the window goes for good. A stand-in for the core.
 */
class WindowComposerTest {
    private val source = FakeCompose(composeView(text = "Hello"))

    /** The application's scope, which outlives every window. */
    private val lasting = CoroutineScope(Dispatchers.Unconfined)

    /** What names the core the model was opened with. */
    private val core = Any()

    private fun model(
        saved: SavedStateHandle = SavedStateHandle(),
        store: ViewModelStore = ViewModelStore(),
    ): WindowModel {
        // Unconfined for the reads and for the window's own work, on the model's job, which a clear cancels.
        val factory = viewModelFactory {
            initializer { WindowModel(saved, Dispatchers.Unconfined, Dispatchers.Unconfined) }
        }
        return ViewModelProvider(store, factory)[WindowModel::class.java]
    }

    private fun WindowModel.writing(on: FakeCompose = source) = composer(core, EnglishTexts, lasting) { on }

    private fun ComposeHost.type(text: String) = actions().onBody(TextFieldValue(text, TextRange(text.length)))

    /** The window's saved state as Android hands it to the window made after the app was ended. */
    private fun SavedStateHandle.afterTheAppEnded() = SavedStateHandle(keys().associateWith { get<Any>(it) })

    private fun SavedStateHandle.composeKeys() = keys().filter { it.startsWith("compose.") }

    @Test
    fun aWindowMadeAgainFindsTheMessageStillOpen() = inOwnSnapshot {
        val window = model()
        val first = window.writing()
        first.newMessage()
        first.type("Hello!")
        // The theme changed: a new window, the same model.
        val again = window.writing()
        assertSame(first, again)
        assertNotSame(ComposerActions.None, again.actions())
        again.type("Hello!!")
        assertEquals(1, source.calls.count { it.startsWith("start") })
        assertEquals("Hello!!", source.view.text)
    }

    @Test
    fun aMessageOpensAgainFromItsDraftAfterTheAppWasEnded() = inOwnSnapshot {
        val saved = SavedStateHandle()
        val writing = model(saved).writing()
        writing.newMessage()
        writing.type("Hello!")
        assertEquals(listOf("compose.draft", "compose.own"), saved.composeKeys().sorted())
        // Android ends the app in the background and later makes the window again from its saved state.
        val after = FakeCompose(composeView(text = "Hello!"))
        val reopened = model(saved.afterTheAppEnded()).writing(after)
        assertEquals(listOf("start Kept"), after.calls)
        assertNotSame(ComposerActions.None, reopened.actions())
    }

    @Test
    fun nothingIsRecordedOnceTheMessageEnds() = inOwnSnapshot {
        val saved = SavedStateHandle()
        val writing = model(saved).writing()
        writing.newMessage()
        writing.type("Hello!")
        writing.actions().onClose()
        assertTrue(saved.composeKeys().isEmpty())
        val after = FakeCompose()
        model(saved.afterTheAppEnded()).writing(after)
        assertTrue("nothing opens again", after.calls.isEmpty())
    }

    @Test
    fun aWindowGoneForGoodClosesTheMessageOnceTheSaveOnLeavingIsDone() = inOwnSnapshot {
        val store = ViewModelStore()
        val writing = model(store = store).writing()
        writing.newMessage()
        writing.type("Hello!")
        val gate = CompletableDeferred<Unit>()
        source.saveGate = gate
        writing.type("Hello!!")
        // The window is left, and then goes for good (the app swept away): its model is cleared.
        writing.actions().onSave()
        store.clear()
        gate.complete(Unit)
        assertEquals(listOf("edit 6-6:!", "save", "saved", "close discard=false"), source.calls.takeLast(4))
    }

    @Test
    fun anotherCoreLetsGoOfTheMessageOfTheOneBefore() = inOwnSnapshot {
        val window = model()
        val first = window.writing()
        first.newMessage()
        first.type("Hello!")
        val other = FakeCompose()
        val second = window.composer(Any(), EnglishTexts, lasting) { other }
        assertNotSame(first, second)
        assertEquals("close discard=false", source.calls.last())
    }
}
