// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
@file:Suppress("MaxLineLength")

package work.mailcraft.android

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import app.cash.paparazzi.DeviceConfig
import app.cash.paparazzi.Paparazzi
import com.android.ide.common.rendering.api.SessionParams
import com.android.resources.NightMode
import org.junit.Rule
import org.junit.Test

/** The other mail account (IMAP) screens with invented people (example.org, lumen.example); nothing here is anybody's. */
internal object ImapShots {
    private val folders = listOf(FolderItem(1u, null, "Inbox", "inbox", 2u), FolderItem(2u, null, "Sent", "sent", 0u))
    private val ada = AccountItem(1u, "Ada Example", "ada@example.org", folders)
    val bo = AccountItem(2u, "Bo Lumen", "bo@lumen.example", listOf(FolderItem(3u, null, "Inbox", "inbox", 0u)), kind = "imap")

    private val none = AccountActions()

    /** What a lookup brings for a Gmail address: the servers MailCraft knows, and the provider's note. */
    private val gmail = ImapForm(
        email = "ada.example@gmail.com",
        name = "Ada Example",
        username = "ada.example@gmail.com",
        password = Secret("app-password-of-the-shot"),
        incoming = ServerFields("imap.gmail.com", "993", Encryption.Tls),
        outgoing = ServerFields("smtp.gmail.com", "465", Encryption.Tls),
        service = "Gmail",
        found = Found.Known,
        note = "This provider wants an app password (made in the account's security settings), not the everyday one.",
    )

    /** A domain whose published settings name a hosting company's servers, after a refused password. */
    private val hosted = ImapForm(
        email = "bo@lumen.example",
        name = "Bo Lumen",
        username = "bo@lumen.example",
        password = Secret("x"),
        incoming = ServerFields("mail.hoster.example", "993", Encryption.Tls),
        outgoing = ServerFields("mail.hoster.example", "587", Encryption.StartTls),
        found = Found.Published,
        outside = listOf("mail.hoster.example"),
        notice = ImapNotice.PasswordRefused,
    )

    @Composable
    private fun Themed(content: @Composable () -> Unit) {
        MailCraftTheme { Surface(modifier = Modifier.fillMaxSize()) { content() } }
    }

    @Composable
    fun Choice() = Themed { AddAccountScreen(EnglishTexts, AddAccountState.Form(), none, onBack = {}) }

    @Composable
    fun Address() = Themed { AddAccountScreen(EnglishTexts, AddAccountState.Imap(ImapForm(email = "bo@lumen.example")), none, onBack = {}) }

    @Composable
    fun Details() = Themed { AddAccountScreen(EnglishTexts, AddAccountState.Imap(gmail, ImapStep.Details), none, onBack = {}) }

    @Composable
    fun Outside() = Themed { AddAccountScreen(EnglishTexts, AddAccountState.Imap(hosted, ImapStep.Details), none, onBack = {}) }

    @Composable
    fun Checking() = Themed { AddAccountScreen(EnglishTexts, AddAccountState.Imap(gmail, ImapStep.Checking), none, onBack = {}) }

    @Composable
    fun PasswordQuestion(refused: Boolean) = Themed {
        val state = PasswordAgain(bo, Secret("typed"), notice = ImapNotice.PasswordRefused.takeIf { refused })
        // (As wide as the dialog draws it.)
        Box(modifier = Modifier.fillMaxSize().padding(24.dp)) { Box(modifier = Modifier.widthIn(max = 560.dp)) { PasswordAgainCard(EnglishTexts, state, none) } }
    }

    @Composable
    fun Accounts() = Themed {
        val data = ShellData(
            accounts = listOf(ada, bo),
            folderName = "Inbox",
            folderId = 1uL,
            mail = MailListUi.Start,
            version = "0.12.0",
            chosenLanguage = "",
            accountsUi = AccountsUi(
                statuses = PermissionKind.entries.associate { StatusKey(ada.id, it) to PermissionStatus.Allowed },
                passwordNeeded = setOf(bo.id),
            ),
        )
        AppShell(EnglishTexts, data, ShellActions(onFolder = { _, _ -> }, onLanguage = {}), initialNav = NavState().openPage(SettingsPage.Accounts))
    }
}

/** The other mail account's screens on a phone (Pixel 5), light and dark. */
class ImapAccountScreenshotTest {
    @get:Rule
    val paparazzi = Paparazzi(
        deviceConfig = DeviceConfig.PIXEL_5,
        renderingMode = SessionParams.RenderingMode.NORMAL,
        maxPercentDifference = TOLERANCE,
    )

