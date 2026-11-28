// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
@file:Suppress("MaxLineLength")

package work.mailcraft.android

import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.mailcraft_mobile.ComposeStart
import uniffi.mailcraft_mobile.Core

/** What is said when a message is done with: it is queued (not yet sent from the phone), filed as sent, or kept as a draft. */
internal fun doneText(texts: Texts, done: ComposeDone): String? = when (done) {
    is ComposeDone.Sent ->
        if (done.queued) texts.t("Message queued. Sending from this phone is not available yet.") else texts.t("Message sent.")
    ComposeDone.Saved -> texts.t("Draft saved.")
    ComposeDone.Discarded, ComposeDone.Closed -> null
}

/** What the composer's actions are, answered by [c] (none when no message is open). */
internal fun composerActions(c: ComposeController?): ComposerActions = if (c == null) {
    ComposerActions.None
} else {
    ComposerActions(
        onClose = c::close,
        onDiscard = c::discard,
        onSend = c::send,
        onSave = c::save,
        onNoticeShown = c::noticeShown,
        onSkippedDismissed = c::dismissSkipped,
        onFrom = c::from,
        onSubject = c::onSubject,
        onBody = c::onBody,
        onFormat = c::format,
        lines = LineActions(c::typed, c::commit, c::remove, c::pick),
        files = FileActions(onAttach = c::attach, onPicture = { c.picture(it, "") }, onRemove = c::removeFile, onTooMuch = c::tooMuch),
    )
}

private val Idle = MutableStateFlow(ComposeUi())

/** What the window follows of the message being written: the draft it is kept as, and its end. */
private data class Followed(val kept: KeptCompose?, val done: ComposeDone?)

/**
 * Where the message being written lives for the window: one at a time, started from a reply button, the new
 * message button or a `mailto:` link, ended when it is sent, kept as a draft or discarded, with what is said
 * about that left for the shell to show once.
 *
 * The window's model keeps it ([WindowModel.composer]), so that the message stays open when Android makes the
 * window again (a change of theme, language, font size or display size). [scope] is the window's: it reads what
 * was shared and follows the message, and [record] keeps the draft the message is kept as with the window's
 * saved state, so that the message opens again after Android ended the app in the background ([restore]).
 * What goes to the core runs on [keep], which outlives the window: the save asked for when the window is left
 * is never cut off by the window going away.
 */
internal class ComposeHost(
    private val sources: () -> ComposeSource,
    private val texts: Texts,
    private val scope: CoroutineScope,
    private val keep: CoroutineScope = scope,
    private val io: CoroutineDispatcher = Dispatchers.IO,
    private val record: (KeptCompose?) -> Unit = {},
) {
    private var controller by mutableStateOf<ComposeController?>(null)
    private var following: Job? = null

    /** What is to be said once. */
    var snack by mutableStateOf<String?>(null)
        private set

    /** True while the files of a share are being read. */
    var reading by mutableStateOf(false)
        private set

    /** Said in a dialog the owner closes, never in a snackbar that is gone before it is read. */
    var blocked by mutableStateOf<String?>(null)
        private set

    fun blockedShown() {
        blocked = null
    }

    // The first change is kept in Drafts at once: the window then has the draft to record before it can be stopped.
    private fun made() = ComposeController(sources(), scope, keep, keepFirstChange = true)

    fun begin(start: ComposeStart) {
        if (controller != null) return
        hold(made().also { it.start(start) })
    }

    fun newMessage() = begin(ComposeStart.New(0uL, null))

    /**
     * Opens again the message the window had open when Android ended the app, from the draft the core saved.
     * A draft that is gone meanwhile (sent or deleted elsewhere) opens nothing, and nothing is said.
     */
    fun restore(kept: KeptCompose) {
        if (controller != null) return
        hold(made().also { it.start(kept.start, quiet = true) })
    }

    /**
     * Another app asked for a message: a `mailto:` link (the core reads it, and the message is only ever
     * started, never sent), or something shared (text, links, files, read off the main thread under the caps).
     * With a message already open nothing is taken in, and the owner is told so. Whether it was taken.
     */
    fun beginIncoming(incoming: Incoming, reader: ShareReader, ownAuthority: String): Boolean {
        if (controller != null) {
            busy()
            return false
        }
        when (incoming) {
            is Incoming.Mailto, is Incoming.Reply -> incoming.start?.let(::begin)
            is Incoming.Share -> {
                scope.launch {
                    reading = true
                    val load = try {
                        withContext(io) { loadShared(incoming.files, reader, ownAuthority) }
                    } catch (e: CancellationException) {
                        throw e
                    } catch (_: Exception) {
                        // Whatever went wrong, the message still opens, with the files said to be unreadable.
                        ShareLoad(emptyList(), listOf(Refusal(Why.Unreadable, count = incoming.files.size)))
                    } catch (_: OutOfMemoryError) {
                        ShareLoad(emptyList(), listOf(Refusal(Why.Unreadable, count = incoming.files.size)))
                    } finally {
                        reading = false
                    }
                    if (controller != null) return@launch busy()
                    val start = if (incoming.text == null && incoming.subject == null) {
                        ComposeStart.New(0uL, null)
                    } else {
                        ComposeStart.Shared(0uL, incoming.subject, incoming.text.orEmpty())
                    }
                    val told = load.refusals.takeIf { it.isNotEmpty() }?.let { refusalText(texts, it) }
                    hold(made().also { it.start(start, load.files, told) })
                }
            }
        }
        return true
    }

    private fun busy() {
        blocked = texts.t("Finish or close the message you are writing, then try again.")
    }

    fun snackShown() {
        snack = null
    }

    fun actions(): ComposerActions = composerActions(controller)

    /** The composer's state. */
    @Composable
    fun ui(): ComposeUi {
        val state by (controller?.ui ?: Idle).collectAsState()
        return state
    }

    /**
     * The window's model went for good (the owner swept the app away, say): what is waiting, the save asked for
     * when the window was left among it, still reaches the core, and the message is closed with its changes kept
     * in Drafts ([ComposeController.release]).
     */
    fun release() {
        following?.cancel()
        following = null
        controller?.release()
        controller = null
    }

    /**
     * Follows [c] on the window's scope: while it is open the draft it is kept as is recorded, and its end is said
     * once and it is let go of (whether or not a window is drawing it then).
     */
    private fun hold(c: ComposeController) {
        following?.cancel()
        controller = c
        following = scope.launch {
            c.ui.map { Followed(it.kept, it.done) }.distinctUntilChanged().collect { now ->
                val done = now.done
                if (done == null) {
                    record(now.kept)
                } else {
                    snack = doneText(texts, done)
                    letGo(c)
                }
            }
        }
    }

    private fun letGo(c: ComposeController) {
        if (controller === c) {
            following?.cancel()
            following = null
            controller = null
        }
        c.reset()
        record(null)
    }
}

/** A host that lives as long as the composition, for a window without a model of its own (a preview). */
@Composable
internal fun rememberComposeHost(core: Core, texts: Texts, scope: CoroutineScope): ComposeHost =
    remember(core) { ComposeHost({ CoreCompose(core) }, texts, scope) }
