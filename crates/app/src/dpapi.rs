// Chiffrement des secrets par Windows (DPAPI) : lié à la session de l'utilisateur, illisible ailleurs.
// Lit aussi le format de safeStorage d'Electron, pour reprendre les secrets de l'ancienne application.
use std::path::Path;

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData};
use windows::core::PCWSTR;

fn blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 }
}

fn take(output: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    if output.pbData.is_null() {
        return Vec::new();
    }
    // SAFETY : DPAPI alloue ce tampon de cbData octets, libéré juste après la copie.
    let bytes = unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) }.to_vec();
    unsafe {
        let _ = LocalFree(Some(HLOCAL(output.pbData as _)));
    }
    bytes
}

pub fn protect(data: &[u8]) -> anyhow::Result<Vec<u8>> {
    let input = blob(data);
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe { CryptProtectData(&input, PCWSTR::null(), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut output) }
        .map_err(|error| anyhow::anyhow!("chiffrement Windows impossible : {error}"))?;
    Ok(take(output))
}

pub fn unprotect(data: &[u8]) -> anyhow::Result<Vec<u8>> {
    let input = blob(data);
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe { CryptUnprotectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut output) }
        .map_err(|error| anyhow::anyhow!("déchiffrement Windows impossible : {error}"))?;
    Ok(take(output))
}

/// Déchiffre une valeur de safeStorage (Electron sous Windows) : clé AES protégée par DPAPI dans
/// « Local State », puis « v10 » + nonce de 12 octets + texte chiffré en AES-256-GCM.
pub fn electron_decrypt(local_state: &Path, encrypted: &[u8]) -> anyhow::Result<Vec<u8>> {
    let state: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(local_state)?)?;
    let encoded = state["os_crypt"]["encrypted_key"].as_str().ok_or_else(|| anyhow::anyhow!("clé d'Electron absente"))?;
    let wrapped = B64.decode(encoded)?;
    let wrapped = wrapped.strip_prefix(b"DPAPI").ok_or_else(|| anyhow::anyhow!("clé d'Electron inattendue"))?;
    let key = unprotect(wrapped)?;
    if key.len() != 32 {
        anyhow::bail!("clé d'Electron de taille inattendue");
    }
    let payload = encrypted.strip_prefix(b"v10").ok_or_else(|| anyhow::anyhow!("format de safeStorage inattendu"))?;
    if payload.len() < 12 + 16 {
        anyhow::bail!("données de safeStorage tronquées");
    }
    let (nonce, ciphertext) = payload.split_at(12);
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|_| anyhow::anyhow!("clé AES invalide"))?;
    cipher.decrypt(Nonce::from_slice(nonce), ciphertext).map_err(|_| anyhow::anyhow!("secrets d'Electron illisibles"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chiffre_et_dechiffre_avec_la_session_windows() {
        let secret = b"cle-de-test";
        let sealed = protect(secret).unwrap();
        assert_ne!(sealed.as_slice(), secret);
        assert_eq!(unprotect(&sealed).unwrap(), secret);
    }

    #[test]
    fn relit_le_format_de_safestorage() {
        // Reproduit ce qu'écrit Electron : clé AES protégée par DPAPI, données en v10 + AES-GCM.
        let dir = std::env::temp_dir().join(format!("obscontrol-dpapi-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let key = [7u8; 32];
        let mut wrapped = b"DPAPI".to_vec();
        wrapped.extend(protect(&key).unwrap());
        let state = serde_json::json!({ "os_crypt": { "encrypted_key": B64.encode(&wrapped) } });
        let local_state = dir.join("Local State");
        std::fs::write(&local_state, state.to_string()).unwrap();

        let cipher = Aes256Gcm::new_from_slice(&key).unwrap();
        let nonce = [3u8; 12];
        let mut sealed = b"v10".to_vec();
        sealed.extend_from_slice(&nonce);
        sealed.extend(cipher.encrypt(Nonce::from_slice(&nonce), b"{\"anthropicKey\":\"x\"}".as_ref()).unwrap());

        let plain = electron_decrypt(&local_state, &sealed).unwrap();
        assert_eq!(plain, b"{\"anthropicKey\":\"x\"}");
        std::fs::remove_dir_all(&dir).ok();
    }
}