    private fun shoot(name: String, night: Boolean, tall: Boolean = false, content: @Composable () -> Unit) {
        val device = DeviceConfig.PIXEL_5
        paparazzi.unsafeUpdateConfig(
            device.copy(nightMode = if (night) NightMode.NIGHT else NightMode.NOTNIGHT, screenHeight = if (tall) IMAP_TALL else device.screenHeight),
        )
        paparazzi.snapshot(name) { content() }
    }

    @Test
    fun choiceLight() = shoot("imap_choice_phone_light", false, tall = true) { ImapShots.Choice() }

    @Test
    fun choiceDark() = shoot("imap_choice_phone_dark", true, tall = true) { ImapShots.Choice() }

    @Test
    fun addressLight() = shoot("imap_address_phone_light", false) { ImapShots.Address() }

    @Test
    fun addressDark() = shoot("imap_address_phone_dark", true) { ImapShots.Address() }

    @Test
    fun detailsLight() = shoot("imap_details_phone_light", false, tall = true) { ImapShots.Details() }

    @Test
    fun detailsDark() = shoot("imap_details_phone_dark", true, tall = true) { ImapShots.Details() }

    @Test
    fun outsideLight() = shoot("imap_outside_phone_light", false, tall = true) { ImapShots.Outside() }

    @Test
    fun outsideDark() = shoot("imap_outside_phone_dark", true, tall = true) { ImapShots.Outside() }

    @Test
    fun checkingLight() = shoot("imap_checking_phone_light", false) { ImapShots.Checking() }

    @Test
    fun checkingDark() = shoot("imap_checking_phone_dark", true) { ImapShots.Checking() }

    @Test
    fun passwordLight() = shoot("imap_password_again_phone_light", false) { ImapShots.PasswordQuestion(refused = false) }

    @Test
    fun passwordDark() = shoot("imap_password_again_phone_dark", true) { ImapShots.PasswordQuestion(refused = true) }

    @Test
    fun accountsLight() = shoot("imap_accounts_phone_light", false) { ImapShots.Accounts() }

    @Test
    fun accountsDark() = shoot("imap_accounts_phone_dark", true) { ImapShots.Accounts() }
}

/** The same on a tablet (Nexus 10): the form keeps to a readable width. */
class TabletImapAccountScreenshotTest {
    @get:Rule
    val paparazzi = Paparazzi(
        deviceConfig = DeviceConfig.NEXUS_10,
        renderingMode = SessionParams.RenderingMode.NORMAL,
        maxPercentDifference = TOLERANCE,
    )

    // The long form on a taller screen, so that what is said by Connect is in the shot too.
    private fun shoot(name: String, night: Boolean, tall: Boolean = false, content: @Composable () -> Unit) {
        val device = DeviceConfig.NEXUS_10
        paparazzi.unsafeUpdateConfig(
            device.copy(nightMode = if (night) NightMode.NIGHT else NightMode.NOTNIGHT, screenHeight = if (tall) TABLET_TALL else device.screenHeight),
        )
        paparazzi.snapshot(name) { content() }
    }

    @Test
    fun choiceLight() = shoot("imap_choice_tablet_light", false) { ImapShots.Choice() }

    @Test
    fun choiceDark() = shoot("imap_choice_tablet_dark", true) { ImapShots.Choice() }

    @Test
    fun addressLight() = shoot("imap_address_tablet_light", false) { ImapShots.Address() }

    @Test
    fun addressDark() = shoot("imap_address_tablet_dark", true) { ImapShots.Address() }

    @Test
    fun detailsLight() = shoot("imap_details_tablet_light", false, tall = true) { ImapShots.Details() }

    @Test
    fun detailsDark() = shoot("imap_details_tablet_dark", true, tall = true) { ImapShots.Details() }

    @Test
    fun outsideLight() = shoot("imap_outside_tablet_light", false, tall = true) { ImapShots.Outside() }

    @Test
    fun outsideDark() = shoot("imap_outside_tablet_dark", true, tall = true) { ImapShots.Outside() }

    @Test
    fun checkingLight() = shoot("imap_checking_tablet_light", false) { ImapShots.Checking() }

    @Test
    fun checkingDark() = shoot("imap_checking_tablet_dark", true) { ImapShots.Checking() }

    @Test
    fun passwordLight() = shoot("imap_password_again_tablet_light", false) { ImapShots.PasswordQuestion(refused = false) }

    @Test
    fun passwordDark() = shoot("imap_password_again_tablet_dark", true) { ImapShots.PasswordQuestion(refused = true) }

    @Test
    fun accountsLight() = shoot("imap_accounts_tablet_light", false) { ImapShots.Accounts() }

    @Test
    fun accountsDark() = shoot("imap_accounts_tablet_dark", true) { ImapShots.Accounts() }
}

/** A screen tall enough for a long form whole, at the phone's width and at the tablet's. */
private const val IMAP_TALL = 5200
private const val TABLET_TALL = 3600
