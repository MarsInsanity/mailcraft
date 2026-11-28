// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
package work.mailcraft.tablet

import android.app.Activity
import android.app.AlarmManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.SystemClock
import android.provider.DocumentsContract
import android.provider.OpenableColumns
import android.text.format.DateUtils
import android.util.Log
import android.view.ViewGroup
import android.webkit.MimeTypeMap
import androidx.core.content.FileProvider
import androidx.core.view.WindowInsetsCompat
import java.io.File
import java.io.IOException
import java.lang.ref.WeakReference
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.ConcurrentLinkedQueue
import java.util.concurrent.atomic.AtomicInteger

/**
 * What the Rust program asks of Android that needs an activity or is simpler said in Kotlin
 * (fork-only, FORK.md): the system's file picker, moving a picked file's bytes in or out, opening a
 * file with another app, notifications, and keeping the program running in the background. The Rust
 * side calls the `@JvmStatic` functions through JNI (`apps/mailcraft/src/android/`). Nothing here
 * reads what a file or a message says: bytes are copied as they are, and names are made safe by Rust.
 */
object Platform {
    /** The notification the keep-alive service shows. */
    const val RUNNING_ID = 1

    // What a pick is for (Rust's `file_dialogs.rs` names the same numbers).
    private const val OPEN = 0
    private const val OPEN_MANY = 1
    private const val CREATE = 2
    private const val FOLDER = 3

    private const val MAIL = "mail"
    private const val REMINDERS = "reminders"
    private const val RUNNING = "running"
    private const val REQUEST_BASE = 0x4D00
    private const val CHUNK = 64 * 1024

    /** The intent extra a notification's touch carries: the window's number for the alert. */
    private const val ALERT = "work.mailcraft.tablet.alert"

    /** The system log's tag for what is said here (never anything of the owner's). */
    private const val TAG = "MailCraft"

    // Reminders' alarms: their request codes, how many are set (kept across runs, to take back
    // those no longer wanted), their notifications' numbers (above new mail's), and their extras.
    private const val REMINDER_BASE = 0x5200
    private const val MOST_REMINDERS = 64
    private const val REMINDER_PREFS = "reminders"
    private const val SCHEDULED = "scheduled"
    private const val REMINDER_NOTICE = 0x50000000
    private const val R_TITLE = "work.mailcraft.tablet.reminder.title"
    private const val R_PLACE = "work.mailcraft.tablet.reminder.place"
    private const val R_STARTS = "work.mailcraft.tablet.reminder.starts"
    private const val R_KIND = "work.mailcraft.tablet.reminder.kind"

    private var window: WeakReference<MailCraftActivity> = WeakReference(null)

    @Volatile private var context: Context? = null

    @Volatile private var inBackground = false

    /** Whether the window is in front (false in a process started for an alarm alone). */
    @Volatile private var showing = false

    @Volatile private var keepAlive = false

    /** Until when (`SystemClock.elapsedRealtime`) a sign-in in the browser keeps the program running. */
    @Volatile private var signInUntil = 0L

    /** Request code → the Rust side's number for the pick. */
    private val waiting = ConcurrentHashMap<Int, Long>()

    /** The Rust side's number → the picked documents (empty: cancelled). */
    private val answers = ConcurrentHashMap<Long, Array<String>>()
    private val nextCode = AtomicInteger(0)

    /** The alerts whose notification was touched, for the window to open. */
    private val touched = ConcurrentLinkedQueue<Long>()

    fun attach(activity: MailCraftActivity) {
        window = WeakReference(activity)
        val app = activity.applicationContext
        context = app
        channels(app)
    }

    fun detach(activity: MailCraftActivity) {
        if (window.get() === activity) window = WeakReference(null)
    }

    fun foreground(activity: Activity) {
        inBackground = false
        showing = true
        activity.stopService(Intent(activity, KeepAliveService::class.java))
    }

