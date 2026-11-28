// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
package work.mailcraft.android

import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import java.time.LocalDateTime
import java.time.ZoneId
import java.util.Locale
import kotlin.coroutines.CoroutineContext
import kotlin.coroutines.EmptyCoroutineContext
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.plus
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import uniffi.mailcraft_mobile.Core

/**
 * What the window keeps when Android makes it again (the phone turned, the language, the theme or the font
 * size changed) and, through [saved], when the app was put away and comes back: a calendar file handed over
 * and not yet taken in, the Calendar tab with the event the owner is writing, and the message being written.
 */
// Android makes the model through its one-argument constructor, which @JvmOverloads provides.
internal class WindowModel @JvmOverloads constructor(
    private val saved: SavedStateHandle,
    private val io: CoroutineDispatcher = Dispatchers.IO,
    /** Where the window's own work runs: [viewModelScope], or a test's dispatcher on its job. */
    main: CoroutineContext = EmptyCoroutineContext,
) : ViewModel() {
    private val window = viewModelScope + main

    val handoff = Handoff(window, io, saved.get<Boolean>(PENDING_FILE) == true) {
        saved[PENDING_FILE] = it
    }

    /** The phone's zone and language as the window last had them; the controller reads them. */
    @Volatile var zone: ZoneId = ZoneId.systemDefault()

    @Volatile var locale: Locale = Locale.getDefault()

    private var calendar: CalendarController? = null
    private var calendarCore: Core? = null
    private var keeping: Job? = null

    /** The Calendar tab's controller, made once for [core] and kept while the window is made again. */
    fun calendar(core: Core, texts: Texts): CalendarController {
        calendar?.takeIf { calendarCore === core }?.let { return it }
        val made = CalendarController(
            backend = CoreCalendarBackend(core, texts),
            scope = window,
            zone = { zone },
            weekStart = { weekStartOf(locale) },
            now = { LocalDateTime.now(zone) },
            texts = texts,
        )
        saved.get<HashMap<String, String>>(DRAFT)?.let { SavedDraft.read(it) }?.let { made.restore(it) }
        keeping?.cancel()
        keeping = window.launch {
            made.state.map { (it.page as? CalendarPage.Editor)?.draft }.distinctUntilChanged().collect { draft ->
                saved[DRAFT] = draft?.let { SavedDraft.write(it) }
            }
        }
        calendar = made
        calendarCore = core
        return made
    }

    private var composer: ComposeHost? = null
    private var composerCore: Any? = null

    /**
     * The message being written, kept for [core] while the window is made again. [keep] outlives the window
     * (the application's): what goes to the core runs there, so that the save asked for when the window is
     * left completes even when the window goes for good a moment later. A message the window had open when
     * Android ended the app opens again from the draft the core saved.
     */
    fun composer(core: Core, texts: Texts, keep: CoroutineScope): ComposeHost =
        composer(core, texts, keep) { CoreCompose(core) }

    /** [composer] over [sources], made once for [core] (anything that names the core: a test's stand-in). */
    internal fun composer(core: Any, texts: Texts, keep: CoroutineScope, sources: () -> ComposeSource): ComposeHost {
        composer?.takeIf { composerCore === core }?.let { return it }
        composer?.release()
        val made = ComposeHost(sources, texts, window, keep, io, ::record)
        // (Read as what it is: a value of another kind is no record.)
        KeptCompose.read(saved.get<Any>(KEPT_DRAFT) as? Long, saved.get<Any>(KEPT_OWN) as? Boolean)?.let(made::restore)
        composer = made
        composerCore = core
        return made
    }

    /** The draft the message being written is kept as, with the window's saved state; none when nothing is open. */
    private fun record(kept: KeptCompose?) {
        if (kept == null) {
            saved.remove<Long>(KEPT_DRAFT)
            saved.remove<Boolean>(KEPT_OWN)
        } else {
            saved[KEPT_DRAFT] = kept.draft.toLong()
            saved[KEPT_OWN] = kept.own
        }
    }

    /** The window went for good: the message being written is closed once its last changes reached the core. */
    override fun onCleared() {
        composer?.release()
        composer = null
        composerCore = null
    }

    private companion object {
        const val PENDING_FILE = "handoff.pending"
        const val DRAFT = "calendar.draft"
        const val KEPT_DRAFT = "compose.draft"
        const val KEPT_OWN = "compose.own"
    }
}
