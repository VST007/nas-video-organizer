//! Where the library lives: a local/mapped folder (Windows) or a NAS share reached over SMB (Android).
//! Scanning goes through this trait, so the same code serves both.
use std::io::Read;
use std::path::{Path, PathBuf};

/// One file found under a root.
#[derive(Clone, Debug, Default)]
pub struct Entry {
    pub path: PathBuf,
    pub size: u64,
    /// Seconds since 1970.
    pub modified: u64,
}

pub trait Fs: Send + Sync {
    /// Every file under `root` (all depths). Folders named `_Duplicates` or `_Junk` below the root are skipped.
    fn walk(&self, root: &Path) -> Result<Vec<Entry>, String>;
    /// The first `n` bytes of a file (fewer when the file is shorter; empty on error).
    fn head(&self, path: &Path, n: usize) -> Vec<u8>;
    /// Does this folder exist?
    fn is_dir(&self, path: &Path) -> bool;
    /// Up to `n` bytes from `offset` (fewer at the end of the file; empty on error).
    fn read_at(&self, path: &Path, offset: u64, n: usize) -> Vec<u8>;
    /// Does this file or folder exist?
    fn exists(&self, path: &Path) -> bool;
    /// Writes a NEW file. Fails when the name is already taken: nothing is ever overwritten.
    fn create_new(&self, path: &Path, data: &[u8]) -> Result<(), String>;
    /// The whole (small) file: None when it does not exist, Err when it cannot be read.
    fn read_file(&self, path: &Path) -> Result<Option<Vec<u8>>, String>;
    /// Writes one of the app's OWN files (the shared watched marks), replacing the old one.
    /// Refuses any other name, so movies and subtitles can never be overwritten this way.
    fn put_app_file(&self, path: &Path, data: &[u8]) -> Result<(), String>;
    /// Is this an existing file (not a folder)?
    fn is_file(&self, path: &Path) -> bool {
        self.exists(path) && !self.is_dir(path)
    }
    /// Renames/moves a file or folder on the same share. Refuses when the target exists
    /// (a change of letter case only is fine). Never replaces anything.
    fn rename(&self, from: &Path, to: &Path) -> Result<(), String>;
    /// Makes a folder and its missing parents.
    fn create_dir_all(&self, path: &Path) -> Result<(), String>;
    /// Removes a folder only when it is empty (Undo tidies folders it made). True when removed.
    fn remove_empty_dir(&self, path: &Path) -> bool;
}

/// Case-insensitive path text (Windows and Samba compare names this way).
pub fn low(p: &Path) -> String {
    p.to_string_lossy().to_lowercase()
}

/// Makes the parent folder, then renames (the usual "move" step).
/// When the rename fails, folders made just for it are removed again (only if empty).
pub fn move_to(fs: &dyn Fs, from: &Path, to: &Path) -> Result<(), String> {
    let mut made = Vec::new();
    let mut d = to.parent();
    while let Some(x) = d {
        if made.len() > 8 || fs.exists(x) {
            break;
        }
        made.push(x.to_path_buf());
        d = x.parent();
    }
    if let Some(p) = to.parent() {
        fs.create_dir_all(p)?;
    }
    let r = fs.rename(from, to);
    if r.is_err() {
        for x in &made {
            if !fs.remove_empty_dir(x) {
                break;
            }
        }
    }
    r
}

/// One walk per root, remembered: `exists` and folder listings answered from it (fast on a NAS).
/// Everything else goes to the real file system. Only for planning; moves re-check on the real one.
pub struct Indexed<'a> {
    fs: &'a dyn Fs,
    walks: std::sync::Mutex<Vec<(PathBuf, Vec<Entry>)>>,
}

impl<'a> Indexed<'a> {
    pub fn new(fs: &'a dyn Fs) -> Self {
        Indexed { fs, walks: std::sync::Mutex::new(Vec::new()) }
    }
    /// Files directly inside `dir` (when `dir` is under a walked root).
    pub fn files_in(&self, dir: &Path) -> Vec<PathBuf> {
        let w = self.walks.lock().unwrap();
        let l = low(dir);
        let mut out: Vec<PathBuf> = w
            .iter()
            .filter(|(r, _)| dir.starts_with(r))
            .flat_map(|(_, es)| es.iter())
            .filter(|e| e.path.parent().is_some_and(|p| low(p) == l))
            .map(|e| e.path.clone())
            .collect();
        out.sort();
        out.dedup();
        out
    }
    fn known(&self, path: &Path) -> Option<bool> {
        let w = self.walks.lock().unwrap();
        let l = low(path);
        let (_, es) = w.iter().find(|(r, _)| path.starts_with(r) && path != r)?;
        Some(es.iter().any(|e| {
            let f = low(&e.path);
            f == l || (f.starts_with(&l) && f[l.len()..].starts_with(std::path::MAIN_SEPARATOR))
        }))
    }
}

