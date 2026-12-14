mod nas;
mod secrets;

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::{Manager, State};
use vo_core::{dups, junk, mkv, organize, subs, tmdb, watched, Movie};

type R<T> = Result<T, String>;

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    folder: String,
    tv_folder: String,
    os_user: String,
    plain_srt: bool,
    /// NAS user name (Android; the password is a secret).
    nas_user: String,
    watched: HashSet<String>,
    /// Watched marks with times (shared with the other device through a file on the NAS).
    marks: watched::Marks,
}

impl Settings {
    /// Older settings had only the `watched` list: give those marks time 0.
    fn migrated(mut self) -> Self {
        for k in &self.watched {
            self.marks.entry(k.clone()).or_insert(watched::Mark { w: true, t: 0 });
        }
        self.watched = self.marks.iter().filter(|(_, m)| m.w).map(|(k, _)| k.clone()).collect();
        self
    }
}

struct App {
    dir: PathBuf,
    settings: Mutex<Settings>,
    cache: Mutex<HashMap<String, Option<tmdb::Info>>>,
    /// "path|size|modified" -> mkv track languages
    tracks: Mutex<HashMap<String, mkv::Tracks>>,
    /// Batches moved to _Duplicates, newest last (for Undo).
    undo: Mutex<Vec<Vec<dups::Moved>>>,
    /// Organize batches, newest last (for Undo).
    org_undo: Mutex<Vec<Vec<dups::Moved>>>,
    /// Clean-up batches moved to _Junk, newest last (for Undo).
    junk_undo: Mutex<Vec<Vec<dups::Moved>>>,
}

/// Undo keeps the last 20 batches.
const UNDO_KEEP: usize = 20;
/// Adds a batch to an undo history, trims it and saves it. Returns the new length.
fn push_undo(dir: &Path, file: &str, u: &mut Vec<Vec<dups::Moved>>, batch: Vec<dups::Moved>) -> usize {
    if !batch.is_empty() {
        u.push(batch);
        let extra = u.len().saturating_sub(UNDO_KEEP);
        u.drain(..extra);
        save_json(dir, file, &*u);
    }
    u.len()
}

fn save_json<T: Serialize>(dir: &Path, name: &str, v: &T) {
    if let Ok(s) = serde_json::to_string(v) {
        let _ = std::fs::write(dir.join(name), s);
    }
}
fn load_json<T: Default + for<'a> Deserialize<'a>>(dir: &Path, name: &str) -> T {
    std::fs::read_to_string(dir.join(name)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}
fn blocking<T: Send + 'static>(f: impl FnOnce() -> R<T> + Send + 'static) -> impl std::future::Future<Output = R<T>> {
    async move { tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())? }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Snapshot {
    folder: String,
    tv_folder: String,
    os_user: String,
    plain_srt: bool,
    has_tmdb: bool,
    has_os_key: bool,
    has_os_pass: bool,
    nas_user: String,
    has_nas_pass: bool,
    /// "android", "windows" or "linux"
    platform: &'static str,
    /// e.g. "0.1.0 (build 26)"; the build number is the GitHub Actions run.
    version: String,
    watched: Vec<String>,
    undo_count: usize,
    org_undo_count: usize,
    junk_undo_count: usize,
}

#[tauri::command]
fn snapshot(app: State<App>) -> Snapshot {
    let s = app.settings.lock().unwrap();
    Snapshot {
        folder: s.folder.clone(),
        tv_folder: s.tv_folder.clone(),
        plain_srt: s.plain_srt,
        os_user: s.os_user.clone(),
        has_tmdb: secrets::get("tmdb_key").is_some(),
        has_os_key: secrets::get("os_key").is_some(),
        has_os_pass: secrets::get("os_pass").is_some(),
        nas_user: s.nas_user.clone(),
        has_nas_pass: secrets::get("nas_pass").is_some(),
        platform: std::env::consts::OS,
        version: format!("{} (build {})", env!("CARGO_PKG_VERSION"), option_env!("VO_BUILD").unwrap_or("local")),
        watched: s.watched.iter().cloned().collect(),
        undo_count: app.undo.lock().unwrap().len(),
        org_undo_count: app.org_undo.lock().unwrap().len(),
        junk_undo_count: app.junk_undo.lock().unwrap().len(),
    }
}

