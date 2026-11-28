// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
package work.mailcraft.android

import java.io.File
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The window is laid out again, not made again, when its size changes (split screen, a free-form or
 * pop-up window, the tablet turned, a keyboard cover): the composer lives with the window, so a window
 * made again closed the message being written.
 */
class WindowResizeTest {
    private fun mainActivityChanges(): Set<String> {
        // The test runs in the app's folder.
        val xml = File("src/main/AndroidManifest.xml").readText()
        val tag = Regex("""<activity\s[^>]*android:name="\.MainActivity"[^>]*>""").find(xml)?.value
        assertNotNull("MainActivity is declared", tag)
        val changes = Regex("""android:configChanges="([^"]*)"""").find(tag.orEmpty())?.groupValues?.get(1)
        return changes.orEmpty().split('|').map { it.trim() }.filter { it.isNotEmpty() }.toSet()
    }

    @Test
    fun aChangeOfSizeLaysTheWindowOutAgainInPlace() {
        val changes = mainActivityChanges()
        val size = setOf(
            "orientation", "screenSize", "smallestScreenSize", "screenLayout", "keyboard", "keyboardHidden",
        )
        assertTrue("MainActivity handles $size itself, has $changes", changes.containsAll(size))
    }

    @Test
    fun languageThemeAndFontSizeStillMakeTheWindowAgain() {
        val changes = mainActivityChanges()
        listOf("locale", "layoutDirection", "uiMode", "fontScale", "density").forEach {
            assertFalse("$it still makes the window again", it in changes)
        }
    }
}