impl Fs for Indexed<'_> {
    fn walk(&self, root: &Path) -> Result<Vec<Entry>, String> {
        if let Some((_, es)) = self.walks.lock().unwrap().iter().find(|(r, _)| r == root) {
            return Ok(es.clone());
        }
        let es = self.fs.walk(root)?;
        self.walks.lock().unwrap().push((root.to_path_buf(), es.clone()));
        Ok(es)
    }
    fn head(&self, path: &Path, n: usize) -> Vec<u8> {
        self.fs.head(path, n)
    }
    fn is_dir(&self, path: &Path) -> bool {
        self.fs.is_dir(path)
    }
    fn read_at(&self, path: &Path, offset: u64, n: usize) -> Vec<u8> {
        self.fs.read_at(path, offset, n)
    }
    fn exists(&self, path: &Path) -> bool {
        self.known(path).unwrap_or_else(|| self.fs.exists(path))
    }
    fn create_new(&self, path: &Path, data: &[u8]) -> Result<(), String> {
        self.fs.create_new(path, data)
    }
    fn read_file(&self, path: &Path) -> Result<Option<Vec<u8>>, String> {
        self.fs.read_file(path)
    }
    fn put_app_file(&self, path: &Path, data: &[u8]) -> Result<(), String> {
        self.fs.put_app_file(path, data)
    }
    fn rename(&self, from: &Path, to: &Path) -> Result<(), String> {
        self.fs.rename(from, to)
    }
    fn create_dir_all(&self, path: &Path) -> Result<(), String> {
        self.fs.create_dir_all(path)
    }
    fn remove_empty_dir(&self, path: &Path) -> bool {
        self.fs.remove_empty_dir(path)
    }
}

/// Only these files may be replaced by `put_app_file`.
pub fn is_app_file(path: &Path) -> bool {
    path.file_name().is_some_and(|n| n == crate::watched::FILE)
}

/// `Read + Seek` over an `Fs` file, reading 64 KB blocks (one network call per block on a NAS).
pub struct FsReader<'a> {
    fs: &'a dyn Fs,
    path: &'a Path,
    pos: u64,
    block: u64,
    buf: Vec<u8>,
}

const BLOCK: u64 = 64 * 1024;

impl<'a> FsReader<'a> {
    pub fn new(fs: &'a dyn Fs, path: &'a Path) -> Self {
        FsReader { fs, path, pos: 0, block: u64::MAX, buf: Vec::new() }
    }
}

impl Read for FsReader<'_> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let b = self.pos / BLOCK;
        if b != self.block {
            self.buf = self.fs.read_at(self.path, b * BLOCK, BLOCK as usize);
            self.block = b;
        }
        let at = (self.pos - b * BLOCK) as usize;
        if at >= self.buf.len() {
            return Ok(0);
        }
        let n = out.len().min(self.buf.len() - at);
        out[..n].copy_from_slice(&self.buf[at..at + n]);
        self.pos += n as u64;
        Ok(n)
    }
}

impl std::io::Seek for FsReader<'_> {
    fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
        use std::io::SeekFrom::*;
        let p = match to {
            Start(p) => Some(p),
            Current(d) => self.pos.checked_add_signed(d),
            End(_) => None,
        };
        self.pos = p.ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "bad seek"))?;
        Ok(self.pos)
    }
}

/// Folders a walk never enters.
pub fn skipped(name: &str) -> bool {
    name == "_Duplicates" || name == "_Junk"
}

/// Plain files on this computer (also mapped network drives like `Z:\`).
pub struct LocalFs;

impl Fs for LocalFs {
    fn walk(&self, root: &Path) -> Result<Vec<Entry>, String> {
        if !root.is_dir() {
            return Err(format!("Folder not found: {}", root.display()));
        }
        let mut files = Vec::new();
        crate::scan::walk(root, root, &mut files);
        Ok(files
            .into_iter()
            .map(|p| {
                let meta = std::fs::metadata(&p).ok();
                Entry {
                    size: meta.as_ref().map_or(0, |m| m.len()),
                    modified: meta
                        .and_then(|m| m.modified().ok())
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map_or(0, |d| d.as_secs()),
                    path: p,
                }
            })
            .collect())
    }
    fn head(&self, path: &Path, n: usize) -> Vec<u8> {
        let mut buf = Vec::new();
        if let Ok(f) = std::fs::File::open(path) {
            let _ = f.take(n as u64).read_to_end(&mut buf);
        }
        buf
    }
    fn is_dir(&self, path: &Path) -> bool {
        path.is_dir()
    }
    fn read_at(&self, path: &Path, offset: u64, n: usize) -> Vec<u8> {
        use std::io::Seek;
        let mut buf = Vec::new();
        if let Ok(mut f) = std::fs::File::open(path) {
            if f.seek(std::io::SeekFrom::Start(offset)).is_ok() {
                let _ = f.take(n as u64).read_to_end(&mut buf);
            }
        }
        buf
    }
    fn exists(&self, path: &Path) -> bool {
        std::fs::symlink_metadata(path).is_ok()
    }
    fn create_new(&self, path: &Path, data: &[u8]) -> Result<(), String> {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|e| format!("Cannot create {}: {e}", path.display()))?;
        f.write_all(data).map_err(|e| format!("Cannot write {}: {e}", path.display()))
    }
    fn read_file(&self, path: &Path) -> Result<Option<Vec<u8>>, String> {
        match std::fs::read(path) {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("Cannot read {}: {e}", path.display())),
        }
    }
    fn put_app_file(&self, path: &Path, data: &[u8]) -> Result<(), String> {
        if !is_app_file(path) {
            return Err("Not an app file.".into());
        }
        std::fs::write(path, data).map_err(|e| format!("Cannot write {}: {e}", path.display()))
    }
    fn is_file(&self, path: &Path) -> bool {
        path.is_file()
    }
    fn rename(&self, from: &Path, to: &Path) -> Result<(), String> {
        // std::fs::rename would replace a file on Windows: never let it
        if to.exists() && low(from) != low(to) {
            return Err(format!("{} already exists", to.display()));
        }
        std::fs::rename(from, to).map_err(|e| e.to_string())
    }
    fn create_dir_all(&self, path: &Path) -> Result<(), String> {
        std::fs::create_dir_all(path).map_err(|e| e.to_string())
    }
    fn remove_empty_dir(&self, path: &Path) -> bool {
        std::fs::remove_dir(path).is_ok()
    }
}

