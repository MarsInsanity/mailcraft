// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
package work.mailcraft.tablet

import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper

/**
 * Keeps the program running while its window is in the background (fork-only, FORK.md), so that the
 * connections that wait for new mail (IMAP IDLE) stay open and a notification can say mail came.
 * Android otherwise freezes an app it has put away. It also keeps it running for a while when the
 * owner signs in on a provider's page in the browser, whose answer comes back to the program. It does nothing itself: it holds the quiet
 * "Checking for new mail" notification that a foreground service must show, and stops when the
 * window comes back.
 */
class KeepAliveService : Service() {
    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val notice = Platform.runningNotice(this)
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
                startForeground(Platform.RUNNING_ID, notice, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
            } else {
                startForeground(Platform.RUNNING_ID, notice)
            }
        } catch (e: IllegalStateException) {
            // Not allowed now (the system decides when an app may): nothing is kept alive.
            stopSelf()
        } catch (e: SecurityException) {
            stopSelf()
        }
        // Kept only for a sign-in: stopped when its time is up, unless mail is waited for by then.
        if (!Platform.keepsAliveForMail()) {
            Handler(Looper.getMainLooper()).postDelayed({ if (!Platform.keepsAliveForMail()) stopSelf() }, Platform.signInLeft())
        }
        return START_NOT_STICKY
    }
}
