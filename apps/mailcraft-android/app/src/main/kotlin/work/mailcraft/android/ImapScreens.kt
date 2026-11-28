// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
@file:OptIn(ExperimentalLayoutApi::class)
@file:Suppress("MaxLineLength")

package work.mailcraft.android

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp

private val Gutter = 16.dp
private val Gap = 12.dp
private val Spinner = 28.dp
private val ChipGap = 8.dp

/** Add Account's other mail account (IMAP and SMTP): the address, the lookup, the details, the check. */
@Composable
internal fun ImapAddAccount(texts: Texts, state: AddAccountState.Imap, actions: AccountActions) {
    when (state.step) {
        ImapStep.Address -> ImapAddress(texts, state.form, actions)
        ImapStep.LookingUp -> Waiting(texts.t("Looking for your mail servers…"), texts.t("Only your address's domain is asked about, never your address or your password."))
        ImapStep.Details -> ImapDetails(texts, state.form, actions)
        ImapStep.Checking -> Waiting(texts.t("Checking your account with its mail servers…"), texts.t("MailCraft signs in to both servers over an encrypted connection before it adds the account."))
    }
}

/** The first face: the address alone, and Connect. */
@Composable
private fun ImapAddress(texts: Texts, form: ImapForm, actions: AccountActions) {
    Text(texts.t("Other mail account"), style = MaterialTheme.typography.titleMedium)
    Text(
        texts.t("Gmail, iCloud, Yahoo, Fastmail, or your own domain's mail, over IMAP and SMTP. Type your address and MailCraft looks for its servers; you check them before anything is sent."),
        style = MaterialTheme.typography.bodyMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
    OutlinedTextField(
        value = form.email,
        onValueChange = { v -> actions.onImap { it.copy(email = v) } },
        modifier = Modifier.fillMaxWidth(),
        label = { Text(texts.t("Email address")) },
        singleLine = true,
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Email, autoCorrectEnabled = false),
    )
    form.notice?.let { NoticeCard(it.text(texts)) }
    Button(onClick = actions.onLookUp, modifier = Modifier.fillMaxWidth()) { Text(texts.t("Connect")) }
    TextButton(onClick = actions.onMicrosoftInstead) { Text(texts.t("Microsoft account instead")) }
}

@Composable
private fun Waiting(what: String, why: String) {
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Gap)) {
        CircularProgressIndicator(modifier = Modifier.size(Spinner))
        Text(what, modifier = Modifier.weight(1f), style = MaterialTheme.typography.bodyLarge)
    }
    Text(why, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
}

/** The second face: the servers found, the user name and the password, for the owner to check and fill in. */
@Composable
private fun ImapDetails(texts: Texts, form: ImapForm, actions: AccountActions) {
    Text(form.service.ifBlank { texts.t("Other mail account") }, style = MaterialTheme.typography.titleMedium)
    Text(form.email, style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
    Text(foundText(texts, form.found), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
    if (form.note.isNotBlank()) InfoCard(form.note)
    Field(texts.t("Your name"), form.name, texts.t("Shown on the mail you send.")) { v -> actions.onImap { it.copy(name = v) } }
    Field(texts.t("User name"), form.username) { v -> actions.onImap { it.copy(username = v) } }
    PasswordField(texts, texts.t("Password or app password"), form.password) { v -> actions.onImap { it.copy(password = Secret(v)) } }
    ServerSection(texts, texts.t("Incoming mail (IMAP)"), form.incoming) { change -> actions.onImap { it.copy(incoming = change(it.incoming)) } }
    ServerSection(texts, texts.t("Outgoing mail (SMTP)"), form.outgoing) { change -> actions.onImap { it.copy(outgoing = change(it.outgoing)) } }
    if (form.outside.isNotEmpty()) OutsideCard(texts, form, actions)
    KeepOnPhone(
        texts,
        form.keep,
        onSpan = { span -> actions.onImap { it.copy(keep = it.keep.copy(span = span)) } },
        onStorage = { mb -> actions.onImap { it.copy(keep = it.keep.copy(storageMb = mb)) } },
    )
    form.notice?.let { NoticeCard(it.text(texts)) }
    Button(onClick = actions.onConnectImap, modifier = Modifier.fillMaxWidth()) { Text(texts.t("Connect")) }
    OutlinedButton(onClick = actions.onBackToAddress, modifier = Modifier.fillMaxWidth()) { Text(texts.t("Use another address")) }
}

private fun foundText(texts: Texts, found: Found): String = when (found) {
    Found.Known -> texts.t("MailCraft knows this provider's servers.")
    Found.Published -> texts.t("Found in what your domain publishes for mail programs. Check them before you connect.")
    Found.Guessed -> texts.t("These are the usual server names for your domain. Check them with your mail provider.")
}

@Composable
private fun Field(label: String, value: String, help: String? = null, number: Boolean = false, onChange: (String) -> Unit) {
    OutlinedTextField(
        value = value,
        onValueChange = onChange,
        modifier = Modifier.fillMaxWidth(),
        label = { Text(label) },
        supportingText = if (help != null) {
            { Text(help) }
        } else {
            null
        },
        singleLine = true,
        keyboardOptions = KeyboardOptions(keyboardType = if (number) KeyboardType.Number else KeyboardType.Text, autoCorrectEnabled = false),
    )
}

/** One server: its name, its port and its encryption (SSL/TLS or STARTTLS: never none). */
@Composable
private fun ServerSection(texts: Texts, title: String, server: ServerFields, onChange: ((ServerFields) -> ServerFields) -> Unit) {
    Text(title, style = MaterialTheme.typography.titleSmall)
    Field(texts.t("Server"), server.host) { v -> onChange { it.copy(host = v) } }
    Field(texts.t("Port"), server.port, texts.t("Leave empty for the usual one."), number = true) { v -> onChange { it.copy(port = v) } }
    Text(texts.t("Encryption"), style = MaterialTheme.typography.bodyLarge)
    FlowRow(horizontalArrangement = Arrangement.spacedBy(ChipGap)) {
        Encryption.entries.forEach { e ->
            FilterChip(selected = server.encryption == e, onClick = { onChange { it.copy(encryption = e) } }, label = { Text(e.label(texts)) })
        }
    }
}

/** Found servers outside the address's own domain: named, and the password goes there only on the owner's yes. */
@Composable
private fun OutsideCard(texts: Texts, form: ImapForm, actions: AccountActions) {
    Card(colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.tertiaryContainer)) {
        Column(modifier = Modifier.padding(Gutter), verticalArrangement = Arrangement.spacedBy(Gap)) {
            Text(
                texts.t("These servers aren't in your address's own domain: {hosts}. Your password goes to them only if you say so.").replace("{hosts}", form.outside.joinToString(", ")),
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onTertiaryContainer,
            )
            Row(verticalAlignment = Alignment.CenterVertically) {
                Checkbox(checked = form.outsideConfirmed, onCheckedChange = { yes -> actions.onImap { it.copy(outsideConfirmed = yes) } })
                Text(texts.t("Send my password to these servers"), color = MaterialTheme.colorScheme.onTertiaryContainer)
            }
        }
    }
}

@Composable
private fun InfoCard(text: String) {
    Card(colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.secondaryContainer)) {
        Text(text, modifier = Modifier.padding(Gutter), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSecondaryContainer)
    }
}
