use crate::name::*;
use crate::fsx::{Entry, Fs, LocalFs};
use crate::subs::looks_bulgarian_bytes;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

/// The best copy of one title found on disk.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Movie {
    pub path: String,
    pub dir: String,
    pub title: String,
    pub year: String,
    pub key: String,
    pub source: String,
    pub label: String,
    pub res: u32,
    pub score: u32,
    /// Tags for a clean name, e.g. "1080p BluRay HDR" (see name_tags).
    pub tags: String,
    /// "1080p", "1080i", "2160p" or "".
    pub res_tag: String,
    /// "UNRATED", "Extended", "Director's Cut" ... or "".
    pub edition: String,
    pub copies: u32,
    pub hdr: bool,
    pub bg_audio: bool,
    pub bg_subs: bool,
    pub size: u64,
    pub modified: u64,
    /// "movie" or "tv"
    pub kind: String,
    pub seasons: u32,
    pub episodes: u32,
}

pub(crate) fn walk(dir: &Path, root: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if p != *root && crate::fsx::skipped(&e.file_name().to_string_lossy()) {
                continue;
            }
            walk(&p, root, out);
        } else {
            out.push(p);
        }
    }
}

/// Is there a Bulgarian subtitle for the video `base` among the files of its folder?
fn has_bg_subs(fs: &dyn Fs, siblings: &[&Entry], base: &str) -> bool {
    let base = base.to_lowercase();
    siblings.iter().any(|e| {
        let p = &e.path;
        let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("").to_lowercase();
        let fname = p.file_name().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
        if !is_sub(&ext) || !fname.starts_with(&base) {
            return false;
        }
        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        bg_sub_tag(stem) || looks_bulgarian_bytes(&fs.head(p, 60_000))
    })
}

/// Files grouped by folder (for subtitle checks without listing a folder again).
fn by_dir(files: &[Entry]) -> HashMap<&Path, Vec<&Entry>> {
    let mut m: HashMap<&Path, Vec<&Entry>> = HashMap::new();
    for e in files {
        if let Some(d) = e.path.parent() {
            m.entry(d).or_default().push(e);
        }
    }
    m
}

/// Every movie video file (not TV episodes, samples or `_Duplicates`), one entry per file.
/// `bg_subs` is per file; `copies` is 1.
pub fn movie_files(root: &Path) -> Vec<Movie> {
    movie_files_in(&LocalFs, root).unwrap_or_default()
}