/// In-memory files for tests: (path, bytes, modified).
#[cfg(test)]
pub struct MemFs(pub std::sync::Mutex<Vec<(PathBuf, Vec<u8>, u64)>>);

#[cfg(test)]
impl MemFs {
    pub fn new(v: Vec<(PathBuf, Vec<u8>, u64)>) -> Self {
        MemFs(std::sync::Mutex::new(v))
    }
}

#[cfg(test)]
impl Fs for MemFs {
    fn walk(&self, root: &Path) -> Result<Vec<Entry>, String> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .iter()
            .filter(|(p, _, _)| p.starts_with(root))
            .filter(|(p, _, _)| !p.strip_prefix(root).unwrap().iter().any(|c| skipped(&c.to_string_lossy())))
            .map(|(p, b, m)| Entry { path: p.clone(), size: b.len() as u64, modified: *m })
            .collect())
    }
    fn head(&self, path: &Path, n: usize) -> Vec<u8> {
        self.read_at(path, 0, n)
    }
    fn is_dir(&self, path: &Path) -> bool {
        self.0.lock().unwrap().iter().any(|(p, _, _)| p.starts_with(path) && p != path)
    }
    fn read_at(&self, path: &Path, offset: u64, n: usize) -> Vec<u8> {
        let v = self.0.lock().unwrap();
        let Some((_, b, _)) = v.iter().find(|(p, _, _)| p == path) else { return vec![] };
        let a = (offset as usize).min(b.len());
        b[a..(a + n).min(b.len())].to_vec()
    }
    fn exists(&self, path: &Path) -> bool {
        self.0.lock().unwrap().iter().any(|(p, _, _)| p.starts_with(path))
    }
    fn create_new(&self, path: &Path, data: &[u8]) -> Result<(), String> {
        if self.exists(path) {
            return Err("taken".into());
        }
        self.0.lock().unwrap().push((path.to_path_buf(), data.to_vec(), 0));
        Ok(())
    }
    fn read_file(&self, path: &Path) -> Result<Option<Vec<u8>>, String> {
        Ok(self.0.lock().unwrap().iter().find(|(p, _, _)| p == path).map(|(_, b, _)| b.clone()))
    }
    fn put_app_file(&self, path: &Path, data: &[u8]) -> Result<(), String> {
        assert!(is_app_file(path));
        let mut v = self.0.lock().unwrap();
        v.retain(|(p, _, _)| p != path);
        v.push((path.to_path_buf(), data.to_vec(), 0));
        Ok(())
    }
    fn rename(&self, from: &Path, to: &Path) -> Result<(), String> {
        if self.exists(to) && low(from) != low(to) {
            return Err("taken".into());
        }
        let mut v = self.0.lock().unwrap();
        let mut any = false;
        for (p, _, _) in v.iter_mut() {
            if let Ok(rel) = p.strip_prefix(from) {
                *p = if rel.as_os_str().is_empty() { to.to_path_buf() } else { to.join(rel) };
                any = true;
            }
        }
        if any { Ok(()) } else { Err("not found".into()) }
    }
    fn create_dir_all(&self, _path: &Path) -> Result<(), String> {
        Ok(()) // folders exist when files are in them
    }
    fn remove_empty_dir(&self, path: &Path) -> bool {
        !self.is_dir(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_move_leaves_no_new_folders() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        std::fs::write(r.join("a.mkv"), b"x").unwrap();
        let to = r.join("_Junk/x/y/a.mkv");
        assert!(move_to(&LocalFs, &r.join("missing.mkv"), &to).is_err());
        assert!(!r.join("_Junk").exists());
        move_to(&LocalFs, &r.join("a.mkv"), &to).unwrap();
        assert!(to.is_file());
    }
}
