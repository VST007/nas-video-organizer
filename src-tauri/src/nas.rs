//! The library on a NAS share. Windows reads it as a normal (mapped) folder.
//! Android talks SMB through the small Kotlin plugin `NasPlugin` (jcifs-ng: SMB1 and SMB2, so old NAS boxes work too).
//! On Android a path is `/<host>/<share>/<folders>/<file>`, e.g. `/192.168.1.2/video/Movies/Heat (1995)/Heat.mkv`.
use vo_core::fsx::Fs;

pub const ANDROID: bool = cfg!(target_os = "android");

/// `\\192.168.1.2\video\x\Movies`, `//host/...` or `smb://host/...` -> `/192.168.1.2/video/x/Movies`.
pub fn unc_to_path(s: &str) -> Option<String> {
    let s = s.trim();
    let rest = s.strip_prefix("smb://").or_else(|| s.strip_prefix(r"\\")).or_else(|| s.strip_prefix("//"))?;
    let parts: Vec<&str> = rest.split(['\\', '/']).filter(|p| !p.is_empty()).collect();
    (parts.len() >= 2).then(|| format!("/{}", parts.join("/")))
}

/// Where scanning starts: the NAS path on Android, the folder itself elsewhere.
pub fn root(folder: &str) -> String {
    if ANDROID {
        unc_to_path(folder).unwrap_or_else(|| folder.trim().to_string())
    } else {
        folder.trim().to_string()
    }
}

/// `smb://user@host/share/...` with each part %-encoded, for VLC. The password is not put in the link:
/// VLC asks for it once and can remember it.
pub fn smb_url(path: &str, user: &str) -> String {
    let enc = |s: &str| {
        s.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
                _ => format!("%{b:02X}"),
            })
            .collect::<String>()
    };
    let parts: Vec<String> = path.split('/').filter(|p| !p.is_empty()).map(enc).collect();
    let user = if user.is_empty() { String::new() } else { format!("{}@", enc(user)) };
    format!("smb://{user}{}", parts.join("/"))
}

#[cfg(not(target_os = "android"))]
pub fn file_system(_app: &tauri::AppHandle, folder: &str) -> Result<Box<dyn Fs>, String> {
    if folder.trim().is_empty() {
        return Err("Choose your movie folder in Settings.".into());
    }
    Ok(Box::new(vo_core::fsx::LocalFs))
}

#[cfg(not(target_os = "android"))]
pub fn plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri::plugin::Builder::new("vonas").build()
}