    fun background(activity: Activity) {
        inBackground = true
        showing = false
        if (!keepAlive && signInLeft() <= 0) return
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                activity.startForegroundService(Intent(activity, KeepAliveService::class.java))
            } else {
                activity.startService(Intent(activity, KeepAliveService::class.java))
            }
        } catch (e: IllegalStateException) {
            // Android won't start it now: the program is put away as any other app.
        } catch (e: SecurityException) {
            // Likewise.
        }
    }

    /**
     * The part of the window's surface nothing of the system covers (the status and navigation
     * bars, a display cutout, the keyboard), in the surface's pixels: left, top, right, bottom.
     * GameActivity draws under all of them and tells only that they changed.
     */
    @JvmStatic
    fun visibleArea(): IntArray? {
        val activity = window.get() ?: return null
        val decor = activity.window?.decorView ?: return null
        val root = decor.rootWindowInsets ?: return null
        val content = decor.findViewById<ViewGroup>(android.R.id.content) ?: return null
        val surface = if (content.childCount > 0) content.getChildAt(0) else content
        val kinds = WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.ime() or WindowInsetsCompat.Type.displayCutout()
        val insets = WindowInsetsCompat.toWindowInsetsCompat(root, decor).getInsets(kinds)
        val at = IntArray(2)
        surface.getLocationInWindow(at)
        val left = maxOf(0, insets.left - at[0])
        val top = maxOf(0, insets.top - at[1])
        val right = minOf(surface.width, decor.width - insets.right - at[0])
        val bottom = minOf(surface.height, decor.height - insets.bottom - at[1])
        return if (right > left && bottom > top) intArrayOf(left, top, right, bottom) else null
    }

    /** Whether the window is in the background (a notification is worth raising). */
    @JvmStatic
    fun isInBackground(): Boolean = inBackground

    /** Keep the program running while its window is in the background: something waits for mail. */
    @JvmStatic
    fun setKeepAlive(on: Boolean) {
        keepAlive = on
    }

    /**
     * Keep the program running for the next `millis` (at most half an hour) while the owner signs in
     * on a provider's page in the browser: the page's answer comes back to the program's own loopback
     * address, which a program Android has frozen in the background doesn't answer.
     */
    @JvmStatic
    fun keepAliveWhileSigningIn(millis: Long) {
        signInUntil = SystemClock.elapsedRealtime() + millis.coerceIn(0L, 30L * 60 * 1000)
    }

    /** What is left of the time a sign-in keeps the program running, in milliseconds. */
    fun signInLeft(): Long = maxOf(0L, signInUntil - SystemClock.elapsedRealtime())

    /** Whether something waits for new mail (rather than for a sign-in alone). */
    fun keepsAliveForMail(): Boolean = keepAlive

    // ---- The file picker -------------------------------------------------------------------

    /**
     * Opens the system's picker for `kind` (open one, open several, create `name`, a folder), with the
     * types `mimes` (one or more; the wildcard type for any). Its answer is waited for with [answer]. False when
     * there is no window to show it in.
     */
    @JvmStatic
    fun pick(request: Long, kind: Int, mimes: Array<String>, name: String): Boolean {
        val activity = window.get() ?: return false
        val intent = when (kind) {
            OPEN, OPEN_MANY -> Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
                addCategory(Intent.CATEGORY_OPENABLE)
                type = if (mimes.size == 1) mimes[0] else "*/*"
                if (mimes.size > 1) putExtra(Intent.EXTRA_MIME_TYPES, mimes)
                putExtra(Intent.EXTRA_ALLOW_MULTIPLE, kind == OPEN_MANY)
            }
            CREATE -> Intent(Intent.ACTION_CREATE_DOCUMENT).apply {
                addCategory(Intent.CATEGORY_OPENABLE)
                type = mimes.firstOrNull() ?: mimeOf(File(name))
                putExtra(Intent.EXTRA_TITLE, name)
            }
            FOLDER -> Intent(Intent.ACTION_OPEN_DOCUMENT_TREE)
            else -> return false
        }
        val code = REQUEST_BASE + (nextCode.getAndIncrement() and 0xFF)
        waiting[code] = request
        activity.runOnUiThread {
            try {
                activity.startActivityForResult(intent, code)
            } catch (e: ActivityNotFoundException) {
                waiting.remove(code)
                answers[request] = emptyArray()
            }
        }
        return true
    }

    fun picked(activity: Activity, code: Int, result: Int, data: Intent?) {
        val request = waiting.remove(code) ?: return
        val picked = mutableListOf<String>()
        if (result == Activity.RESULT_OK && data != null) {
            val clip = data.clipData
            if (clip != null) {
                for (i in 0 until clip.itemCount) clip.getItemAt(i).uri?.let { picked.add(it.toString()) }
            }
            if (picked.isEmpty()) data.data?.let { picked.add(it.toString()) }
        }
        answers[request] = picked.toTypedArray()
        activity.window?.decorView?.invalidate()
    }

    /** The documents picked for `request` (empty: cancelled), or null while the picker is open. */
    @JvmStatic
    fun answer(request: Long): Array<String>? = answers.remove(request)

    /** The name the document's app gives it, if it gives one (Rust makes it safe). */
    @JvmStatic
    fun displayName(uri: String): String? {
        val resolver = context?.contentResolver ?: return null
        return try {
            resolver.query(Uri.parse(uri), arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
                if (c.moveToFirst() && !c.isNull(0)) c.getString(0) else null
            }
        } catch (e: SecurityException) {
            null
        } catch (e: IllegalArgumentException) {
            null
        }
    }

    /** The document's bytes into the file `path`, at most `most`: their number, -1 failed, -2 too big. */
    @JvmStatic
    fun copyIn(uri: String, path: String, most: Long): Long {
        val resolver = context?.contentResolver ?: return -1
        val file = File(path)
        return try {
            file.parentFile?.mkdirs()
            val input = resolver.openInputStream(Uri.parse(uri)) ?: return -1
            var total = 0L
            input.use { stream ->
                file.outputStream().use { out ->
                    val buffer = ByteArray(CHUNK)
                    while (true) {
                        val n = stream.read(buffer)
                        if (n < 0) break
                        total += n
                        if (total > most) {
                            out.close()
                            file.delete()
                            return -2
                        }
                        out.write(buffer, 0, n)
                    }
                }
            }
            total
        } catch (e: IOException) {
            file.delete()
            -1
        } catch (e: SecurityException) {
            file.delete()
            -1
        } catch (e: IllegalArgumentException) {
            file.delete()
            -1
        }
    }

    /** The file `path` into the document `uri`, replacing what it held. */
    @JvmStatic
    fun copyOut(path: String, uri: String): Boolean {
        val resolver = context?.contentResolver ?: return false
        return try {
            val out = resolver.openOutputStream(Uri.parse(uri), "wt") ?: return false
            out.use { o -> File(path).inputStream().use { it.copyTo(o) } }
            true
        } catch (e: IOException) {
            false
        } catch (e: SecurityException) {
            false
        } catch (e: IllegalArgumentException) {
            false
        }
    }

    /** The file `path` as a new document, under its own name, in the picked folder `tree`. */
    @JvmStatic
    fun copyIntoFolder(path: String, tree: String): Boolean {
        val resolver = context?.contentResolver ?: return false
        val file = File(path)
        return try {
            val treeUri = Uri.parse(tree)
            val folder = DocumentsContract.buildDocumentUriUsingTree(treeUri, DocumentsContract.getTreeDocumentId(treeUri))
            val doc = DocumentsContract.createDocument(resolver, folder, mimeOf(file), file.name) ?: return false
            copyOut(path, doc.toString())
        } catch (e: IOException) {
            false
        } catch (e: SecurityException) {
            false
        } catch (e: IllegalArgumentException) {
            false
        }
    }

    // ---- Opening a file with another app -------------------------------------------------------

    /**
     * Offers the file `path` (an attachment the owner asked to open, written in the app's own folder
     * for that) to the apps that open its kind, with one read-only grant through the FileProvider.
     */
    @JvmStatic
    fun open(path: String): Boolean {
        val app = context ?: return false
        val file = File(path)
        val uri = try {
            FileProvider.getUriForFile(app, app.packageName + ".files", file)
        } catch (e: IllegalArgumentException) {
            return false
        }
        val view = Intent(Intent.ACTION_VIEW).setDataAndType(uri, mimeOf(file)).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        val chooser = Intent.createChooser(view, null).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        return try {
            app.startActivity(chooser)
            true
        } catch (e: ActivityNotFoundException) {
            false
        }
    }

    private fun mimeOf(file: File): String =
        MimeTypeMap.getSingleton().getMimeTypeFromExtension(file.extension.lowercase()) ?: "application/octet-stream"

    // ---- Notifications ---------------------------------------------------------------------------

    /** Whether the owner allows MailCraft's notifications (Android 13 and later ask). */
    @JvmStatic
    fun notificationsAllowed(): Boolean = context?.let { allowed(it) } ?: false

    private fun allowed(app: Context): Boolean {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
            app.checkSelfPermission(android.Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
        ) {
            return false
        }
        return app.getSystemService(NotificationManager::class.java)?.areNotificationsEnabled() ?: false
    }

    /**
     * Shows notification `id` with `title` and `text` (already cleaned by Rust): new mail, or a
     * reminder. On a locked screen it says only "New mail" or "Reminder". A touch opens the window on
     * the alert `key` (negative: just the window). False when the owner hasn't allowed notifications.
     */
    @JvmStatic
    fun notify(id: Int, reminder: Boolean, title: String, text: String, key: Long): Boolean {
        val app = context ?: return false
        return post(app, id, reminder, title, text, key)
    }

    private fun post(app: Context, id: Int, reminder: Boolean, title: String, text: String, key: Long): Boolean {
        if (!allowed(app)) return false
        val manager = app.getSystemService(NotificationManager::class.java) ?: return false
        val channel = if (reminder) REMINDERS else MAIL
        val hidden = builder(app, channel, id, key).setContentTitle("MailCraft").setContentText(if (reminder) "Reminder" else "New mail").build()
        val notice = builder(app, channel, id, key)
            .setContentTitle(title)
            .setContentText(text)
            .setStyle(Notification.BigTextStyle().bigText(text))
            .setAutoCancel(true)
            .setVisibility(Notification.VISIBILITY_PRIVATE)
            .setPublicVersion(hidden)
            .build()
        manager.notify(id, notice)
        return true
    }

    /** The keep-alive service's quiet notification. */
    fun runningNotice(service: Context): Notification {
        val text = if (keepAlive) "Checking for new mail" else "Waiting for you to sign in"
        return builder(service, RUNNING, RUNNING_ID, -1).setContentTitle("MailCraft").setContentText(text).setOngoing(true).build()
    }

    private fun builder(app: Context, channel: String, id: Int, key: Long): Notification.Builder {
        val builder = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) Notification.Builder(app, channel) else Notification.Builder(app)
        return builder.setSmallIcon(R.drawable.ic_notification).setContentIntent(opener(app, id, key))
    }

    /** Opens the window (a touch on a notification), on the alert `key` when there is one. */
    private fun opener(app: Context, id: Int, key: Long): PendingIntent {
        val intent = Intent(app, MailCraftActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
        if (key >= 0) intent.putExtra(ALERT, key)
        return PendingIntent.getActivity(app, id, intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
    }

    /** The window was opened by a notification's touch: its alert, for the window. */
    fun opened(intent: Intent?) {
        val key = intent?.getLongExtra(ALERT, -1) ?: -1
        if (key >= 0) {
            touched.add(key)
            intent?.removeExtra(ALERT)
        }
    }

    /** The alerts whose notification was touched since the last call. */
    @JvmStatic
    fun takeTouched(): LongArray {
        val keys = mutableListOf<Long>()
        while (true) keys.add(touched.poll() ?: break)
        return keys.toLongArray()
    }

    // ---- Reminders while the window is in the background ---------------------------------------

    /**
     * Has the system raise the reminders still to come when the window isn't showing (the window
     * raises them itself while it is): `at` when each is due and `starts` when its event starts (or
     * the task's time), in milliseconds since 1970; `kinds` 0 an event, 1 an all-day event, 2 a task;
     * the titles and places, already cleaned by Rust. Replaces what was asked before.
     */
    @JvmStatic
    fun scheduleReminders(at: LongArray, starts: LongArray, kinds: IntArray, titles: Array<String>, places: Array<String>) {
        val app = context ?: return
        val alarms = app.getSystemService(AlarmManager::class.java) ?: return
        val kept = app.getSharedPreferences(REMINDER_PREFS, Context.MODE_PRIVATE)
        val before = kept.getInt(SCHEDULED, 0).coerceIn(0, MOST_REMINDERS)
        val n = minOf(at.size, starts.size, kinds.size, titles.size, places.size, MOST_REMINDERS)
        for (slot in n until before) {
            reminderIntent(app, slot, null)?.let { alarms.cancel(it) }
        }
        val exact = Build.VERSION.SDK_INT < Build.VERSION_CODES.S || alarms.canScheduleExactAlarms()
        for (slot in 0 until n) {
            val pending = reminderIntent(app, slot) { intent ->
                intent.putExtra(R_TITLE, titles[slot]).putExtra(R_PLACE, places[slot]).putExtra(R_STARTS, starts[slot]).putExtra(R_KIND, kinds[slot])
            } ?: continue
            try {
                if (exact) {
                    alarms.setExactAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, at[slot], pending)
                } else {
                    alarms.setAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, at[slot], pending)
                }
            } catch (e: SecurityException) {
                // Exact alarms were taken away since: a reminder a little late rather than none.
                alarms.setAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, at[slot], pending)
            }
        }
        kept.edit().putInt(SCHEDULED, n).apply()
        Log.i(TAG, "reminders: $n set (exact: $exact), ${maxOf(0, before - n)} taken back")
    }

    /** The alarm of `slot`: made (or updated) with `fill`'s extras, or only looked for without one. */
    private fun reminderIntent(app: Context, slot: Int, fill: ((Intent) -> Unit)?): PendingIntent? {
        val intent = Intent(app, ReminderReceiver::class.java)
        fill?.invoke(intent)
        val flags = PendingIntent.FLAG_IMMUTABLE or if (fill == null) PendingIntent.FLAG_NO_CREATE else PendingIntent.FLAG_UPDATE_CURRENT
        return PendingIntent.getBroadcast(app, REMINDER_BASE + slot, intent, flags)
    }

    /** A reminder's alarm went off: its notification, unless the window is showing (it has its own). */
    fun remind(app: Context, intent: Intent) {
        if (showing) return
        channels(app)
        val title = intent.getStringExtra(R_TITLE) ?: return
        val place = intent.getStringExtra(R_PLACE).orEmpty()
        val starts = intent.getLongExtra(R_STARTS, 0L)
        val time = when (intent.getIntExtra(R_KIND, 0)) {
            1 -> "All day"
            2 -> "Task"
            else -> DateUtils.formatDateTime(app, starts, DateUtils.FORMAT_SHOW_TIME)
        }
        val text = if (place.isEmpty()) time else "$time · $place"
        val id = REMINDER_NOTICE or ((title.hashCode() * 31 + starts.hashCode()) and 0x0FFFFFFF)
        post(app, id, true, title, text, -1)
    }

    private fun channels(app: Context) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        val manager = app.getSystemService(NotificationManager::class.java) ?: return
        manager.createNotificationChannel(NotificationChannel(MAIL, "New mail", NotificationManager.IMPORTANCE_DEFAULT))
        manager.createNotificationChannel(NotificationChannel(REMINDERS, "Reminders", NotificationManager.IMPORTANCE_HIGH))
        manager.createNotificationChannel(
            NotificationChannel(RUNNING, "Checking for mail in the background", NotificationManager.IMPORTANCE_MIN).apply {
                setShowBadge(false)
            },
        )
    }
}
