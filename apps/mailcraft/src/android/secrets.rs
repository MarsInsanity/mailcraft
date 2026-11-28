// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The credential store on Android (fork-only; FORK.md): where a password or a refresh token is
//! remembered between runs when the owner wants that, as the desktop's system stores do
//! (`secrets.rs`). Never the mailbox file, the settings or a log.
//!
//! Android has no store of named secrets for an app; it has the Keystore, whose keys never leave
//! it (in the tablet's secure hardware where there is some). So each secret is sealed with an
//! AES-256-GCM key made in the Android Keystore for MailCraft alone, and the sealed bytes (a fresh
//! nonce and the ciphertext with its tag) are kept in a file of the app's private storage, named
//! by a SHA-256 of the secret's key so that not even the key's name is readable there. A file that
//! can't be opened again (the key was lost with a reset of the device's lock) reads as no secret,
//! and the window asks for it again. Upstream's Kotlin app keeps its secrets the same way.

use std::path::PathBuf;
use std::sync::Arc;

use jni::objects::{JByteArray, JObject, JValue};
use jni::{Env, jni_sig, jni_str};
use mailcraft_host::{SecretError, SecretStore};

use crate::android::with_env;

/// The Keystore key's name.
const ALIAS: &str = "mailcraft-secrets";
/// GCM's nonce, as the Keystore makes it.
const NONCE: usize = 12;
/// The longest secret kept (a refresh token is far shorter).
const MOST: usize = 64 * 1024;

/// The store, when the app's private folder for it can be made.
pub fn store() -> Option<Arc<dyn SecretStore>> {
    let dir = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from)?.join("mailcraft").join("sealed");
    std::fs::create_dir_all(&dir).ok()?;
    Some(Arc::new(KeystoreStore { dir }))
}

struct KeystoreStore {
    dir: PathBuf,
}

impl KeystoreStore {
    fn path(&self, key: &str) -> PathBuf {
        let digest = ring::digest::digest(&ring::digest::SHA256, key.as_bytes());
        let name: String = digest.as_ref().iter().map(|b| format!("{b:02x}")).collect();
        self.dir.join(name)
    }
}

impl SecretStore for KeystoreStore {
    fn get(&self, key: &str) -> Option<String> {
        let sealed = std::fs::read(self.path(key)).ok()?;
        let (nonce, body) = (sealed.get(..NONCE)?, sealed.get(NONCE..)?);
        let open = with_env(|env| open(env, nonce, body)).inspect_err(|e| log::warn!("a remembered secret couldn't be opened: {e}")).ok()?;
        String::from_utf8(open).ok()
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), SecretError> {
        if secret.len() > MOST {
            return Err(SecretError::TooLong);
        }
        let (nonce, body) = with_env(|env| seal(env, secret.as_bytes())).map_err(|e| {
            log::warn!("a secret couldn't be sealed: {e}");
            SecretError::Other("Android's Keystore refused to seal it")
        })?;
        let mut sealed = nonce;
        sealed.extend_from_slice(&body);
        let path = self.path(key);
        let part = path.with_extension("part");
        std::fs::write(&part, &sealed).and_then(|()| std::fs::rename(&part, &path)).map_err(|_| SecretError::Refused)
    }

    fn delete(&self, key: &str) {
        let _ = std::fs::remove_file(self.path(key));
    }
}

