//! Update signing. The installer entry of `latest.json` carries an Ed25519
//! signature over its version, URL and SHA-256; the app only installs an
//! update whose signature checks out against the public key built into it
//! (`UPDATE_PUBLIC_KEY` in `apps/vanta/src/update_check.rs`).
//!
//! The private key never lives in the repository: it is read from the
//! `TZT_RIG_UPDATE_KEY` environment variable (a GitHub Actions secret in
//! the release workflow), or from the file `TZT_RIG_UPDATE_KEY_FILE` names.

use ring::signature::{Ed25519KeyPair, KeyPair};
use std::env;

/// The text that is signed for one installer. Must match
/// `update_check::signed_message` in the app.
pub fn signed_message(version: &str, url: &str, sha256: &str) -> String {
    format!(
        "VANTA-update\n{}\n{url}\n{}",
        version.trim().trim_start_matches('v'),
        sha256.to_ascii_lowercase()
    )
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn from_hex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

fn from_base64(s: &str) -> Option<Vec<u8>> {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.bytes().filter(|&c| c != b'=') {
        let v = T.iter().position(|&t| t == c)? as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

/// Accepts the key as hex or base64 of: a 32-byte seed, a 64-byte
/// seed + public key, or a PKCS#8 document (v1 or v2).
pub fn parse_key(text: &str) -> Result<Ed25519KeyPair, String> {
    let compact: String = text.split_whitespace().collect();
    let bytes = from_hex(&compact)
        .or_else(|| from_base64(&compact))
        .ok_or("the update key is neither hex nor base64")?;
    let bad = |_| "the update key is not a valid Ed25519 key".to_string();
    match bytes.len() {
        32 => Ed25519KeyPair::from_seed_unchecked(&bytes).map_err(bad),
        64 => Ed25519KeyPair::from_seed_and_public_key(&bytes[..32], &bytes[32..]).map_err(bad),
        48 if bytes.starts_with(&[0x30, 0x2e]) => {
            Ed25519KeyPair::from_seed_unchecked(&bytes[16..]).map_err(bad)
        }
        _ => Ed25519KeyPair::from_pkcs8_maybe_unchecked(&bytes).map_err(bad),
    }
}

fn load_key() -> Result<Ed25519KeyPair, String> {
    if let Ok(text) = env::var("TZT_RIG_UPDATE_KEY") {
        if !text.trim().is_empty() {
            return parse_key(&text);
        }
    }
    let path = env::var("TZT_RIG_UPDATE_KEY_FILE")
        .map_err(|_| "set TZT_RIG_UPDATE_KEY or TZT_RIG_UPDATE_KEY_FILE".to_string())?;
    let text = std::fs::read_to_string(&path).map_err(|e| format!("cannot read {path}: {e}"))?;
    parse_key(&text)
}

/// Where the app has the key it checks an update with.
const APP_KEY: &str = "apps/vanta/src/update_check.rs";

/// The key in the app's `source` (hex).
fn app_key(source: &str) -> Option<&str> {
    let (_, rest) = source.split_once("const UPDATE_PUBLIC_KEY: &str =")?;
    rest.split('"').nth(1)
}

/// Refuses a key that is not the app's: every VANTA would refuse what it
/// signs.
fn is_the_apps(key: &Ed25519KeyPair, source: &str) -> Result<(), String> {
    let wanted = app_key(source).ok_or_else(|| format!("{APP_KEY}: no UPDATE_PUBLIC_KEY"))?;
    let public = hex(key.public_key().as_ref());
    if public == wanted {
        return Ok(());
    }
    Err(format!(
        "this is not the app's key: its public half is {public}, VANTA checks updates with {wanted} ({APP_KEY})"
    ))
}

pub fn task_update_key() -> Result<(), String> {
    let key = load_key()?;
    println!("{}", hex(key.public_key().as_ref()));
    Ok(())
}

pub fn task_sign_update() -> Result<(), String> {
    let path = env::args()
        .nth(2)
        .ok_or("usage: cargo xtask sign-update <latest.json>")?;
    let text = std::fs::read_to_string(&path).map_err(|e| format!("cannot read {path}: {e}"))?;
    let mut manifest: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))?;
    let version = manifest["version"]
        .as_str()
        .ok_or("manifest has no version")?
        .to_owned();
    let entry = manifest
        .get_mut("platforms")
        .and_then(|p| p.get_mut("windows-x86_64"))
        .ok_or("manifest has no windows-x86_64 entry")?;
    let url = entry["url"].as_str().ok_or("entry has no url")?.to_owned();
    let sha = entry["sha256"]
        .as_str()
        .ok_or("entry has no sha256")?
        .to_owned();
    let key = load_key()?;
    let source = std::fs::read_to_string(crate::project_root().join(APP_KEY))
        .map_err(|e| format!("{APP_KEY}: {e}"))?;
    is_the_apps(&key, &source)?;
    let signature = key.sign(signed_message(&version, &url, &sha).as_bytes());
    entry["signature"] = serde_json::Value::String(hex(signature.as_ref()));
    let out = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
    std::fs::write(&path, out + "\n").map_err(|e| format!("cannot write {path}: {e}"))?;
    println!("signed {path} ({version})");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{UnparsedPublicKey, ED25519};

    #[test]
    fn only_the_apps_own_key_signs() {
        let source = std::fs::read_to_string(crate::project_root().join(APP_KEY)).unwrap();
        let wanted = app_key(&source).expect("the app has its key");
        assert_eq!(from_hex(wanted).map(|k| k.len()), Some(32));
        let key = Ed25519KeyPair::from_seed_unchecked(&[7u8; 32]).unwrap();
        assert!(is_the_apps(&key, &source).is_err());
        let own = format!(
            "const UPDATE_PUBLIC_KEY: &str =\n    \"{}\";",
            hex(key.public_key().as_ref())
        );
        assert!(is_the_apps(&key, &own).is_ok());
    }

    #[test]
    fn all_key_forms_give_the_same_key() {
        let seed = [7u8; 32];
        let pair = Ed25519KeyPair::from_seed_unchecked(&seed).unwrap();
        let public = pair.public_key().as_ref().to_vec();
        let mut v1 = vec![
            0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22,
            0x04, 0x20,
        ];
        v1.extend_from_slice(&seed);
        let mut full = seed.to_vec();
        full.extend_from_slice(&public);
        for text in [hex(&seed), hex(&v1), hex(&full)] {
            let k = parse_key(&text).unwrap();
            assert_eq!(k.public_key().as_ref(), public.as_slice());
        }
    }

    #[test]
    fn a_signature_verifies_only_for_its_own_text() {
        let pair = Ed25519KeyPair::from_seed_unchecked(&[1u8; 32]).unwrap();
        let msg = signed_message("v1.2.3", "https://x/a.exe", "ABCD");
        let sig = pair.sign(msg.as_bytes());
        let key = UnparsedPublicKey::new(&ED25519, pair.public_key().as_ref());
        assert!(key.verify(msg.as_bytes(), sig.as_ref()).is_ok());
        let other = signed_message("1.2.4", "https://x/a.exe", "abcd");
        assert!(key.verify(other.as_bytes(), sig.as_ref()).is_err());
        assert_eq!(msg, signed_message("1.2.3", "https://x/a.exe", "abcd"));
    }
}
