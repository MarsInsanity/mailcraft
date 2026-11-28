// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The entry point Android's NativeActivity calls when the desktop program runs on Android
//! (`apps/mailcraft/src/android/`, FORK.md).
//!
//! `android-activity` (winit's Android backend) starts the program's own thread and calls
//! `android_main` on it, a function it finds by that exact name in the library. Exporting a
//! function under a fixed name is `#[unsafe(no_mangle)]`, which the workspace's
//! `unsafe_code = "forbid"` refuses in the program's own code; as for the JNI entry of the phone
//! binding (`jni::jni_mangle`), the export is written by a macro from another crate. Nothing in
//! it is unsafe beyond the name: the function takes the `AndroidApp` and hands it on.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![no_std]

/// `android_main!(AppType => start)` exports `pub fn android_main(app: AppType)`, which calls
/// `start(app)`. `AppType` is `winit::platform::android::activity::AndroidApp`; `start` is the
/// program's own entry.
#[macro_export]
macro_rules! android_main {
    ($app:ty => $start:path) => {
        /// Called once by `android-activity` on the program's own thread.
        #[unsafe(no_mangle)]
        pub fn android_main(app: $app) {
            $start(app)
        }
    };
}
