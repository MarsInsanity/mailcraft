// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
package work.mailcraft.tablet

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import com.google.androidgamesdk.GameActivity

/**
 * The one window of the desktop program on Android (fork-only, FORK.md). Android's GameActivity
 * shows what the Rust library draws and gives it the keyboard's text; this subclass only adds what
 * an activity alone receives: the answers of the system's file picker, and the moments the window
 * goes to the background and comes back. Everything else is the Rust program's, through [Platform].
 */
class MailCraftActivity : GameActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        Platform.attach(this)
        Platform.opened(intent)
        askToNotify()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        Platform.opened(intent)
    }

    override fun onDestroy() {
        Platform.detach(this)
        super.onDestroy()
    }

    override fun onResume() {
        super.onResume()
        Platform.foreground(this)
    }

    override fun onPause() {
        super.onPause()
        Platform.background(this)
    }

    @Deprecated("The system's file picker answers through it; the activity-result API needs a ComponentActivity's registry.")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        Platform.picked(this, requestCode, resultCode, data)
    }

    /** New-mail and reminder notifications: Android 13 and later ask the owner once. */
    private fun askToNotify() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
            checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
        ) {
            requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), ASK_TO_NOTIFY)
        }
    }

    private companion object {
        const val ASK_TO_NOTIFY = 1
    }
}
