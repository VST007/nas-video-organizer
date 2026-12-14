//! Clean up: leftovers from downloads (sample videos, site adverts, shortcuts) are moved to `<root>/_Junk/<same path>`.
//! Never deleted, never overwritten, with Undo (`dups::undo`).
use crate::dups::{free_name, Moved};
use crate::name::{is_ad_name, is_sample, is_video};
use crate::fsx::{move_to, Fs};
use serde::Serialize;
use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

pub const JUNK_DIR: &str = "_Junk";

#[derive(Serialize, Debug, Clone)]
pub struct Junk {
    pub path: String,
    pub why: String,
    pub size: u64,
}

/// Why a file is a leftover, or None when it should stay.
pub fn why_junk(p: &Path) -> Option<&'static str> {
    let name = p.file_name()?.to_string_lossy().to_lowercase();
    let stem = p.file_stem()?.to_string_lossy().into_owned();
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let in_sample_dir = p.parent().and_then(|d| d.file_name()).is_some_and(|d| is_sample(&d.to_string_lossy()));
    if is_video(&ext) && (is_sample(&stem) || in_sample_dir) {
        Some("sample video")
    } else if matches!(ext.as_str(), "exe" | "url" | "lnk" | "bat" | "scr") {
        Some("program or web shortcut from the download")
    } else if matches!(ext.as_str(), "txt" | "jpg" | "jpeg" | "png" | "gif") && is_ad_name(&name) {
        Some("advert from the download site")
    } else {
        None
    }
}

/// All leftovers in the roots (not inside `_Junk` or `_Duplicates`).
pub fn find(fs: &dyn Fs, roots: &[&Path]) -> Result<Vec<Junk>, String> {
    let (mut out, mut seen) = (Vec::new(), HashSet::new());
    for r in roots {
        let mut files = fs.walk(r)?;
        files.sort_by(|a, b| a.path.cmp(&b.path));
        for e in files {
            let p = &e.path;
            if let Some(why) = why_junk(p) {
                if seen.insert(p.to_string_lossy().to_lowercase()) {
                    out.push(Junk { path: p.to_string_lossy().into(), why: why.into(), size: e.size });
                }
            }
        }
    }
    Ok(out)
}

fn place(roots: &[&Path], p: &Path) -> Option<(PathBuf, PathBuf)> {
    roots.iter().find_map(|r| {
        let rel = p.strip_prefix(r).ok()?;
        let ok = rel.components().all(|c| matches!(c, Component::Normal(_)))
            && rel.components().next().is_some_and(|c| c.as_os_str() != JUNK_DIR && c.as_os_str() != crate::dups::DUP_DIR);
        ok.then(|| (r.to_path_buf(), rel.to_path_buf()))
    })
}

/// Moves the files to `<root>/_Junk/<same relative path>`. Each file is checked again (inside a root, still a leftover).
pub fn move_junk(fs: &dyn Fs, roots: &[&Path], paths: &[String]) -> (Vec<Moved>, Vec<String>) {
    let (mut done, mut errs) = (Vec::new(), Vec::new());
    for m in paths {
        let from = Path::new(m);
        let Some((root, rel)) = place(roots, from) else {
            errs.push(format!("Skipped, not inside your movie or TV folder: {m}"));
            continue;
        };
        if !fs.is_file(from) || why_junk(from).is_none() {
            errs.push(format!("Skipped: {m}"));
            continue;
        }
        let to = free_name(fs, root.join(JUNK_DIR).join(rel));
        match move_to(fs, from, &to) {
            Ok(()) => done.push(Moved { from: m.clone(), to: to.to_string_lossy().into() }),
            Err(e) => errs.push(format!("Could not move {m}: {e}")),
        }
    }
    (done, errs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsx::LocalFs;
    use std::fs;
    fn touch(r: &Path, rel: &str) -> String {
        let p = rel.split('/').fold(r.to_path_buf(), |p, s| p.join(s));
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, b"x").unwrap();
        p.to_string_lossy().into()
    }
    #[test]
    fn finds_moves_and_undoes() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        let a = touch(r, "Argylle (2024)/www.YTS.MX.jpg");
        let b = touch(r, "Argylle (2024)/Sample/argylle.mkv");
        let c = touch(r, "Dune/dune-sample.mkv");
        let e = touch(r, "Dune/RARBG_DO_NOT_MIRROR.exe");
        for keep in ["Argylle (2024)/Argylle (2024) [1080p].mkv", "Argylle (2024)/poster.jpg", "Dune/Dune.nfo", "Dune/Dune.bg.srt", "_Junk/old/YTS.txt"] {
            touch(r, keep);
        }
        let mut got: Vec<_> = find(&LocalFs, &[r, r]).unwrap().into_iter().map(|j| j.path).collect();
        got.sort();
        let mut want = vec![a.clone(), b.clone(), c.clone(), e.clone()];
        want.sort();
        assert_eq!(got, want);
        let keep = touch(r, "Argylle (2024)/Argylle (2024) [1080p].mkv");
        touch(r, "_Junk/Argylle (2024)/www.YTS.MX.jpg"); // taken: gets " (2)"
        let (done, errs) = move_junk(&LocalFs, &[r], &[a.clone(), b.clone(), keep.clone(), "/etc/passwd".into()]);
        assert_eq!((done.len(), errs.len()), (2, 2));
        assert!(Path::new(&keep).exists() && !Path::new(&a).exists());
        assert!(r.join("_Junk/Argylle (2024)/www.YTS.MX (2).jpg").exists());
        assert!(r.join("_Junk/Argylle (2024)/Sample/argylle.mkv").exists());
        assert_eq!(find(&LocalFs, &[r]).unwrap().len(), 2);
        let (n, errs) = crate::dups::undo(&LocalFs, &done);
        assert!(n == 2 && errs.is_empty() && Path::new(&a).exists() && Path::new(&b).exists());
    }
}
