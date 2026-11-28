# This fork: MailCraft for Android tablets, built for Obtainium

`MarsInsanity/mailcraft` is [UCSLabs/mailcraft](https://github.com/UCSLabs/mailcraft) plus a few
fork-only files that build the Android app (`apps/mailcraft-android`) on GitHub Actions and publish
each build as a GitHub release, which [Obtainium](https://github.com/ImranR98/Obtainium) installs and
updates on the tablet.

The app itself is upstream's: the same code, features, bugs and fixes. Upstream already lays it out
for both sizes by the window's own width, so a phone-sized window (split screen, a pop-up or
free-form window) gets the phone layout: bottom tabs and one pane below 840 dp, a navigation rail and
the list beside the message from 840 dp.

## How the fork stays level with upstream

- **`main` never falls behind upstream.** A scheduled task merges `UCSLabs/mailcraft` `main` into this
  fork's `main` every day at 7:15 am Pacific and pushes it, which also starts a new Android build when
  the app changed. GitHub then shows this fork as "N commits ahead" and never "behind".
- **Fork-only files never collide with upstream's.** They are new files under names upstream
  doesn't use, so an upstream merge never conflicts with them:
  - `FORK.md` (this file)
  - `.github/workflows/fork-android-builds.yml`: builds, signs and releases the APK
  - `.github/workflows/fork-quiet-upstream.yml`: turns off upstream's own workflows in this fork (they
    already run upstream on these commits, and several can't run in a fork); list any you want kept in
    the repository variable `FORK_KEEP_WORKFLOWS`, for example `ci.yml`
- **Changes to upstream's code are meant to go upstream.** A fix made here (to the app, a crate, a
  doc) follows upstream's rules in [`CLAUDE.md`](CLAUDE.md) and [`CONTRIBUTING.md`](CONTRIBUTING.md),
  sits in commits of its own that apply cleanly to upstream's `main`, and can be offered upstream as a
  pull request. Once upstream has it, the daily merge brings it back and the fork carries no
  difference for it.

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
   and its password somewhere safe**, such as a password manager: with a new key, every installed
   copy has to be uninstalled (losing its local mail) before a build signed with it installs.
3. **Make the first build.** *Actions › Fork: Android builds › Run workflow* on `main`, or wait for
   the next push to `main` that changes the app. A build takes about 30–60 minutes the first time and
   less afterwards (the Rust and Gradle caches are kept).
4. **Add the app to Obtainium** on the tablet: *Add App*, source URL
   `https://github.com/MarsInsanity/mailcraft`, then *Add*. The defaults work: each release holds one
   APK and is a normal (not pre-) release, and its tag is the APK's own version. Obtainium checks for
   updates on its own schedule; a GitHub token in Obtainium's settings avoids GitHub's limit on
   anonymous checks.

## What a build is

- **Version:** upstream's version from `Cargo.toml` plus the number of commits on `main`, for example
  `0.15.0-b9876`. That is the release's tag and the APK's version name, and the commit number is its
  version code, so every build installs over the one before.
- **What starts one:** a push to `main` that changes the app, the Rust crates it is built from,
  `Cargo.lock` or the build setup; a change only to tests, docs, the desktop interface or the MCP
  server starts none. Pull requests into `main` are built but not released.
- **Toolchain:** read at build time from upstream's own release workflow
  (`.github/workflows/android.yml`: the Rust version, the Android SDK platform, build tools and NDK,
  cargo-ndk), so an upstream bump is followed without editing anything here. Like upstream's, the job
  that compiles holds no secret, and the job that holds the key compiles nothing (`cargo xtask
  workflows` checks both).
- **Releases:** the newest ten builds are kept and older ones are deleted. Each release says which
  commit it was built from, the signing certificate's SHA-256, and the app's changes since the last.
- **App id:** `work.mailcraft.android`, as upstream's. An APK upstream signs can't be installed over
  this one, or beside it.

## Where the Android app stands upstream

Upstream's Android app is still under way and not in an upstream release yet
([`ROADMAP.md`](ROADMAP.md), [`docs/android.md`](docs/android.md)). Most important for daily use:
**it adds Microsoft accounts (Outlook.com, Microsoft 365) only for now**. The desktop program's
Gmail, IMAP, JMAP and Exchange accounts are not offered on Android yet.

## For agents working on this fork

- Read [`CLAUDE.md`](CLAUDE.md) first: upstream's rules (never crash, mail is private and hostile,
  no vendor assets, clean room, tests in files of their own) apply to every change here.
- This fork's cloud environment sets up the Android build tools when a session starts: the SDK,
  build tools and NDK (from `dl.google.com`, which it allows), the Rust toolchain and cargo-ndk, all
  at the versions upstream's `android.yml` names, and `apps/mailcraft-android/local.properties`.
  Gradle can't reach `github.com/rustls` there, so the environment fetches that one Maven repository
  with git and a Gradle init script (`~/.gradle/init.d/rustls-local.gradle`) points the build at it;
  nothing of that is in the repository. Then `./gradlew :app:assembleRelease` or, for the full
  check, `cargo xtask mobile` (debug and release builds, Android Lint and detekt as errors, unit and
  screenshot tests, licences) from `apps/mailcraft-android`; see [`docs/android.md`](docs/android.md).
  There is no emulator (no KVM): a behaviour on a device is checked with screenshot tests, or on the
  owner's tablet with a build from Actions.
- Keep a fix to upstream's code in commits that apply cleanly to upstream's `main`, with upstream's
  release-note and progress-log fragments, so it can be offered upstream as it is. Keep anything that
  only this fork needs in the fork-only files above.
- Never test against a real mailbox: upstream's fakes and stand-ins are there for that.