/// MailCraft's key in the Android Keystore, made the first time.
fn key<'local>(env: &mut Env<'local>) -> jni::errors::Result<JObject<'local>> {
    let kind = env.new_string("AndroidKeyStore")?;
    let store = env
        .call_static_method(
            jni_str!("java/security/KeyStore"),
            jni_str!("getInstance"),
            jni_sig!((java.lang.String) -> java.security.KeyStore),
            &[JValue::Object(&kind)],
        )?
        .l()?;
    env.call_method(&store, jni_str!("load"), jni_sig!("(Ljava/security/KeyStore$LoadStoreParameter;)V"), &[JValue::Object(&JObject::null())])?
        .v()?;
    let alias = env.new_string(ALIAS)?;
    let found = env
        .call_method(
            &store,
            jni_str!("getKey"),
            jni_sig!((java.lang.String, char[]) -> java.security.Key),
            &[JValue::Object(&alias), JValue::Object(&JObject::null())],
        )?
        .l()?;
    if !found.is_null() {
        return Ok(found);
    }
    // KeyGenParameterSpec.Builder(alias, PURPOSE_ENCRYPT | PURPOSE_DECRYPT), GCM, no padding, 256 bits.
    let builder = env.new_object(
        jni_str!("android/security/keystore/KeyGenParameterSpec$Builder"),
        jni_sig!((java.lang.String, int) -> void),
        &[JValue::Object(&alias), JValue::Int(3)],
    )?;
    let gcm = env.new_string("GCM")?;
    let modes = env.new_object_array(1, jni_str!("java/lang/String"), &gcm)?;
    env.call_method(
        &builder,
        jni_str!("setBlockModes"),
        jni_sig!("([Ljava/lang/String;)Landroid/security/keystore/KeyGenParameterSpec$Builder;"),
        &[JValue::Object(&modes)],
    )?;
    let none = env.new_string("NoPadding")?;
    let paddings = env.new_object_array(1, jni_str!("java/lang/String"), &none)?;
    env.call_method(
        &builder,
        jni_str!("setEncryptionPaddings"),
        jni_sig!("([Ljava/lang/String;)Landroid/security/keystore/KeyGenParameterSpec$Builder;"),
        &[JValue::Object(&paddings)],
    )?;
    env.call_method(&builder, jni_str!("setKeySize"), jni_sig!("(I)Landroid/security/keystore/KeyGenParameterSpec$Builder;"), &[JValue::Int(256)])?;
    let spec = env.call_method(&builder, jni_str!("build"), jni_sig!(() -> android.security.keystore.KeyGenParameterSpec), &[])?.l()?;
    let aes = env.new_string("AES")?;
    let generator = env
        .call_static_method(
            jni_str!("javax/crypto/KeyGenerator"),
            jni_str!("getInstance"),
            jni_sig!((java.lang.String, java.lang.String) -> javax.crypto.KeyGenerator),
            &[JValue::Object(&aes), JValue::Object(&kind)],
        )?
        .l()?;
    env.call_method(&generator, jni_str!("init"), jni_sig!((java.security.spec.AlgorithmParameterSpec) -> void), &[JValue::Object(&spec)])?.v()?;
    env.call_method(&generator, jni_str!("generateKey"), jni_sig!(() -> javax.crypto.SecretKey), &[])?.l()
}

/// `Cipher.getInstance("AES/GCM/NoPadding")`.
fn cipher<'local>(env: &mut Env<'local>) -> jni::errors::Result<JObject<'local>> {
    let name = env.new_string("AES/GCM/NoPadding")?;
    env.call_static_method(
        jni_str!("javax/crypto/Cipher"),
        jni_str!("getInstance"),
        jni_sig!((java.lang.String) -> javax.crypto.Cipher),
        &[JValue::Object(&name)],
    )?
    .l()
}

/// Sealed with the Keystore's key: the nonce it chose, and the ciphertext with its tag.
fn seal(env: &mut Env, plain: &[u8]) -> jni::errors::Result<(Vec<u8>, Vec<u8>)> {
    let key = key(env)?;
    let cipher = cipher(env)?;
    // Cipher.ENCRYPT_MODE = 1; the Keystore makes the nonce.
    env.call_method(&cipher, jni_str!("init"), jni_sig!((int, java.security.Key) -> void), &[JValue::Int(1), JValue::Object(&key)])?.v()?;
    let nonce = env.call_method(&cipher, jni_str!("getIV"), jni_sig!(() -> byte[]), &[])?.l()?;
    let nonce = env.convert_byte_array(env.cast_local::<JByteArray>(nonce)?)?;
    let input = env.byte_array_from_slice(plain)?;
    let body = env.call_method(&cipher, jni_str!("doFinal"), jni_sig!((byte[]) -> byte[]), &[JValue::Object(&input)])?.l()?;
    let body = env.convert_byte_array(env.cast_local::<JByteArray>(body)?)?;
    Ok((nonce, body))
}

/// Opened with the Keystore's key: the plaintext, if the tag is right.
fn open(env: &mut Env, nonce: &[u8], body: &[u8]) -> jni::errors::Result<Vec<u8>> {
    let key = key(env)?;
    let cipher = cipher(env)?;
    let iv = env.byte_array_from_slice(nonce)?;
    let spec =
        env.new_object(jni_str!("javax/crypto/spec/GCMParameterSpec"), jni_sig!((int, byte[]) -> void), &[JValue::Int(128), JValue::Object(&iv)])?;
    // Cipher.DECRYPT_MODE = 2.
    env.call_method(
        &cipher,
        jni_str!("init"),
        jni_sig!((int, java.security.Key, java.security.spec.AlgorithmParameterSpec) -> void),
        &[JValue::Int(2), JValue::Object(&key), JValue::Object(&spec)],
    )?
    .v()?;
    let input = env.byte_array_from_slice(body)?;
    let plain = env.call_method(&cipher, jni_str!("doFinal"), jni_sig!((byte[]) -> byte[]), &[JValue::Object(&input)])?.l()?;
    env.convert_byte_array(env.cast_local::<JByteArray>(plain)?)
}