/// Empty secret fields keep what is stored. Secrets go to Windows Credential Manager / Android Keystore, never to a file.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
fn save_settings(
    app: State<App>, folder: String, tv_folder: String, os_user: String, plain_srt: bool, tmdb_key: String, os_key: String, os_pass: String,
    nas_user: Option<String>, nas_pass: Option<String>,
) -> R<()> {
    let nas_pass = nas_pass.unwrap_or_default();
    for (name, v) in [("tmdb_key", &tmdb_key), ("os_key", &os_key), ("os_pass", &os_pass), ("nas_pass", &nas_pass)] {
        if !v.trim().is_empty() {
            secrets::set(name, v.trim())?;
        }
    }
    let mut s = app.settings.lock().unwrap();
    s.folder = folder.trim().to_string();
    s.tv_folder = tv_folder.trim().to_string();
    s.plain_srt = plain_srt;
    s.os_user = os_user.trim().to_string();
    if let Some(u) = nas_user {
        s.nas_user = u.trim().to_string();
    }
    save_json(&app.dir, "settings.json", &*s);
    Ok(())
}

#[tauri::command]
fn forget_secrets() {
    for n in ["tmdb_key", "os_key", "os_pass", "nas_pass"] {
        secrets::delete(n);
    }
}

#[derive(Serialize, Deserialize, Default)]
struct Library {
    items: Vec<Movie>,
    note: String,
}

/// The last scan, shown at once while a new scan runs (a NAS over Wi-Fi takes a while).
#[tauri::command]
fn cached_library(app: State<App>) -> Library {
    load_json(&app.dir, "library.json")
}

/// Movies from the movie folder; TV series from both folders.
#[tauri::command]
async fn scan_library(app: State<'_, App>, handle: tauri::AppHandle) -> R<Library> {
    let (folder, tv) = {
        let s = app.settings.lock().unwrap();
        (s.folder.clone(), s.tv_folder.clone())
    };
    let fs = nas::file_system(&handle, &folder)?;
    let lib = blocking(move || {
        let mut roots = vec![PathBuf::from(nas::root(&folder))];
        let mut note = String::new();
        let mut items = vo_core::scan_in(&*fs, &roots[0])?;
        if !tv.is_empty() {
            let t = PathBuf::from(nas::root(&tv));
            if fs.is_dir(&t) {
                roots.push(t);
            } else {
                note = format!("TV folder not found: {tv}");
            }
        }
        let r: Vec<&Path> = roots.iter().map(|p| p.as_path()).collect();
        items.extend(vo_core::scan_tv_in(&*fs, &r)?);
        Ok(Library { items, note })
    })
    .await?;
    save_json(&app.dir, "library.json", &lib);
    Ok(lib)
}

#[tauri::command]
async fn movie_info(app: State<'_, App>, key: String, title: String, year: String, kind: String) -> R<Option<tmdb::Info>> {
    if let Some(hit) = app.cache.lock().unwrap().get(&key) {
        return Ok(hit.clone());
    }
    let api = secrets::get("tmdb_key").ok_or("Add your TMDB API key in Settings.")?;
    let found = blocking(move || tmdb::lookup(&api, &title, &year, kind == "tv")).await?;
    let mut c = app.cache.lock().unwrap();
    c.insert(key, found.clone());
    if c.len() % 25 == 0 {
        save_json(&app.dir, "cache.json", &*c);
    }
    Ok(found)
}

/// Writes the TMDB cache (movie_info saves only every 25 new entries).
#[tauri::command]
fn save_cache(app: State<App>) {
    save_json(&app.dir, "cache.json", &*app.cache.lock().unwrap());
}

#[tauri::command]
async fn poster(app: State<'_, App>, tid: u64, path: String) -> R<String> {
    let file = app.dir.join("posters").join(format!("{tid}.txt"));
    if let Ok(s) = std::fs::read_to_string(&file) {
        return Ok(s);
    }
    let url = blocking(move || tmdb::poster_data_url(&path)).await?;
    let _ = std::fs::create_dir_all(file.parent().unwrap());
    let _ = std::fs::write(&file, &url);
    Ok(url)
}

#[tauri::command]
fn toggle_watched(app: State<App>, key: String) -> bool {
    let mut s = app.settings.lock().unwrap();
    let now = !s.watched.remove(&key);
    if now {
        s.watched.insert(key.clone());
    }
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    s.marks.insert(key, watched::Mark { w: now, t });
    save_json(&app.dir, "settings.json", &*s);
    now
}

/// Network browser (Android): SMB devices on the Wi-Fi.
#[tauri::command]
async fn nas_hosts(handle: tauri::AppHandle) -> R<nas::Hosts> {
    blocking(move || nas::hosts(&handle)).await
}

