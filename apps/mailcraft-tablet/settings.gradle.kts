// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
// The desktop program on Android (fork-only, MarsInsanity/mailcraft; FORK.md): an APK around the
// Rust library `apps/mailcraft` builds with `--features android`, shown by Android's own
// NativeActivity. No Kotlin or Java of ours. The Gradle wrapper and the versions (the Android
// Gradle plugin, rustls-platform-verifier's Kotlin half) are upstream's own, from
// apps/mailcraft-android, so they follow upstream: run `../mailcraft-android/gradlew -p .`.
pluginManagement {
    repositories {
        google {
            content {
                includeGroupByRegex("com\\.android.*")
                includeGroupByRegex("com\\.google\\.android\\.(?!gms).*")
                includeGroupByRegex("com\\.google\\.testing\\.platform.*")
                includeGroupByRegex("androidx.*")
            }
        }
        mavenCentral()
        gradlePluginPortal()
    }
}

dependencyResolutionManagement {
    repositories {
        google {
            content {
                includeGroupByRegex("com\\.android.*")
                includeGroupByRegex("com\\.google\\.android\\.(?!gms).*")
                includeGroupByRegex("androidx.*")
            }
        }
        mavenCentral()
        // rustls-platform-verifier's Kotlin component (the system's trust manager for every TLS
        // connection), published by the project as a Maven repository on GitHub.
        maven("https://github.com/rustls/rustls-platform-verifier/raw/maven-archive/android-release-support/maven/") {
            content { includeGroup("org.rustls") }
        }
    }
    versionCatalogs {
        create("libs") { from(files("../mailcraft-android/gradle/libs.versions.toml")) }
    }
}

rootProject.name = "mailcraft-tablet"
include(":app")
