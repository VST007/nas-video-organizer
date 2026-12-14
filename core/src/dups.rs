//! Duplicate movies: find copies of the same title + year, rank them, move extras to `_Duplicates` (with undo).
//! Nothing is ever deleted or overwritten.
use crate::fsx::{move_to, Fs};
use crate::{mkv, movie_files_in, Movie};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

pub const DUP_DIR: &str = "_Duplicates";

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Copy {
    pub path: String,
    pub label: String,
    pub res: u32,
    pub score: u32,
    pub hdr: bool,
    pub size: u64,
    pub bg_audio: bool,
    pub bg_subs: bool,
    /// Track languages from inside an .mkv (empty for other files).
    pub audio: Vec<String>,
    pub subs: Vec<String>,
}

#[derive(Serialize, Clone, Debug)]
pub struct Group {
    pub key: String,
    pub title: String,
    pub year: String,
    /// Best first: copies[0] is the suggested one to keep.
    pub copies: Vec<Copy>,
}

fn copy_of(fs: &dyn Fs, m: &Movie) -> Copy {
    let t = mkv::tracks_in(fs, Path::new(&m.path)).unwrap_or_default();
    Copy {
        path: m.path.clone(),
        label: m.label.clone(),
        res: m.res,
        score: m.score,
        hdr: m.hdr,
        size: m.size,
        bg_audio: m.bg_audio || t.bg_audio(),
        bg_subs: m.bg_subs || t.bg_subs(),
        audio: t.audio,
        subs: t.subs,
    }
}

/// Best quality first, or 1080p copies first when `prefer_1080`. Ties: BG audio, BG subs, bigger file.
pub fn rank(copies: &mut [Copy], prefer_1080: bool) {
    copies.sort_by_key(|c| (Reverse(prefer_1080 && c.res == 1080), Reverse(c.score), Reverse(c.bg_audio), Reverse(c.bg_subs), Reverse(c.size), c.path.clone()));
}