/// Network browser (Android): shares of "/host", or folders of "/host/share/...".
/// An empty password uses the saved one (the user may not have saved Settings yet).
#[tauri::command]
async fn nas_list(handle: tauri::AppHandle, path: String, user: String, pass: String) -> R<Vec<String>> {
    let pass = if pass.is_empty() && !user.is_empty() { secrets::get("nas_pass").unwrap_or_default() } else { pass };
    blocking(move || nas::list(&handle, &path, &user, &pass)).await
}

/// Merges watched marks with the shared file in the movie folder (NAS) and returns the watched keys.
#[tauri::command]
async fn sync_watched(app: State<'_, App>, handle: tauri::AppHandle) -> R<Vec<String>> {
    let (folder, marks) = {
        let s = app.settings.lock().unwrap();
        (s.folder.clone(), s.marks.clone())
    };
    let fs = nas::file_system(&handle, &folder)?;
    let all = blocking(move || watched::sync(&*fs, Path::new(&nas::root(&folder)), &marks)).await?;
    let mut s = app.settings.lock().unwrap();
    // keep marks made while the NAS was busy
    s.marks = watched::merge(&all, &s.marks);
    s.watched = s.marks.iter().filter(|(_, m)| m.w).map(|(k, _)| k.clone()).collect();
    save_json(&app.dir, "settings.json", &*s);
    Ok(s.watched.iter().cloned().collect())
}

#[tauri::command]
async fn download_sub(app: State<'_, App>, handle: tauri::AppHandle, path: String, tid: u64) -> R<String> {
    let (user, plain, folder) = {
        let s = app.settings.lock().unwrap();
        (s.os_user.clone(), s.plain_srt, s.folder.clone())
    };
    let fs = nas::file_system(&handle, &folder)?;
    let (key, pass) = (secrets::get("os_key"), secrets::get("os_pass"));
    let (Some(key), Some(pass)) = (key, pass) else { return Err("Add your OpenSubtitles API key, user name and password in Settings.".into()) };
    if user.is_empty() {
        return Err("Add your OpenSubtitles user name in Settings.".into());
    }
    blocking(move || {
        let base = Path::new(&path).with_extension("");
        let saved = subs::download_bulgarian_in(&*fs, &subs::OsAuth { api_key: &key, user: &user, pass: &pass }, tid, &base, plain)?;
        Ok(saved.file_name().unwrap_or_default().to_string_lossy().into_owned())
    })
    .await
}

/// Track cache (tracks2: with codec, channels and flags).
const TRACKS_FILE: &str = "tracks2.json";

/// Audio and subtitle tracks inside .mkv files (cached by path, size and date).
#[tauri::command]
async fn track_info(app: State<'_, App>, handle: tauri::AppHandle, files: Vec<(String, u64, u64)>) -> R<HashMap<String, mkv::Tracks>> {
    let key = |(p, s, m): &(String, u64, u64)| format!("{p}|{s}|{m}");
    let mut out = HashMap::new();
    let folder = app.settings.lock().unwrap().folder.clone();
    let fs = nas::file_system(&handle, &folder)?;
    let mut todo = Vec::new();
    {
        let c = app.tracks.lock().unwrap();
        for f in files {
            match c.get(&key(&f)) {
                Some(t) => {
                    out.insert(f.0, t.clone());
                }
                None => todo.push(f),
            }
        }
    }
    if todo.is_empty() {
        return Ok(out);
    }
    // 4 at a time: on a NAS each file is one or two network reads.
    let found = blocking(move || {
        let fs = &*fs;
        let chunks: Vec<_> = todo.chunks(todo.len().div_ceil(4).max(1)).map(|c| c.to_vec()).collect();
        Ok(std::thread::scope(|sc| {
            let hs: Vec<_> = chunks
                .into_iter()
                .map(|c| sc.spawn(move || c.into_iter().map(|f| { let t = mkv::tracks_in(fs, Path::new(&f.0)); (f, t) }).collect::<Vec<_>>()))
                .collect();
            hs.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect::<Vec<_>>()
        }))
    })
    .await?;
    let mut c = app.tracks.lock().unwrap();
    for (f, t) in found {
        // Unreadable (e.g. the NAS did not answer): show nothing now, try again next time.
        let Some(t) = t else { continue };
        c.insert(key(&f), t.clone());
        out.insert(f.0, t);
    }
    save_json(&app.dir, TRACKS_FILE, &*c);
    Ok(out)
}

type Place = (Box<dyn vo_core::fsx::Fs>, String, String);

