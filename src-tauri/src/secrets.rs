//! API keys and passwords: Windows Credential Manager (encrypted for this Windows user),
//! or on Android the Android Keystore (encrypted for this app). Never written to a plain file or a log.
const SERVICE: &str = "VideoOrganizer";

#[cfg(not(target_os = "android"))]
use keyring::Entry;

#[cfg(target_os = "android")]
use keyring_core::Entry;

#[cfg(target_os = "android")]
fn init() -> Result<(), String> {
    static STORE: std::sync::OnceLock<Result<(), String>> = std::sync::OnceLock::new();
    STORE
        .get_or_init(|| {
            let s = android_native_keyring_store::Store::new().map_err(|e| format!("Android Keystore is not available: {e}"))?;
            keyring_core::set_default_store(s);
            Ok(())
        })
        .clone()
}
#[cfg(not(target_os = "android"))]
fn init() -> Result<(), String> {
    Ok(())
}

fn entry(name: &str) -> Result<Entry, String> {
    init()?;
    Entry::new(SERVICE, name).map_err(|e| e.to_string())
}
pub fn get(name: &str) -> Option<String> {
    entry(name).ok()?.get_password().ok().filter(|s| !s.is_empty())
}
pub fn set(name: &str, value: &str) -> Result<(), String> {
    entry(name)?.set_password(value).map_err(|e| format!("Cannot store the secret: {e}"))
}
pub fn delete(name: &str) {
    if let Ok(e) = entry(name) {
        let _ = e.delete_credential();
    }
}
