// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
// The desktop program on Android (fork-only; FORK.md). The APK holds the Rust library that
// `apps/mailcraft` builds as its `mailcraft_android` example with `--features android`, shown by a
// GameActivity (androidx.games, the version android-activity 0.6 is written for), a little Kotlin
// of its own (the file picker's answers, notifications, the keep-alive service), and
// rustls-platform-verifier's Kotlin half.
import org.gradle.api.tasks.Copy

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.android)
}

val repoRoot: File = rootProject.projectDir.resolve("../..").canonicalFile
val upstreamApp: File = repoRoot.resolve("apps/mailcraft-android/app")

// The SDK pieces upstream's Android app is built with (its build.gradle.kts), so a bump there is
// followed here.
val upstreamBuild: String = upstreamApp.resolve("build.gradle.kts").readText()
fun upstream(pattern: String, fallback: String): String = Regex(pattern).find(upstreamBuild)?.groupValues?.get(1) ?: fallback

val appVersion = (findProperty("versionName") as String?) ?: "0.0.0-dev"
// arm64-v8a for a tablet or phone; `-Pmailcraft.abis=arm64-v8a,x86_64` adds an emulator's.
val rustAbis: List<String> = ((findProperty("mailcraft.abis") as String?) ?: "arm64-v8a").split(",").map { it.trim() }.filter { it.isNotEmpty() }
val triples = mapOf("arm64-v8a" to "aarch64-linux-android", "x86_64" to "x86_64-linux-android", "armeabi-v7a" to "armv7-linux-androideabi")
val rustJniLibs = layout.buildDirectory.dir("rustJniLibs")
val iconRes = layout.buildDirectory.dir("generated/iconRes")

android {
    // The app's identity is the one Obtainium already tracks for this fork's releases.
    namespace = "work.mailcraft.tablet"
    compileSdk = upstream("""compileSdk = (\d+)""", "36").toInt()
    ndkVersion = upstream("""ndkVersion = "([^"]+)"""", "28.2.13676358")

    defaultConfig {
        applicationId = "work.mailcraft.android"
        minSdk = 29
        // 34: Android 15 and later draw an app targeting 35 under the status and navigation bars,
        // which the desktop's window doesn't leave room for yet.
        targetSdk = 34
        versionCode = (findProperty("versionCode") as String?)?.toIntOrNull() ?: 1
        versionName = appVersion
        ndk { abiFilters += rustAbis }
    }

    buildTypes {
        release {
            // The verifier's Kotlin half, GameActivity and Platform are called from Rust by name:
            // nothing is shrunk away.
            isMinifyEnabled = false
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    sourceSets {
        getByName("main") {
            jniLibs.srcDir(rustJniLibs)
            res.srcDir(iconRes)
        }
    }

    packaging { jniLibs { useLegacyPackaging = false } }

    lint {
        // The app has no code of its own to lint; the manifest's targetSdk is held on purpose.
        abortOnError = false
        checkReleaseBuilds = false
    }
}

kotlin {
    compilerOptions { jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17) }
}

dependencies {
    implementation(libs.platform.verifier)
    // The Java half of GameActivity: the version android-activity 0.6.1's native half is built for.
    implementation("androidx.games:games-activity:4.4.0")
    // GameActivity's base, and FileProvider (androidx.core) for opening an attachment in another app.
    implementation(libs.androidx.appcompat)
}

// ---- The launcher and notification icons: upstream's own vectors (ATTRIBUTION.md), copied at build time ----

val copyIcon by tasks.registering(Copy::class) {
    from(upstreamApp.resolve("src/main/res")) {
        include(
            "mipmap-anydpi/ic_launcher.xml",
            "drawable/ic_launcher_background.xml",
            "drawable/ic_launcher_foreground.xml",
            "drawable/ic_launcher_monochrome.xml",
            "drawable/ic_notification.xml",
        )
    }
    into(iconRes)
}

// ---- The Rust library ----------------------------------------------------------------------

val cargoTarget: File = System.getenv("CARGO_TARGET_DIR")?.let { File(it) } ?: repoRoot.resolve("target")

val cargoNdkBuild by tasks.registering(Exec::class) {
    group = "rust"
    description = "Builds the desktop program as Android's library (cargo-ndk, apps/mailcraft --example mailcraft_android --features android)."
    workingDir = repoRoot
    val ndk = android.sdkDirectory.resolve("ndk").resolve(android.ndkVersion)
    doFirst { environment("ANDROID_NDK_HOME", ndk.path) }
    environment("CARGO_TARGET_DIR", cargoTarget.path)
    commandLine(
        listOf("cargo", "ndk") + rustAbis.flatMap { listOf("-t", it) } + listOf(
            "--platform", "29",
            "build", "--release", "--locked", "-p", "mailcraft", "--example", "mailcraft_android", "--features", "android",
        ),
    )
    outputs.upToDateWhen { false }
}

val copyRustLibs by tasks.registering(Copy::class) {
    dependsOn(cargoNdkBuild)
    rustAbis.forEach { abi ->
        val triple = triples[abi] ?: throw GradleException("no Rust target for the ABI $abi")
        from(cargoTarget.resolve("$triple/release/examples")) {
            include("libmailcraft_android.so")
            into(abi)
        }
    }
    into(rustJniLibs)
}

// Every task of a build comes after `preBuild`: the icon and the library are in place before
// anything reads the folders they go to.
tasks.named("preBuild") { dependsOn(copyIcon, copyRustLibs) }