/// The library's file system (local/mapped folder, or the NAS on Android) and the movie + TV folder settings.
fn place(app: &App, handle: &tauri::AppHandle) -> R<Place> {
    let (folder, tv) = {
        let s = app.settings.lock().unwrap();
        (s.folder.clone(), s.tv_folder.clone())
    };
    Ok((nas::file_system(handle, &folder)?, folder, tv))
}

/// Movie folder plus the TV folder when it exists (asks the file system: call inside `blocking`).
fn roots_in(fs: &dyn vo_core::fsx::Fs, folder: &str, tv: &str) -> R<Vec<PathBuf>> {
    let m = PathBuf::from(nas::root(folder));
    if !fs.is_dir(&m) {
        return Err(format!("Folder not found: {folder}"));
    }
    let mut r = vec![m];
    if !tv.is_empty() {
        let t = PathBuf::from(nas::root(tv));
        if fs.is_dir(&t) {
            r.push(t);
        }
    }
    Ok(r)
}
fn refs(r: &[PathBuf]) -> Vec<&Path> {
    r.iter().map(|p| p.as_path()).collect()
}

#[tauri::command]
async fn find_duplicates(app: State<'_, App>, handle: tauri::AppHandle, prefer1080: bool) -> R<Vec<dups::Group>> {
    let (fs, folder, tv) = place(&app, &handle)?;
    blocking(move || {
        let r = roots_in(&*fs, &folder, &tv)?;
        dups::find_duplicates(&*fs, &r[0], prefer1080)
    })
    .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MoveResult {
    moved: usize,
    errors: Vec<String>,
    undo_count: usize,
}

/// Moves extra copies to `_Duplicates` (never deletes). Each call is one Undo step.
#[tauri::command]
async fn move_duplicates(app: State<'_, App>, handle: tauri::AppHandle, plans: Vec<dups::Plan>) -> R<MoveResult> {
    let (fs, folder, tv) = place(&app, &handle)?;
    let (done, errors) = blocking(move || {
        let r = roots_in(&*fs, &folder, &tv)?;
        Ok(dups::move_extras(&*fs, &r[0], &plans))
    })
    .await?;
    let moved = done.len();
    let undo_count = push_undo(&app.dir, "undo.json", &mut app.undo.lock().unwrap(), done);
    Ok(MoveResult { moved, errors, undo_count })
}

/// Moves the last batch back from `_Duplicates`.
#[tauri::command]
async fn undo_duplicates(app: State<'_, App>, handle: tauri::AppHandle) -> R<MoveResult> {
    let (fs, _, _) = place(&app, &handle)?;
    let Some(batch) = app.undo.lock().unwrap().last().cloned() else { return Err("Nothing to undo.".into()) };
    let (moved, errors) = blocking(move || Ok(dups::undo(&*fs, &batch))).await?;
    let mut u = app.undo.lock().unwrap();
    u.pop();
    save_json(&app.dir, "undo.json", &*u);
    Ok(MoveResult { moved, errors, undo_count: u.len() })
}

/// What Organize would rename or move. Nothing changes on disk.
#[tauri::command]
async fn organize_preview(app: State<'_, App>, handle: tauri::AppHandle, options: organize::Options) -> R<organize::Preview> {
    let (fs, folder, tv) = place(&app, &handle)?;
    let titles: HashMap<String, (String, String)> =
        app.cache.lock().unwrap().iter().filter_map(|(k, v)| v.as_ref().map(|i| (k.clone(), (i.title.clone(), i.year.clone())))).collect();
    blocking(move || {
        let roots = roots_in(&*fs, &folder, &tv)?;
        let r = refs(&roots);
        organize::plan(&*fs, r[0], &r, &titles, &options)
    })
    .await
}

/// Renames and moves the chosen items. Each call is one Undo step.
#[tauri::command]
async fn organize_apply(app: State<'_, App>, handle: tauri::AppHandle, items: Vec<organize::Item>) -> R<MoveResult> {
    let (fs, folder, tv) = place(&app, &handle)?;
    let (done, errors) = blocking(move || {
        let roots = roots_in(&*fs, &folder, &tv)?;
        Ok(organize::apply(&*fs, &refs(&roots), &items))
    })
    .await?;
    let moved = done.len();
    let undo_count = push_undo(&app.dir, "organize_undo.json", &mut app.org_undo.lock().unwrap(), done);
    Ok(MoveResult { moved, errors, undo_count })
}

/// Puts back the last Organize batch.
#[tauri::command]
async fn organize_undo(app: State<'_, App>, handle: tauri::AppHandle) -> R<MoveResult> {
    let (fs, folder, tv) = place(&app, &handle)?;
    let Some(batch) = app.org_undo.lock().unwrap().last().cloned() else { return Err("Nothing to undo.".into()) };
    let (moved, errors) = blocking(move || {
        let roots = roots_in(&*fs, &folder, &tv)?;
        Ok(organize::undo(&*fs, &refs(&roots), &batch))
    })
    .await?;
    let mut u = app.org_undo.lock().unwrap();
    u.pop();
    save_json(&app.dir, "organize_undo.json", &*u);
    Ok(MoveResult { moved, errors, undo_count: u.len() })
}

/// Leftovers from downloads (samples, adverts, shortcuts). Nothing changes on disk.
#[tauri::command]
async fn junk_find(app: State<'_, App>, handle: tauri::AppHandle) -> R<Vec<junk::Junk>> {
    let (fs, folder, tv) = place(&app, &handle)?;
    blocking(move || {
        let roots = roots_in(&*fs, &folder, &tv)?;
        junk::find(&*fs, &refs(&roots))
    })
    .await
}

/// Moves the chosen leftovers to `_Junk` (never deletes). Each call is one Undo step.
#[tauri::command]
async fn junk_move(app: State<'_, App>, handle: tauri::AppHandle, paths: Vec<String>) -> R<MoveResult> {
    let (fs, folder, tv) = place(&app, &handle)?;
    let (done, errors) = blocking(move || {
        let roots = roots_in(&*fs, &folder, &tv)?;
        Ok(junk::move_junk(&*fs, &refs(&roots), &paths))
    })
    .await?;
    let moved = done.len();
    let undo_count = push_undo(&app.dir, "junk_undo.json", &mut app.junk_undo.lock().unwrap(), done);
    Ok(MoveResult { moved, errors, undo_count })
}

/// Moves the last Clean-up batch back from `_Junk`.
#[tauri::command]
async fn junk_undo(app: State<'_, App>, handle: tauri::AppHandle) -> R<MoveResult> {
    let (fs, _, _) = place(&app, &handle)?;
    let Some(batch) = app.junk_undo.lock().unwrap().last().cloned() else { return Err("Nothing to undo.".into()) };
    let (moved, errors) = blocking(move || Ok(dups::undo(&*fs, &batch))).await?;
    let mut u = app.junk_undo.lock().unwrap();
    u.pop();
    save_json(&app.dir, "junk_undo.json", &*u);
    Ok(MoveResult { moved, errors, undo_count: u.len() })
}

fn open_with_os(arg: &str, select: bool) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut c = std::process::Command::new("explorer.exe");
        c.raw_arg(if select { format!("/select,\"{arg}\"") } else { format!("\"{arg}\"") });
        let _ = c.spawn();
    }
    #[cfg(not(windows))]
    {
        let target = if select { Path::new(arg).parent().map_or(arg.to_string(), |p| p.to_string_lossy().into()) } else { arg.to_string() };
        let _ = std::process::Command::new("xdg-open").arg(target).spawn();
    }
}
#[tauri::command]
fn reveal(path: String) {
    open_with_os(&path, true)
}
#[tauri::command]
fn play(app: State<App>, handle: tauri::AppHandle, path: String) -> R<()> {
    if nas::ANDROID {
        let user = app.settings.lock().unwrap().nas_user.clone();
        return nas::play(&handle, &nas::smb_url(&path, &user));
    }
    open_with_os(&path, false);
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(nas::plugin())
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            app.manage(App {
                settings: Mutex::new(load_json::<Settings>(&dir, "settings.json").migrated()),
                cache: Mutex::new(load_json(&dir, "cache.json")),
                tracks: Mutex::new(load_json(&dir, TRACKS_FILE)),
                undo: Mutex::new(load_json(&dir, "undo.json")),
                org_undo: Mutex::new(load_json(&dir, "organize_undo.json")),
                junk_undo: Mutex::new(load_json(&dir, "junk_undo.json")),
                dir,
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            snapshot, save_settings, forget_secrets, cached_library, scan_library, movie_info, save_cache, poster, toggle_watched, sync_watched, nas_hosts, nas_list, download_sub, reveal, play,
            track_info, find_duplicates, move_duplicates, undo_duplicates, organize_preview, organize_apply, organize_undo,
            junk_find, junk_move, junk_undo
        ])
        .run(tauri::generate_context!())
        .expect("error while running Video Organizer");
}
