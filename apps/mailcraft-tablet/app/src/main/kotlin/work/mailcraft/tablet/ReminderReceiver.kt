// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
package work.mailcraft.tablet

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent

/**
 * A reminder's alarm (fork-only, FORK.md), set by [Platform.scheduleReminders] for when the window
 * isn't showing: raises the reminder's notification. Not exported: only the system's alarm, with
 * MailCraft's own pending intent, reaches it.
 */
class ReminderReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        Platform.remind(context.applicationContext, intent)
    }
}
