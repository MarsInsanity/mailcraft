// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
@file:Suppress("MaxLineLength")

package work.mailcraft.android

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog

/*
 * The password of an IMAP account on screen: the field it is typed in, its row on the Accounts page,
 * and the question that asks for it again when its server turned it down. Never in saved state.
 */

private val Gutter = 16.dp
private val Gap = 12.dp
private val Spinner = 28.dp

/** A password field: dots until the owner asks to see it, nothing learnt by the keyboard. */
@Composable
internal fun PasswordField(texts: Texts, label: String, password: Secret, onChange: (String) -> Unit) {
    // (Not saved with the window's state: a password never goes where the system writes that.)
    var shown by remember { mutableStateOf(false) }
    OutlinedTextField(
        value = password.value,
        onValueChange = onChange,
        modifier = Modifier.fillMaxWidth(),
        label = { Text(label) },
        singleLine = true,
        visualTransformation = if (shown) VisualTransformation.None else PasswordVisualTransformation(),
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, autoCorrectEnabled = false),
        trailingIcon = {
            TextButton(onClick = { shown = !shown }) { Text(if (shown) texts.t("Hide") else texts.t("Show")) }
        },
    )
}

/** An IMAP account's sign-in: its password, and a way to type it again. */
@Composable
internal fun PasswordRow(texts: Texts, account: AccountItem, needed: Boolean, actions: AccountActions) {
    Row(modifier = Modifier.fillMaxWidth().padding(top = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(modifier = Modifier.weight(1f)) {
            Text(texts.t("Password"), style = MaterialTheme.typography.bodyLarge)
            Text(
                if (needed) texts.t("The server didn't accept it: type it again") else texts.t("Signs in with its password (IMAP)"),
                style = MaterialTheme.typography.bodySmall,
                color = if (needed) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        TextButton(onClick = { actions.onPasswordAsk(account) }) { Text(if (needed) texts.t("Type password") else texts.t("Change")) }
    }
}

/** An IMAP account's password, typed again: its server turned the one it had down, or the owner changes it. */
@Composable
internal fun PasswordAgainCard(texts: Texts, state: PasswordAgain, actions: AccountActions) {
    Card(colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainerHigh)) {
        Column(modifier = Modifier.padding(Gutter), verticalArrangement = Arrangement.spacedBy(Gap)) {
            Text(texts.t("Account password"), style = MaterialTheme.typography.titleMedium)
            Text(state.account.email, style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
            Text(
                texts.t("Type the account's password, or a new app password if the old one was taken back. MailCraft checks it with the mail server before it keeps it; until then, mail isn't sent or received for this account if the server turned the old one down."),
                style = MaterialTheme.typography.bodyMedium,
            )
            PasswordField(texts, texts.t("Password or app password"), state.password, actions.onPasswordTyped)
            state.notice?.let { NoticeCard(it.text(texts)) }
            if (state.checking) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Gap)) {
                    CircularProgressIndicator(modifier = Modifier.size(Spinner))
                    Text(texts.t("Checking with the mail server…"), modifier = Modifier.weight(1f))
                }
            }
            Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                TextButton(onClick = actions.onPasswordCancel, enabled = !state.checking) { Text(texts.t("Not now")) }
                TextButton(onClick = actions.onPasswordGive, enabled = !state.checking) { Text(texts.t("Sign in")) }
            }
        }
    }
}

@Composable
internal fun PasswordAgainDialog(texts: Texts, state: PasswordAgain, actions: AccountActions) {
    Dialog(onDismissRequest = { if (!state.checking) actions.onPasswordCancel() }) {
        Box(modifier = Modifier.verticalScroll(rememberScrollState())) { PasswordAgainCard(texts, state, actions) }
    }
}