/// Same as [`movie_files`], on any file system (local folder or NAS share).
pub fn movie_files_in(fs: &dyn Fs, root: &Path) -> Result<Vec<Movie>, String> {
    let mut all = fs.walk(root)?;
    all.sort_by(|a, b| a.path.cmp(&b.path));
    let dirs = by_dir(&all);
    let wanted = |e: &&Entry| {
        let p = &e.path;
        let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("").to_lowercase();
        let base = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        is_video(&ext) && !base.to_lowercase().contains("sample") && !is_episode(base)
    };
    let files: Vec<&Entry> = all.iter().filter(wanted).collect();
    // movies per folder: a folder's name is used for a junk file name only when it holds one movie
    let mut per_dir: HashMap<&Path, usize> = HashMap::new();
    for e in &files {
        *per_dir.entry(e.path.parent().unwrap_or(root)).or_insert(0) += 1;
    }
    let mut out = Vec::new();
    for e in files {
        let p = &e.path;
        let base = p.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
        let dir = p.parent().unwrap_or(root);
        let dirname = dir.file_name().and_then(|s| s.to_str()).unwrap_or("").to_string();
        let (mut title, mut year, cut) = parse_name(&base);
        if year.is_empty() {
            let (dt, dy, _) = parse_name(&dirname);
            if !dy.is_empty() && dir != root && per_dir[dir] == 1 && !norm(&dt).is_empty() {
                title = dt; // e.g. "watgw.mkv" inside "Heat (1995)"
            }
            year = dy;
        }
        // tags come from the file name after the title, and from the folder name after its title
        let dcut = parse_name(&dirname).2;
        let tail = format!("{} {}", &base[cut..], &dirname[dcut..]);
        let (res, source, score) = quality(&tail);
        let label = [if res > 0 { format!("{res}p") } else { String::new() }, source.clone()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        out.push(Movie {
            path: p.to_string_lossy().into(),
            dir: dir.to_string_lossy().into(),
            key: format!("{}{}", norm(&title), year),
            title,
            year,
            source,
            label,
            res,
            score,
            tags: name_tags(&tail),
            res_tag: res_tag(&tail),
            edition: edition(&tail),
            copies: 1,
            hdr: hdr(&tail),
            bg_audio: bg_audio_tag(&p.to_string_lossy()),
            bg_subs: has_bg_subs(fs, dirs.get(dir).map_or(&[][..], |v| v), &base),
            size: e.size,
            modified: e.modified,
            kind: "movie".into(),
            ..Default::default()
        });
    }
    Ok(out)
}

/// One entry per movie (best copy), skipping TV episodes and `_Duplicates`.
pub fn scan(root: &Path) -> Vec<Movie> {
    scan_in(&LocalFs, root).unwrap_or_default()
}

/// Same as [`scan`], on any file system.
pub fn scan_in(fs: &dyn Fs, root: &Path) -> Result<Vec<Movie>, String> {
    let mut best: HashMap<String, Movie> = HashMap::new();
    let mut flags: HashMap<String, (bool, bool)> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for mut m in movie_files_in(fs, root)? {
        let key = m.key.clone();
        let f = flags.entry(key.clone()).or_insert((false, false));
        f.0 |= m.bg_audio;
        f.1 |= m.bg_subs;
        match best.get_mut(&key) {
            Some(old) => {
                m.copies = old.copies + 1;
                if old.score >= m.score {
                    old.copies = m.copies;
                } else {
                    *old = m;
                }
            }
            None => {
                order.push(key.clone());
                best.insert(key, m);
            }
        }
    }
    Ok(order
        .into_iter()
        .filter_map(|k| {
            let mut m = best.remove(&k)?;
            let (a, s) = flags[&k];
            m.bg_audio = a;
            m.bg_subs = s;
            Some(m)
        })
        .collect())
}

/// One entry per TV series: episodes grouped by show name (from the file name, or the show folder).
pub fn scan_tv(roots: &[&Path]) -> Vec<Movie> {
    scan_tv_in(&LocalFs, roots).unwrap_or_default()
}

/// Same as [`scan_tv`], on any file system.
pub fn scan_tv_in(fs: &dyn Fs, roots: &[&Path]) -> Result<Vec<Movie>, String> {
    let mut shows: HashMap<String, (Movie, HashSet<(u32, u32)>, HashSet<u32>)> = HashMap::new();
    let mut order = Vec::new();
    for root in roots {
        let mut all = fs.walk(root)?;
        all.sort_by(|a, b| a.path.cmp(&b.path));
        let dirs = by_dir(&all);
        for f in &all {
            let p = &f.path;
            let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("").to_lowercase();
            let base = p.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
            let Some((at, season, ep)) = episode_at(&base) else { continue };
            if !is_video(&ext) || base.to_lowercase().contains("sample") {
                continue;
            }
            let mut dir = p.parent().unwrap_or(root);
            let fname = |d: &Path| d.file_name().and_then(|s| s.to_str()).unwrap_or("").to_string();
            if is_season_dir(&fname(dir)) && dir != *root {
                dir = dir.parent().unwrap_or(dir);
            }
            let (mut title, mut year, _) = parse_name(&base[..at]);
            if norm(&title).is_empty() && dir != *root {
                (title, year, _) = parse_name(&fname(dir));
            }
            if norm(&title).is_empty() {
                continue;
            }
            let key = format!("tv:{}", norm(&title));
            let (res, source, score) = quality(&base[at..]);
            let modified = f.modified;
            let e = shows.entry(key.clone()).or_insert_with(|| {
                order.push(key.clone());
                let show_dir = if dir == *root { p.parent().unwrap_or(root) } else { dir };
                let m = Movie {
                    path: show_dir.to_string_lossy().into(),
                    dir: show_dir.to_string_lossy().into(),
                    title: title.clone(),
                    key,
                    kind: "tv".into(),
                    copies: 1,
                    ..Default::default()
                };
                (m, HashSet::new(), HashSet::new())
            });
            let m = &mut e.0;
            if m.year.is_empty() {
                m.year = year;
            }
            if score > m.score {
                (m.res, m.source, m.score) = (res, source, score);
            }
            m.hdr |= hdr(&base[at..]);
            m.bg_audio |= bg_audio_tag(&p.to_string_lossy());
            if !m.bg_subs {
                m.bg_subs = has_bg_subs(fs, p.parent().and_then(|d| dirs.get(d)).map_or(&[][..], |v| v), &base);
            }
            m.size += f.size;
            m.modified = m.modified.max(modified);
            e.1.insert((season, ep));
            e.2.insert(season);
        }
    }
    Ok(order
        .into_iter()
        .filter_map(|k| {
            let (mut m, eps, seasons) = shows.remove(&k)?;
            m.episodes = eps.len() as u32;
            m.seasons = seasons.len() as u32;
            let s = if m.seasons == 1 { "" } else { "s" };
            m.label = [format!("TV · {} season{s} · {} ep", m.seasons, m.episodes), if m.res > 0 { format!("{}p", m.res) } else { String::new() }]
                .into_iter()
                .filter(|x| !x.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            Some(m)
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn touch(r: &Path, rel: &str, data: &[u8]) {
        let p = r.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, data).unwrap();
    }
    #[test]
    fn scans_and_picks_best_copy() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        touch(r, "Argylle.2024.1080p.WEB-DL.mkv", b"x");
        touch(r, "Argylle (2024)/Argylle.2024.2160p.REMUX.mkv", b"xx");
        touch(r, "_Duplicates/Argylle.2024.720p.mkv", b"x");
        touch(r, "Silo.S01E02.1080p.mkv", b"x");
        touch(r, "Dune (2021)/Dune.2021.1080p.mkv", b"x");
        touch(r, "Dune (2021)/Dune.2021.1080p.bg.srt", b"x");
        let m = scan(r);
        assert_eq!(m.len(), 2);
        let a = m.iter().find(|x| x.title == "Argylle").unwrap();
        assert_eq!((a.res, a.copies), (2160, 2));
        let d = m.iter().find(|x| x.title == "Dune").unwrap();
        assert!(d.bg_subs && !a.bg_subs);
        assert_eq!(a.kind, "movie");
        // junk file name: title from the folder when the folder holds one movie
        touch(r, "Heat (1995) [1080i]/watgw.mkv", b"x");
        touch(r, "Pack (2011)/one.mkv", b"x");
        touch(r, "Pack (2011)/two.mkv", b"x");
        touch(r, "_Junk/Dune.2021.mkv", b"x");
        let f = movie_files(r);
        let h = f.iter().find(|x| x.path.ends_with("watgw.mkv")).unwrap();
        assert_eq!((h.title.as_str(), h.year.as_str(), h.res_tag.as_str()), ("Heat", "1995", "1080i"));
        assert!(f.iter().any(|x| x.title == "one") && f.iter().filter(|x| x.title == "Dune").count() == 1);
    }
    #[test]
    fn groups_tv_episodes() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        touch(r, "Silo.S01E01.1080p.mkv", b"x");
        touch(r, "Silo/Season 2/Silo.S02E01.2160p.mkv", b"xx");
        touch(r, "Silo/Season 2/Silo.S02E01.2160p.bg.srt", b"x");
        touch(r, "The Office/S03/S03E04.mkv", b"x");
        touch(r, "Dune.2021.1080p.mkv", b"x");
        let t = scan_tv(&[r]);
        assert_eq!(t.len(), 2);
        let s = t.iter().find(|x| x.title == "Silo").unwrap();
        assert_eq!((s.seasons, s.episodes, s.res, s.bg_subs, s.kind.as_str()), (2, 2, 2160, true, "tv"));
        let o = t.iter().find(|x| x.title == "The Office").unwrap();
        assert!(o.dir.ends_with("The Office") && o.episodes == 1);
    }
    #[test]
    fn scans_through_fs_trait() {
        use crate::fsx::MemFs;
        let bg = "Здравей, как си? Това е български превод на филма и всичко е наред. ".repeat(6).into_bytes();
        let f = |p: &str, b: &[u8], m| (PathBuf::from(p), b.to_vec(), m);
        let fs = MemFs::new(vec![
            f("/video/x/Movies/Heat (1995)/Heat.1995.1080p.mkv", b"12345", 7),
            f("/video/x/Movies/Heat (1995)/Heat.1995.1080p.srt", &bg, 7),
            f("/video/x/Movies/_Duplicates/Heat.1995.720p.mkv", b"1", 7),
            f("/video/x/Movies/Dune.2021.2160p.mkv", b"1", 9),
            f("/video/x/TV/Silo/Season 1/Silo.S01E01.mkv", b"1", 3),
            f("/video/x/TV/Silo/Season 1/Silo.S01E02.mkv", b"1", 4),
        ]);
        let m = scan_in(&fs, Path::new("/video/x/Movies")).unwrap();
        assert_eq!(m.len(), 2);
        let h = m.iter().find(|x| x.title == "Heat").unwrap();
        assert!(h.bg_subs && h.copies == 1 && h.size == 5 && h.modified == 7);
        let t = scan_tv_in(&fs, &[Path::new("/video/x/TV")]).unwrap();
        assert_eq!((t[0].title.as_str(), t[0].episodes, t[0].modified), ("Silo", 2, 4));
    }
}