/// Groups of 2+ copies of the same title and year. Copies with different (or missing) years are never grouped.
pub fn find_duplicates(fs: &dyn Fs, root: &Path, prefer_1080: bool) -> Result<Vec<Group>, String> {
    let mut by: HashMap<String, Vec<Movie>> = HashMap::new();
    let mut order = Vec::new();
    for m in movie_files_in(fs, root)? {
        if m.key.is_empty() {
            continue;
        }
        let e = by.entry(m.key.clone()).or_default();
        if e.is_empty() {
            order.push(m.key.clone());
        }
        e.push(m);
    }
    let mut out: Vec<Group> = order
        .into_iter()
        .filter_map(|k| {
            let ms = by.remove(&k)?;
            if ms.len() < 2 {
                return None;
            }
            let mut copies: Vec<Copy> = ms.iter().map(|m| copy_of(fs, m)).collect();
            rank(&mut copies, prefer_1080);
            Some(Group { key: k, title: ms[0].title.clone(), year: ms[0].year.clone(), copies })
        })
        .collect();
    out.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
    Ok(out)
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Moved {
    pub from: String,
    pub to: String,
}

/// What to keep in one group and which copies to move away.
#[derive(Deserialize, Debug)]
pub struct Plan {
    pub keep: String,
    pub moves: Vec<String>,
}

fn rel_inside(root: &Path, p: &Path) -> Option<PathBuf> {
    let rel = p.strip_prefix(root).ok()?;
    let ok = rel.components().all(|c| matches!(c, Component::Normal(_)))
        && rel.components().next().is_some_and(|c| c.as_os_str() != DUP_DIR);
    ok.then(|| rel.to_path_buf())
}
pub(crate) fn free_name(fs: &dyn Fs, p: PathBuf) -> PathBuf {
    if !fs.exists(&p) {
        return p;
    }
    let stem = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (2..1000).map(|n| p.with_file_name(format!("{stem} ({n}){ext}"))).find(|q| !fs.exists(q)).unwrap_or(p)
}

/// Moves the extra copies to `root/_Duplicates/<same relative path>`. The kept copy must exist and is never moved.
/// Returns what was moved (for undo) and the problems.
pub fn move_extras(fs: &dyn Fs, root: &Path, plans: &[Plan]) -> (Vec<Moved>, Vec<String>) {
    let (mut done, mut errs) = (Vec::new(), Vec::new());
    for plan in plans {
        if !fs.is_file(Path::new(&plan.keep)) {
            errs.push(format!("Skipped, the copy to keep is missing: {}", plan.keep));
            continue;
        }
        for m in plan.moves.iter().filter(|m| **m != plan.keep) {
            let from = Path::new(m);
            let Some(rel) = rel_inside(root, from) else {
                errs.push(format!("Skipped, not inside the movie folder: {m}"));
                continue;
            };
            if !fs.is_file(from) {
                errs.push(format!("Skipped, file not found: {m}"));
                continue;
            }
            let to = free_name(fs, root.join(DUP_DIR).join(rel));
            let r = move_to(fs, from, &to);
            match r {
                Ok(()) => done.push(Moved { from: m.clone(), to: to.to_string_lossy().into() }),
                Err(e) => errs.push(format!("Could not move {m}: {e}")),
            }
        }
    }
    (done, errs)
}

/// Moves files back (from `_Duplicates` or `_Junk`). Never overwrites: a file whose old place is taken again stays where it is.
pub fn undo(fs: &dyn Fs, moves: &[Moved]) -> (usize, Vec<String>) {
    let (mut n, mut errs) = (0, Vec::new());
    for m in moves.iter().rev() {
        let (from, to) = (Path::new(&m.from), Path::new(&m.to));
        if fs.exists(from) {
            errs.push(format!("Not moved back, a file is already there: {}", m.from));
        } else if !fs.is_file(to) {
            errs.push(format!("Not found any more: {}", m.to));
        } else {
            match move_to(fs, to, from) {
                Ok(()) => n += 1,
                Err(e) => errs.push(format!("Could not move back {}: {e}", m.to)),
            }
        }
    }
    (n, errs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsx::LocalFs;
    use std::fs;
    fn touch(r: &Path, rel: &str, n: usize) -> String {
        let p = rel.split('/').fold(r.to_path_buf(), |p, s| p.join(s)); // native separators on Windows too
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, vec![0u8; n]).unwrap();
        p.to_string_lossy().into()
    }
    #[test]
    fn finds_ranks_moves_and_undoes() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        let a4k = touch(r, "Argylle (2024)/Argylle.2024.2160p.WEB-DL.mkv", 3);
        let a1080 = touch(r, "Argylle.2024.1080p.BluRay.mkv", 2);
        let a720 = touch(r, "Old/Argylle.2024.720p.BG.Audio.mkv", 1);
        touch(r, "Dune.2021.1080p.mkv", 1);
        touch(r, "Dune.1984.1080p.mkv", 1); // different year: never grouped
        touch(r, "Silo.S01E01.mkv", 1);
        touch(r, "Silo.S01E01.720p.mkv", 1); // TV episodes are not movie duplicates
        touch(r, "_Duplicates/Argylle.2024.480p.mkv", 1);

        let g = find_duplicates(&LocalFs, r, false).unwrap();
        assert_eq!(g.len(), 1);
        let paths: Vec<_> = g[0].copies.iter().map(|c| c.path.clone()).collect();
        assert_eq!(paths, [a4k.clone(), a1080.clone(), a720.clone()]);
        assert!(g[0].copies[2].bg_audio);
        let g = find_duplicates(&LocalFs, r, true).unwrap();
        assert_eq!(g[0].copies[0].path, a1080);

        // keep the 1080p, move the others; a name already taken in _Duplicates gets " (2)"
        touch(r, "_Duplicates/Old/Argylle.2024.720p.BG.Audio.mkv", 1);
        let plan = Plan { keep: a1080.clone(), moves: vec![a4k.clone(), a720.clone(), a1080.clone(), "/elsewhere/x.mkv".into()] };
        let (moved, errs) = move_extras(&LocalFs, r, &[plan]);
        assert_eq!(moved.len(), 2);
        assert_eq!(errs.len(), 1);
        assert!(Path::new(&a1080).exists() && !Path::new(&a4k).exists());
        assert!(r.join("_Duplicates/Argylle (2024)/Argylle.2024.2160p.WEB-DL.mkv").exists());
        assert!(r.join("_Duplicates/Old/Argylle.2024.720p.BG.Audio (2).mkv").exists());
        assert!(find_duplicates(&LocalFs, r, false).unwrap().is_empty());

        // missing keep: nothing moves
        let (m2, e2) = move_extras(&LocalFs, r, &[Plan { keep: a4k.clone(), moves: vec![a1080.clone()] }]);
        assert!(m2.is_empty() && e2.len() == 1 && Path::new(&a1080).exists());

        // undo never overwrites
        touch(r, "Old/Argylle.2024.720p.BG.Audio.mkv", 9);
        let (n, errs) = undo(&LocalFs, &moved);
        assert_eq!((n, errs.len()), (1, 1));
        assert!(Path::new(&a4k).exists());
        assert_eq!(fs::metadata(&a720).unwrap().len(), 9);
    }
}
