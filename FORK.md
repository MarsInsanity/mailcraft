# This fork: MailCraft's desktop program on Android tablets, built for Obtainium

`MarsInsanity/mailcraft` is [UCSLabs/mailcraft](https://github.com/UCSLabs/mailcraft) plus what it
takes to run **the desktop program itself** (`apps/mailcraft` and `crates/ui-egui`, the
Outlook-style window with its ribbon, folder pane, message list and reading pane) on an Android
tablet. Each build is published as a GitHub release that [Obtainium](https://github.com/ImranR98/Obtainium)
installs and keeps up to date. It is not upstream's own phone app (`apps/mailcraft-android`,
Kotlin and Compose), which this fork doesn't ship.

On a tablet the window is the desktop's. In a narrow window (a phone-sized split screen, pop-up
or free-form window, under 720 points wide), Mail shows one pane at a time: the message list, the
folders as a drawer over it, and a message filling the window with Back.

## How the fork stays level with upstream

- **`main` never falls behind upstream.** A scheduled task merges `UCSLabs/mailcraft` `main` into this
  fork's `main` every day at 7:15 am Pacific and pushes it, which also starts a new Android build when
  the program changed. GitHub then shows this fork as "N commits ahead" and never "behind".
- **The fork's own files** are new files under names upstream doesn't use:
  - `FORK.md` (this file)
  - `apps/mailcraft-tablet/`: the Gradle project that packages the program as an APK
    (NativeActivity, no Kotlin or Java of its own). It borrows upstream's Gradle wrapper, version
    catalogue, SDK versions and launcher icon from `apps/mailcraft-android`
  - `apps/mailcraft/src/android/`: the program's Android entry and the system's services through
    JNI (the folders, the TLS verifier, the clipboard, opening links, the Keystore-sealed credential
    store, the keyboard's room, Back, file dialogs)
  - `crates/android-entry/`: one macro that exports `android_main`, the name NativeActivity calls
  - `crates/ui-egui/src/mail_view/compact.rs` and `compact_tests.rs`: Mail one pane at a time in a
    narrow window
  - `.github/workflows/fork-android-builds.yml`: builds, signs and releases the APK
  - `.github/workflows/fork-quiet-upstream.yml`: turns off upstream's own workflows in this fork
    (they already run upstream on these commits, and several can't run in a fork); list any you
    want kept in the repository variable `FORK_KEEP_WORKFLOWS`, for example `ci.yml`
- **Small edits to upstream's files**, each marked "fork-only" in a comment. These are the only
  places an upstream merge can conflict:
  - `apps/mailcraft/Cargo.toml`: `rfd` and `arboard` not on Android, eframe without `accesskit`
    there, the Android dependencies, the `android` feature and the `mailcraft_android` library
    target (the same `main.rs` built as a `cdylib`)
  - `apps/mailcraft/src/main.rs`: the clipboard and file dialog modules swapped on Android,
    `mod android`, the window handed the activity, its context registered, no `rfd` message box
  - `apps/mailcraft/src/browser.rs` and `secrets.rs`: Android's way of opening a page, and its
    credential store
  - `crates/ui-egui/src/mail_view.rs`: `mod compact` and the narrow window's early return
  - `Cargo.toml` (the workspace leaves out `apps/mailcraft-tablet`) and `xtask/src/layers.rs` (the
    layer of `crates/android-entry`)

To sync by hand:

```bash
git remote add upstream https://github.com/UCSLabs/mailcraft.git
```

```bash
git fetch upstream main && git checkout main && git merge --no-edit upstream/main && git push origin main
```

## One-time setup

1. **Turn on Actions for the fork.** On the repository's **Actions** tab, choose *I understand my
   workflows, go ahead and enable them*. (GitHub turns workflows off in a new fork.)
2. **Make a signing key and give it to Actions.** Android installs an update only when it is signed
   with the same key as the installed app, so the key is made once and kept. On any computer with
   Java (`keytool`) and the GitHub CLI (`gh`):

   ```bash
   keytool -genkeypair -v -storetype PKCS12 -keystore mailcraft-android.p12 -alias mailcraft -keyalg RSA -keysize 4096 -validity 36500 -dname "CN=MailCraft personal build"
   ```

   ```bash
   base64 < mailcraft-android.p12 | tr -d '\n' | gh secret set ANDROID_UPLOAD_KEYSTORE_BASE64 --repo MarsInsanity/mailcraft
   ```

   ```bash
   gh secret set ANDROID_UPLOAD_KEYSTORE_PASSWORD --repo MarsInsanity/mailcraft
   ```

   ```bash
   gh secret set ANDROID_UPLOAD_KEY_ALIAS --repo MarsInsanity/mailcraft --body mailcraft
   ```

   (The second `gh` command asks for the password you gave `keytool`. Without `gh`, add the same
   three secrets under *Settings › Secrets and variables › Actions › New repository secret*, pasting
   the output of `base64 < mailcraft-android.p12 | tr -d '\n'` for the first. A PKCS12 key has the
   store's password, so `ANDROID_UPLOAD_KEY_PASSWORD` is not needed.) **Keep `mailcraft-android.p12`
   and its password somewhere safe**: with a new key, every installed copy has to be uninstalled
   (losing its local mail) before a build signed with it installs.
3. **Add the app to Obtainium** on the tablet: *Add App*, source URL
   `https://github.com/MarsInsanity/mailcraft`, then *Add*. The defaults work: each release holds one
   APK and is a normal (not pre-) release, and its tag is the APK's own version.

## What a build is

- **The program:** `apps/mailcraft` built for Android (arm64) with `--features android` as the
  library `libmailcraft_android.so`, shown by Android's own NativeActivity, drawn with wgpu
  (Vulkan, or OpenGL ES where there is no Vulkan). The desktop program's settings, mailbox, logs and
  caches live in the app's private storage (the XDG folders point there).
- **Version:** upstream's version from `Cargo.toml` plus the number of commits on `main`, for example
  `0.15.0-b9876`. That is the release's tag and the APK's version name, and the commit number is its
  version code, so every build installs over the one before.
- **What starts one:** a push to `main` that changes the program, the crates it is built from,
  `Cargo.lock` or the build setup; a change only to tests, docs, the MCP server or upstream's phone
  app starts none. Pull requests into `main` are built but not released.
- **Toolchain:** read at build time from upstream's own release workflow
  (`.github/workflows/android.yml`: the Rust version, the Android SDK platform, build tools and NDK,
  cargo-ndk), so an upstream bump is followed without editing anything here. Like upstream's, the job
  that compiles holds no secret, and the job that holds the key compiles nothing (`cargo xtask
  workflows` checks both).
- **Releases:** the newest ten builds are kept and older ones are deleted. Each release says which
  commit it was built from, the signing certificate's SHA-256, and the program's changes since the last.
- **App id:** `work.mailcraft.android`, the one Obtainium already tracks for this fork, so the first
  desktop build replaces the phone app installed before. Accounts don't carry over from it: add
  them again in the desktop program.

## On Android, today

What works is the desktop program: every kind of account it has (IMAP and SMTP, Gmail with an app
password, Microsoft accounts, JMAP, Exchange servers), the calendar, people, tasks, rules,
search, the reading pane and the composer. On top of that, on Android:

- the keyboard on the screen opens when a text field is touched, and the window is laid out above it;
- the system's Back is Escape: it closes a menu or a dialog, and in a narrow window goes back from a
  message to the list;
- copy and paste go through the system's clipboard (text, and the HTML of a message being written);
- links open in the app the system has for them; signing in on a provider's page opens the browser,
  which hands the answer to MailCraft's own loopback address as on a computer (not yet tried on a
  device: switch back to MailCraft once the page says you're signed in);
- passwords and sign-ins the owner asks to remember are sealed by a key in Android's Keystore.

Not yet:

- **Files:** there is no file picker on Android yet, so Attach, Import, Open and Save As answer as
  cancelled, and an attachment can't be opened with another app.
- **Typing:** the keyboard's text arrives as key presses (winit drops its text events), so letters,
  digits, punctuation, swiping and autocorrect work, but emoji and characters with no key of their
  own (accented letters, other scripts) may not arrive.
- **In the background:** no new-mail notifications and no Send/Receive while MailCraft isn't open.
- **Screen readers:** eframe has accessibility on Android only with GameActivity, whose keyboard
  text winit drops, so the Android build has none.
- **Edge to edge:** the APK targets Android 14 (API 34), so that Android 15 and later keep the
  window clear of the status and navigation bars.

## Building it yourself

The SDK pieces of upstream's `docs/android.md` (Android SDK with `platforms;android-36`,
`build-tools;36.0.0` and `ndk;28.2.13676358`, the Rust target `aarch64-linux-android`, cargo-ndk
4.1.2, Java 21), then from the repository's root:

```bash
apps/mailcraft-android/gradlew -p apps/mailcraft-tablet -PversionName=0.0.0-dev -PversionCode=1 :app:assembleRelease
```

The APK is `apps/mailcraft-tablet/app/build/outputs/apk/release/app-release-unsigned.apk`, to sign
with `apksigner` before installing. `-Pmailcraft.abis=x86_64` builds one for an x86_64 emulator.
The narrow window is checked on a computer too: `cargo test -p mailcraft-ui-egui --lib compact_tests`,
or the headless screenshots of `crates/ui-egui/examples/ui_shot.rs` with `{"width": 400}`.

## For agents working on this fork

- Read [`CLAUDE.md`](CLAUDE.md) first: upstream's rules (never crash, mail is private and hostile,
  no vendor assets, clean room, tests in files of their own, no `unsafe`) apply to every change here.
  The Android code reaches the system through the `jni` crate's safe calls only.
- This fork's cloud environment sets up the Android build tools when a session starts: the SDK,
  build tools and NDK (from `dl.google.com`, which it allows), the Rust toolchain and cargo-ndk, all
  at the versions upstream's `android.yml` names. Gradle can't reach `github.com/rustls` there, so
  the environment fetches that one Maven repository with git and a Gradle init script
  (`~/.gradle/init.d/rustls-local.gradle`) points the build at it; nothing of that is in the
  repository. There is no KVM: an x86_64 emulator runs (slowly) with `ANDROID_I_WANT_MY_TCG=yes
  emulator -avd <name> -accel off -no-window -gpu swiftshader_indirect`; most checks are quicker as
  `ui_shot` screenshots and kittest tests on the computer.
- Keep changes to upstream's files few and small, marked "fork-only", and the rest in the fork's own
  files above, so the daily merge stays clean. A fix that upstream would want goes in commits of its
  own that apply to upstream's `main`.
- Never test against a real mailbox: upstream's fakes and stand-ins are there for that.