#[cfg(not(target_os = "android"))]
pub fn play(_app: &tauri::AppHandle, _url: &str) -> Result<(), String> {
    Err("Play through VLC is for Android.".into())
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
pub struct Hosts {
    pub hosts: Vec<String>,
    pub me: String,
}

#[cfg(not(target_os = "android"))]
pub fn hosts(_app: &tauri::AppHandle) -> Result<Hosts, String> {
    Err("The network browser is for Android.".into())
}
#[cfg(not(target_os = "android"))]
pub fn list(_app: &tauri::AppHandle, _path: &str, _user: &str, _pass: &str) -> Result<Vec<String>, String> {
    Err("The network browser is for Android.".into())
}

#[cfg(target_os = "android")]
pub use android::{file_system, hosts, list, play, plugin};

#[cfg(target_os = "android")]
mod android {
    use super::*;
    use base64::Engine;
    use std::path::Path;
    use serde::{Deserialize, Serialize};
    use tauri::plugin::mobile::PluginInvokeError;
    use tauri::plugin::{PluginHandle, TauriPlugin};
    use tauri::{Manager, Wry};
    use vo_core::fsx::Entry;

    /// Handle to the Kotlin plugin (registered at start-up).
    pub struct Nas(PluginHandle<Wry>);

    pub fn plugin() -> TauriPlugin<Wry> {
        tauri::plugin::Builder::new("vonas")
            .setup(|app, api| {
                let h = api.register_android_plugin("com.vst007.videoorganizer", "NasPlugin")?;
                app.manage(Nas(h));
                Ok(())
            })
            .build()
    }

    fn err(e: PluginInvokeError) -> String {
        match e {
            PluginInvokeError::InvokeRejected(r) => r.message.unwrap_or_else(|| "The NAS did not answer.".into()),
            e => e.to_string(),
        }
    }

    pub fn play(app: &tauri::AppHandle, url: &str) -> Result<(), String> {
        #[derive(Serialize)]
        struct A<'a> {
            url: &'a str,
        }
        let nas: &Nas = app.state::<Nas>().inner();
        nas.0.run_mobile_plugin::<serde_json::Value>("play", A { url }).map(|_| ()).map_err(err)
    }

    pub fn hosts(app: &tauri::AppHandle) -> Result<Hosts, String> {
        let nas: &Nas = app.state::<Nas>().inner();
        nas.0.run_mobile_plugin::<Hosts>("hosts", serde_json::json!({})).map_err(err)
    }

    pub fn list(app: &tauri::AppHandle, path: &str, user: &str, pass: &str) -> Result<Vec<String>, String> {
        #[derive(Deserialize)]
        struct L {
            names: Vec<String>,
        }
        let a = Args { path: path.to_string(), user, pass, n: 0, off: 0, data: String::new() };
        let nas: &Nas = app.state::<Nas>().inner();
        nas.0.run_mobile_plugin::<L>("list", a).map(|l| l.names).map_err(err)
    }

    pub struct NasFs {
        h: PluginHandle<Wry>,
        user: String,
        pass: String,
    }

    #[derive(Serialize)]
    struct Args<'a> {
        path: String,
        user: &'a str,
        pass: &'a str,
        n: usize,
        off: u64,
        data: String,
    }

    #[derive(Deserialize)]
    struct Data {
        data: String,
    }
    #[derive(Deserialize)]
    struct Flag {
        ok: bool,
    }

    impl NasFs {
        fn call<T: for<'de> Deserialize<'de>>(&self, cmd: &str, p: &Path, n: usize) -> Result<T, String> {
            self.call_with(cmd, p, n, 0, String::new())
        }
        fn call_with<T: for<'de> Deserialize<'de>>(&self, cmd: &str, p: &Path, n: usize, off: u64, data: String) -> Result<T, String> {
            let a = Args { path: p.to_string_lossy().into_owned(), user: &self.user, pass: &self.pass, n, off, data };
            self.h.run_mobile_plugin(cmd, a).map_err(err)
        }
        fn bytes(r: Result<Data, String>) -> Vec<u8> {
            r.ok().and_then(|h| base64::engine::general_purpose::STANDARD.decode(h.data).ok()).unwrap_or_default()
        }
    }

    impl Fs for NasFs {
        fn walk(&self, root: &Path) -> Result<Vec<Entry>, String> {
            #[derive(Deserialize)]
            struct F {
                p: String,
                s: u64,
                m: u64,
            }
            #[derive(Deserialize)]
            struct W {
                files: Vec<F>,
            }
            let w: W = self.call("walk", root, 0)?;
            Ok(w.files.into_iter().map(|f| Entry { path: root.join(&f.p), size: f.s, modified: f.m }).collect())
        }
        fn head(&self, path: &Path, n: usize) -> Vec<u8> {
            Self::bytes(self.call("head", path, n))
        }
        fn is_dir(&self, path: &Path) -> bool {
            self.call::<Flag>("isDir", path, 0).is_ok_and(|d| d.ok)
        }
        fn read_at(&self, path: &Path, offset: u64, n: usize) -> Vec<u8> {
            Self::bytes(self.call_with("read", path, n, offset, String::new()))
        }
        fn exists(&self, path: &Path) -> bool {
            // When the NAS does not answer, say "taken" so nothing gets written blindly.
            self.call::<Flag>("exists", path, 0).map_or(true, |d| d.ok)
        }
        fn create_new(&self, path: &Path, data: &[u8]) -> Result<(), String> {
            let b64 = base64::engine::general_purpose::STANDARD.encode(data);
            self.call_with::<Flag>("write", path, 0, 0, b64).map(|_| ())
        }
        fn is_file(&self, path: &Path) -> bool {
            self.call::<Flag>("isFile", path, 0).is_ok_and(|d| d.ok)
        }
        fn rename(&self, from: &Path, to: &Path) -> Result<(), String> {
            let to = to.to_string_lossy().into_owned();
            self.call_with::<Flag>("rename", from, 0, 0, to).map(|_| ())
        }
        fn create_dir_all(&self, path: &Path) -> Result<(), String> {
            self.call::<Flag>("mkdirs", path, 0).map(|_| ())
        }
        fn remove_empty_dir(&self, path: &Path) -> bool {
            self.call::<Flag>("rmdirEmpty", path, 0).is_ok_and(|d| d.ok)
        }
        fn read_file(&self, path: &Path) -> Result<Option<Vec<u8>>, String> {
            #[derive(Deserialize)]
            struct F {
                found: bool,
                data: String,
            }
            let f: F = self.call("readFile", path, 0)?;
            if !f.found {
                return Ok(None);
            }
            base64::engine::general_purpose::STANDARD.decode(f.data).map(Some).map_err(|e| e.to_string())
        }
        fn put_app_file(&self, path: &Path, data: &[u8]) -> Result<(), String> {
            if !vo_core::fsx::is_app_file(path) {
                return Err("Not an app file.".into());
            }
            let b64 = base64::engine::general_purpose::STANDARD.encode(data);
            self.call_with::<Flag>("put", path, 0, 0, b64).map(|_| ())
        }
    }

    pub fn file_system(app: &tauri::AppHandle, folder: &str) -> Result<Box<dyn Fs>, String> {
        if unc_to_path(folder).is_none() {
            return Err(r"Enter the movie folder in Settings as \\NAS-address\share\folder, e.g. \\192.168.1.2\video\Movies".into());
        }
        let user = app.state::<crate::App>().settings.lock().unwrap().nas_user.clone();
        let pass = crate::secrets::get("nas_pass").unwrap_or_default();
        let h = app.state::<Nas>().inner().0.clone();
        Ok(Box::new(NasFs { h, user, pass }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paths_and_urls() {
        assert_eq!(unc_to_path(r"\\192.168.1.2\video\Movies\").as_deref(), Some("/192.168.1.2/video/Movies"));
        assert_eq!(unc_to_path("smb://nas/video/TV").as_deref(), Some("/nas/video/TV"));
        assert_eq!(unc_to_path(r"Z:\Movies"), None);
        assert_eq!(unc_to_path(r"\\nas"), None);
        assert_eq!(
            smb_url("/192.168.1.2/video/x/Movies/Heat (1995)/Heat #2.mkv", "me"),
            "smb://me@192.168.1.2/video/x/Movies/Heat%20%281995%29/Heat%20%232.mkv"
        );
    }
}
