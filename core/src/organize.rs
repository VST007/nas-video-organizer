//! Organize: clean names like `Title (Year) [1080p]`, a folder per loose movie, optional folder renames,
//! TV episodes as `Show - S01E02 [1080p]`. Preview first, then apply with Undo. Nothing is ever deleted or overwritten.
//! Subtitles are renamed or moved only when the user ticks `with_subs`.
use crate::dups::Moved;
use crate::name::*;
use crate::fsx::{move_to, Fs, Indexed};
use crate::subs::looks_bulgarian_bytes;
use crate::movie_files_in;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

#[derive(Deserialize, Clone, Debug)]
#[serde(default, rename_all = "camelCase")]
pub struct Options {
    /// Move movies lying directly in the movie folder into `Title (Year)/`.
    pub subfolders: bool,
    /// Rename folders that hold exactly one movie to `Title (Year)`.
    pub rename_folders: bool,
    /// Rename and move subtitles (and other files with the same name) together with the video.
    pub with_subs: bool,
    pub tv: bool,
    /// Give Bulgarian subtitles with other names (also in a Subs folder) the video's name: `<video>.bg.srt`.
    pub match_subs: bool,
}
impl Default for Options {
    fn default() -> Self {
        Options { subfolders: true, rename_folders: false, with_subs: false, tv: true, match_subs: false }
    }
}

/// One movie or episode: its steps run in order (files first, then the folder).
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Item {
    pub kind: String,
    /// Show name for TV (to group them), empty for movies.
    pub group: String,
    pub from: String,
    pub to: String,
    pub notes: Vec<String>,
    pub steps: Vec<Moved>,
}

#[derive(Serialize, Debug)]
pub struct Skip {
    pub path: String,
    pub why: String,
}

#[derive(Serialize, Debug, Default)]
pub struct Preview {
    pub items: Vec<Item>,
    pub skipped: Vec<Skip>,
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}
fn fname(p: &Path) -> String {
    p.file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default()
}
fn low(p: &Path) -> String {
    s(p).to_lowercase()
}
fn ext_of(p: &Path) -> String {
    p.extension().and_then(|x| x.to_str()).unwrap_or("").to_lowercase()
}
fn bracket(tags: &str) -> String {
    if tags.is_empty() { String::new() } else { format!(" [{tags}]") }
}
fn stem_of(p: &Path) -> String {
    p.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

/// `Title (Year) UNRATED [1080p BluRay]`, plus `[BG Audio]` when the old name said so (keeps the badge).
/// Folders use the edition and resolution only: `Title (Year) UNRATED [1080p]` (the user's own folder style).
pub fn movie_name(title: &str, year: &str, edition: &str, tags: &str, bg: bool) -> String {
    let y = if year.is_empty() { String::new() } else { format!(" ({year})") };
    let ed = if edition.is_empty() { String::new() } else { format!(" {edition}") };
    safe_name(&format!("{title}{y}{ed}{}{}", bracket(tags), if bg { " [BG Audio]" } else { "" }))
}

const SUB_DIRS: [&str; 4] = ["subs", "subtitles", "sub", "subtitle"];

/// Title (and episode) of a video name, for pairing subtitles.
fn video_title(stem: &str) -> String {
    match episode_at(stem) {
        Some((at, _, _)) => norm(&parse_name(&stem[..at]).0),
        None => norm(&parse_name(stem).0),
    }
}
/// Which of the videos in a folder a subtitle belongs to: the only video, the same episode, or the longest matching title.
fn pair<'a>(sub: &Path, videos: &'a [PathBuf]) -> Option<&'a PathBuf> {
    if videos.len() == 1 {
        return videos.first();
    }
    let ss = stem_of(sub);
    if let Some((_, s, e)) = episode_at(&ss) {
        let m: Vec<_> = videos.iter().filter(|v| episode_at(&stem_of(v)).is_some_and(|(_, a, b)| (a, b) == (s, e))).collect();
        return if m.len() == 1 { Some(m[0]) } else { None };
    }
    let sn = norm(&parse_name(&ss).0);
    let mut m: Vec<(usize, &PathBuf)> =
        videos.iter().map(|v| (video_title(&stem_of(v)), v)).filter(|(t, _)| !t.is_empty() && sn.starts_with(t.as_str())).map(|(t, v)| (t.len(), v)).collect();
    m.sort_by_key(|x| std::cmp::Reverse(x.0));
    match m.as_slice() {
        [a] => Some(a.1),
        [a, b, ..] if a.0 > b.0 => Some(a.1),
        _ => None,
    }
}

/// Bulgarian text subtitles whose name does not match a video (next to it or in a Subs folder), by video (lower-case path).
fn stray_bg_subs(fs: &dyn Fs, roots: &[&Path], out: &mut Vec<Skip>) -> Result<HashMap<String, Vec<PathBuf>>, String> {
    let (mut files, mut seen) = (Vec::new(), HashSet::new());
    for r in roots {
        let f = fs.walk(r)?;
        files.extend(f.into_iter().map(|e| e.path).filter(|p| seen.insert(low(p))));
    }
    files.sort();
    let mut vids: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
    for p in files.iter().filter(|p| is_video(&ext_of(p)) && !is_sample(&stem_of(p))) {
        vids.entry(p.parent().unwrap_or(p).to_path_buf()).or_default().push(p.clone());
    }
    let mut map: HashMap<String, Vec<PathBuf>> = HashMap::new();
    for p in files.iter().filter(|p| is_text_sub(&ext_of(p))) {
        let Some(mut owner) = p.parent() else { continue };
        let in_subdir = SUB_DIRS.contains(&fname(owner).to_lowercase().as_str());
        if in_subdir {
            owner = owner.parent().unwrap_or(owner);
        }
        let Some(vs) = vids.get(owner) else { continue };
        let n = fname(p).to_lowercase();
        if !in_subdir && vs.iter().any(|v| n.starts_with(&(stem_of(v).to_lowercase() + "."))) {
            continue; // already named like its video
        }
        if !looks_bulgarian_bytes(&fs.head(p, 16_000)) {
            continue;
        }
        match pair(p, vs) {
            Some(v) => map.entry(low(v)).or_default().push(p.clone()),
            None => out.push(Skip { path: s(p), why: "Bulgarian subtitle, but it is not clear which video it belongs to".into() }),
        }
    }
    Ok(map)
}

/// Files next to `video` whose name is `<video stem>.<something>` (subtitles, .nfo, ...), unless another
/// video in the folder has a longer matching name. Never other videos.
fn companions(ix: &Indexed, video: &Path) -> Vec<PathBuf> {
    let Some(dir) = video.parent() else { return vec![] };
    let files = ix.files_in(dir);
    let stems: Vec<String> = files
        .iter()
        .filter(|p| is_video(&ext_of(p)))
        .map(|p| p.file_stem().unwrap_or_default().to_string_lossy().to_lowercase() + ".")
        .collect();
    let me = video.file_stem().unwrap_or_default().to_string_lossy().to_lowercase() + ".";
    files
        .into_iter()
        .filter(|p| {
            let n = fname(p).to_lowercase();
            !is_video(&ext_of(p)) && n.starts_with(&me) && stems.iter().all(|o| o.len() <= me.len() || !n.starts_with(o.as_str()))
        })
        .collect()
}

struct Planner<'a> {
    ix: &'a Indexed<'a>,
    claimed: HashSet<String>,
    /// Bulgarian subtitles to give the video's name (Match subtitle names).
    stray: HashMap<String, Vec<PathBuf>>,
    out: Preview,
    o: &'a Options,
}

impl Planner<'_> {
    fn skip(&mut self, p: &Path, why: &str) {
        self.out.skipped.push(Skip { path: s(p), why: why.into() });
    }
    /// Is `to` free (on disk and in this plan)? A change of letter case only is fine.
    fn free(&self, from: &Path, to: &Path) -> bool {
        let same = low(from) == low(to);
        (same || !self.ix.exists(to)) && !self.claimed.contains(&low(to))
    }
    /// Renames `video` (and its companions) to `dir/new_stem.ext`. Returns the steps, or why not.
    /// Stray Bulgarian subtitles (Match subtitle names) go to `dir/new_stem.bg.<ext>`.
    fn file_steps(&mut self, video: &Path, dir: &Path, new_stem: &str) -> Result<(Vec<Moved>, Vec<String>), String> {
        let stem = stem_of(video);
        let ext = video.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
        let comp = companions(self.ix, video);
        let subs = comp.iter().filter(|c| is_sub(&ext_of(c))).count();
        let moving = Some(dir) != video.parent() || new_stem != stem;
        if subs > 0 && !self.o.with_subs && moving {
            return Err(format!("has {subs} subtitle file(s); tick “Take subtitles along” to include it"));
        }
        let mut steps = vec![(video.to_path_buf(), dir.join(format!("{new_stem}{ext}")))];
        for c in &comp {
            let n = fname(c);
            steps.push((c.clone(), dir.join(format!("{new_stem}{}", &n[stem.len()..]))));
        }
        steps.retain(|(a, b)| a != b);
        for (a, b) in &steps {
            if !self.free(a, b) {
                return Err(format!("the new name is already taken: {}", s(b)));
            }
        }
        let mut notes = Vec::new();
        if subs > 0 && moving {
            notes.push(format!("{subs} subtitle file(s) renamed too"));
        }
        let stray = self.stray.remove(&low(video)).unwrap_or_default();
        let mut has_bg = !stray.is_empty() && comp.iter().any(|c| is_sub(&ext_of(c)) && (bg_sub_tag(&stem_of(c)) || looks_bulgarian_bytes(&self.ix.head(c, 60_000))));
        for x in stray {
            let to = dir.join(format!("{new_stem}.bg.{}", ext_of(&x)));
            if has_bg {
                self.skip(&x, "the video already has a Bulgarian subtitle");
            } else if !self.free(&x, &to) || steps.iter().any(|(_, b)| low(b) == low(&to)) {
                self.skip(&x, &format!("{} already exists", fname(&to)));
            } else {
                let from_rel = x.strip_prefix(video.parent().unwrap_or(dir)).map_or(fname(&x), s);
                notes.push(format!("Bulgarian subtitle “{from_rel}” → “{}”", fname(&to)));
                steps.push((x, to));
                has_bg = true;
            }
        }
        if comp.len() > subs {
            notes.push(format!("{} other file(s) with the same name too", comp.len() - subs));
        }
        Ok((steps.into_iter().map(|(a, b)| Moved { from: s(&a), to: s(&b) }).collect(), notes))
    }
    fn push(&mut self, kind: &str, group: &str, from: &Path, to: PathBuf, steps: Vec<Moved>, notes: Vec<String>) {
        if steps.is_empty() {
            return;
        }
        for st in &steps {
            self.claimed.insert(st.to.to_lowercase());
        }
        self.out.items.push(Item { kind: kind.into(), group: group.into(), from: s(from), to: s(&to), notes, steps });
    }
}

/// Number of video files (not samples) inside each folder under `root`, counting sub-folders too.
fn video_counts(fs: &dyn Fs, root: &Path) -> Result<HashMap<PathBuf, usize>, String> {
    let files: Vec<PathBuf> = fs.walk(root)?.into_iter().map(|e| e.path).collect();
    let mut n = HashMap::new();
    for f in files.iter().filter(|f| is_video(&ext_of(f)) && !fname(f).to_lowercase().contains("sample")) {
        let mut d = f.parent();
        while let Some(x) = d.filter(|x| x.starts_with(root) && *x != root) {
            *n.entry(x.to_path_buf()).or_insert(0) += 1;
            d = x.parent();
        }
    }
    Ok(n)
}

/// TMDB title/year for `key` when it is the same title as the file's (only fixes capitals and punctuation).
fn better(titles: &HashMap<String, (String, String)>, key: &str, title: &str, year: &str) -> (String, String) {
    match titles.get(key) {
        Some((t, y)) if !t.is_empty() && norm(t) == norm(title) => (t.clone(), if year.is_empty() { y.clone() } else { year.into() }),
        _ => (title.into(), year.into()),
    }
}

/// What Organize would change. `titles`: TMDB title and year by library key (may be empty).
/// Walks each root once (`Indexed`), so a NAS is not asked again for every name check.
pub fn plan(fs: &dyn Fs, movie_root: &Path, tv_roots: &[&Path], titles: &HashMap<String, (String, String)>, o: &Options) -> Result<Preview, String> {
    let ix = Indexed::new(fs);
    let mut pl = Planner { ix: &ix, claimed: HashSet::new(), stray: HashMap::new(), out: Preview::default(), o };
    if o.match_subs {
        let mut roots: Vec<&Path> = vec![movie_root];
        roots.extend(tv_roots.iter().copied().filter(|r| o.tv || *r == movie_root));
        pl.stray = stray_bg_subs(&ix, &roots, &mut pl.out.skipped)?;
    }
    let counts = video_counts(&ix, movie_root)?;
    for m in movie_files_in(&ix, movie_root)? {
        let video = PathBuf::from(&m.path);
        let dir = video.parent().unwrap_or(movie_root).to_path_buf();
        if norm(&m.title).is_empty() {
            pl.skip(&video, "no title found in the name");
            continue;
        }
        let (title, year) = better(titles, &m.key, &m.title, &m.year);
        let loose = dir == movie_root;
        // no TMDB title: the folder's spelling is usually nicer ("6 Underground" vs "6 underground")
        let tmdb = titles.get(&m.key).is_some_and(|(t, _)| norm(t) == norm(&m.title));
        let title = match parse_name(&fname(&dir)).0 {
            dt if !loose && !tmdb && norm(&dt) == norm(&title) => dt,
            _ => title,
        };
        let stem = video.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let bg = bg_audio_tag(&stem) || (!loose && bg_audio_tag(&fname(&dir)));
        let new_stem = movie_name(&title, &year, &m.edition, &m.tags, bg);
        let folder = movie_name(&title, &year, &m.edition, &m.res_tag, false);
        let target_dir = if loose && o.subfolders { movie_root.join(&folder) } else { dir.clone() };
        let (mut steps, mut notes) = match pl.file_steps(&video, &target_dir, &new_stem) {
            Ok(x) => x,
            Err(why) if loose => {
                pl.skip(&video, &why);
                continue;
            }
            Err(why) => {
                // keep the name, but still match stray Bulgarian subtitles to it
                let (st, mut n) = pl.file_steps(&video, &dir, &stem).unwrap_or_default();
                n.insert(0, format!("File name kept: {why}"));
                (st, n)
            }
        };
        let mut final_video = PathBuf::from(steps.first().map_or(m.path.clone(), |st| st.to.clone()));
        if steps.first().is_some_and(|st| st.from != m.path) {
            final_video = video.clone(); // first step is a companion: video name was already clean
        }
        if loose && o.subfolders {
            notes.insert(0, format!("Moved into the new folder “{folder}”"));
        }
        if !loose && o.rename_folders && fname(&dir) != folder && !is_season_dir(&fname(&dir)) {
            let new_dir = dir.with_file_name(&folder);
            if counts.get(&dir).copied().unwrap_or(0) != 1 {
                notes.push("Folder name kept: it holds more than one video".into());
            } else if !pl.free(&dir, &new_dir) {
                notes.push(format!("Folder name kept: “{folder}” already exists"));
            } else {
                steps.push(Moved { from: s(&dir), to: s(&new_dir) });
                notes.insert(0, format!("Folder renamed to “{folder}”"));
                final_video = new_dir.join(final_video.strip_prefix(&dir).unwrap_or(&final_video));
            }
        }
        if steps.is_empty() && notes.first().is_some_and(|n| n.starts_with("File name kept")) {
            pl.skip(&video, notes[0].trim_start_matches("File name kept: "));
            continue;
        }
        pl.push("movie", "", &video, final_video, steps, notes);
    }
    if o.tv {
        plan_tv(&mut pl, tv_roots, titles)?;
    }
    Ok(pl.out)
}

fn plan_tv(pl: &mut Planner, roots: &[&Path], titles: &HashMap<String, (String, String)>) -> Result<(), String> {
    let mut seen = HashSet::new();
    let multi = regex::Regex::new(r"(?i)^[ ._-]?E\d{1,3}").unwrap();
    for root in roots {
        let mut files: Vec<PathBuf> = pl.ix.walk(root)?.into_iter().map(|e| e.path).collect();
        files.sort();
        for p in files {
            let base = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let Some((at, end, season, ep)) = episode_span(&base) else { continue };
            if !is_video(&ext_of(&p)) || base.to_lowercase().contains("sample") || !seen.insert(low(&p)) {
                continue;
            }
            let rest = &base[end..];
            if multi.is_match(rest) {
                pl.skip(&p, "file with more than one episode, left as it is");
                continue;
            }
            let parent = p.parent().unwrap_or(root).to_path_buf();
            let show_dir = if is_season_dir(&fname(&parent)) && parent != *root { parent.parent().unwrap_or(root).to_path_buf() } else { parent.clone() };
            let mut title = parse_name(&base[..at]).0;
            if norm(&title).is_empty() && show_dir != *root {
                title = parse_name(&fname(&show_dir)).0;
            }
            if norm(&title).is_empty() {
                pl.skip(&p, "no show name found");
                continue;
            }
            let (title, _) = better(titles, &format!("tv:{}", norm(&title)), &title, "");
            let (eptitle, _, cut) = parse_name(rest);
            let eptitle = if cut < rest.len() && !norm(&eptitle).is_empty() { format!(" - {eptitle}") } else { String::new() };
            let new_stem = safe_name(&format!("{title} - S{season:02}E{ep:02}{eptitle}{}", bracket(&name_tags(rest))));
            let loose = parent == **root;
            let dir = if loose && pl.o.subfolders { root.join(safe_name(&title)).join(format!("Season {season:02}")) } else { parent };
            match pl.file_steps(&p, &dir, &new_stem) {
                Ok((steps, mut notes)) => {
                    if loose && pl.o.subfolders {
                        notes.insert(0, format!("Moved into “{}\\Season {season:02}”", safe_name(&title)));
                    }
                    let to = PathBuf::from(steps.first().map_or(s(&p), |st| st.to.clone()));
                    let to = if steps.first().is_some_and(|st| Path::new(&st.from) != p) { p.clone() } else { to };
                    pl.push("tv", &title, &p, to, steps, notes);
                }
                Err(why) => pl.skip(&p, &why),
            }
        }
    }
    Ok(())
}

fn inside(roots: &[&Path], p: &Path) -> bool {
    roots.iter().any(|r| {
        p.strip_prefix(r).is_ok_and(|rel| rel.components().next().is_some() && rel.components().all(|c| matches!(c, Component::Normal(_))))
    })
}

/// Runs the steps of each item. An item stops at its first problem. Never overwrites.
/// Returns what was done (for undo) and the problems.
pub fn apply(fs: &dyn Fs, roots: &[&Path], items: &[Item]) -> (Vec<Moved>, Vec<String>) {
    let (mut done, mut errs) = (Vec::new(), Vec::new());
    for it in items {
        for st in &it.steps {
            let (from, to) = (Path::new(&st.from), Path::new(&st.to));
            let r = if !inside(roots, from) || !inside(roots, to) {
                Err("not inside your movie or TV folder".to_string())
            } else if !fs.exists(from) {
                Err("not found any more".into())
            } else if fs.exists(to) && low(from) != low(to) {
                Err(format!("{} already exists", st.to))
            } else {
                move_to(fs, from, to)
            };
            match r {
                Ok(()) => done.push(st.clone()),
                Err(e) => {
                    errs.push(format!("Skipped {}: {e}.", st.from));
                    break;
                }
            }
        }
    }
    (done, errs)
}

/// Puts things back, newest first. Never overwrites. Folders that Organize made and that are now empty are removed.
pub fn undo(fs: &dyn Fs, roots: &[&Path], moves: &[Moved]) -> (usize, Vec<String>) {
    let (mut n, mut errs) = (0, Vec::new());
    for m in moves.iter().rev() {
        let (from, to) = (Path::new(&m.from), Path::new(&m.to));
        if fs.exists(from) && low(from) != low(to) {
            errs.push(format!("Not put back, something is already at {}.", m.from));
        } else if !fs.exists(to) {
            errs.push(format!("Not found any more: {}.", m.to));
        } else {
            match move_to(fs, to, from) {
                Ok(()) => {
                    n += 1;
                    // remove now-empty folders it created (e.g. Show\Season 01), never a root
                    let mut d = to.parent();
                    while let Some(x) = d.filter(|x| inside(roots, x) && !from.starts_with(x)) {
                        if !fs.remove_empty_dir(x) {
                            break;
                        }
                        d = x.parent();
                    }
                }
                Err(e) => errs.push(format!("Could not put back {}: {e}.", m.to)),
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
    fn touch(r: &Path, rel: &str) -> PathBuf {
        let p = rel.split('/').fold(r.to_path_buf(), |p, s| p.join(s));
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, b"x").unwrap();
        p
    }
    fn names(pv: &Preview) -> Vec<(String, String)> {
        let mut v: Vec<_> = pv.items.iter().map(|i| (fname(Path::new(&i.from)), i.to.clone())).collect();
        v.sort();
        v
    }

    #[test]
    fn movies_plan_apply_undo() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        touch(r, "Argylle.2024.1080p.WEB-DL.mkv");
        touch(r, "spider.man.no.way.home.2021.2160p.HDR.mkv");
        touch(r, "Dune.2021.720p.BG.Audio.mkv");
        let subbed = touch(r, "Old Stuff/Heat.1995.1080p.BluRay.mkv");
        touch(r, "Old Stuff/Heat.1995.1080p.BluRay.bg.srt");
        touch(r, "Old Stuff/Heat.1995.1080p.BluRay.nfo");
        touch(r, "Two/A.2001.mkv");
        touch(r, "Two/B.2002.mkv");
        touch(r, "Clean (2020) [1080p]/Clean (2020) [1080p WEB-DL].mkv");
        touch(r, "Dune (2021) [720p]/Dune (2021) [720p] [BG Audio].mkv"); // name taken
        touch(r, "Heat (1995) [1080i]/watgw.mkv"); // junk name: title from the folder
        touch(r, "AVP Alien vs Predator (2004) UNRATED [1080p]/AVP.Alien.vs.Predator.2004.UNRATED.1080p.BluRay.x264.DTS-FGT.mkv");
        touch(r, "6 Underground (2019) [1080p]/6.underground.2019.internal.1080p.web.x264-strife.mkv");
        touch(r, "Ant Man (2023) IMAX [2160p]/Ant.Man.2023.2160p.WEB-DL.mkv"); // edition only in the folder
        touch(r, "RIDERS OF JUSTICE (2020) [1080p]/Riders of Justice (2020) [1080p WEB-DL].mkv"); // already TMDB spelling
        touch(r, "Silo.S01E02.mkv");
        let mut titles = HashMap::new();
        titles.insert("ridersofjustice2020".to_string(), ("Riders of Justice".to_string(), "2020".to_string()));
        titles.insert("spidermannowayhome2021".to_string(), ("Spider-Man: No Way Home".to_string(), "2021".to_string()));
        let o = Options { rename_folders: true, tv: false, ..Default::default() };
        let pv = plan(&LocalFs, r, &[], &titles, &o).unwrap();
        let n = names(&pv);
        let j = |p: &str| s(&p.split('/').fold(r.to_path_buf(), |p, s| p.join(s)));
        assert!(n.contains(&("Argylle.2024.1080p.WEB-DL.mkv".into(), j("Argylle (2024) [1080p]/Argylle (2024) [1080p WEB-DL].mkv"))));
        assert!(n.contains(&("spider.man.no.way.home.2021.2160p.HDR.mkv".into(), j("Spider-Man - No Way Home (2021) [2160p]/Spider-Man - No Way Home (2021) [2160p HDR].mkv"))));
        // subtitles not allowed: file kept, folder renamed
        let heat = pv.items.iter().find(|i| i.from == s(&subbed)).unwrap();
        assert_eq!(heat.to, j("Heat (1995) [1080p]/Heat.1995.1080p.BluRay.mkv"));
        let to_of = |end: &str| pv.items.iter().find(|i| i.from.ends_with(end)).unwrap().to.clone();
        assert_eq!(to_of("FGT.mkv"), j("AVP Alien vs Predator (2004) UNRATED [1080p]/AVP Alien vs Predator (2004) UNRATED [1080p BluRay].mkv"));
        assert_eq!(to_of("strife.mkv"), j("6 Underground (2019) [1080p]/6 Underground (2019) [1080p WEB].mkv"));
        assert_eq!(to_of("Ant.Man.2023.2160p.WEB-DL.mkv"), j("Ant Man (2023) IMAX [2160p]/Ant Man (2023) IMAX [2160p WEB-DL].mkv"));
        assert!(!pv.items.iter().any(|i| i.steps.iter().any(|st| st.from.ends_with("IMAX [2160p]")))); // folder already right
        assert!(!pv.items.iter().flat_map(|i| &i.steps).any(|st| st.from.ends_with("Riders of Justice (2020) [1080p WEB-DL].mkv")), "TMDB spelling must not be replaced by the folder's");
        let junk = pv.items.iter().find(|i| i.from.ends_with("watgw.mkv")).unwrap();
        assert_eq!(junk.to, j("Heat (1995) [1080i]/Heat (1995) [1080i].mkv"));
        assert_eq!(heat.steps.len(), 1);
        assert!(pv.skipped.iter().any(|k| k.path.ends_with("Dune.2021.720p.BG.Audio.mkv")));
        // two movies in one folder: files renamed, folder kept
        let a = pv.items.iter().find(|i| i.from.ends_with("A.2001.mkv")).unwrap();
        assert_eq!(a.to, j("Two/A (2001).mkv"));
        assert!(!pv.items.iter().any(|i| i.from.contains("Clean")));

        let (done, errs) = apply(&LocalFs, &[r], &pv.items);
        assert!(errs.is_empty(), "{errs:?}");
        assert!(r.join("Heat (1995) [1080p]").join("Heat.1995.1080p.BluRay.bg.srt").exists());
        // running again finds nothing new (except the skipped one)
        let again = plan(&LocalFs, r, &[], &titles, &o).unwrap();
        assert!(again.items.is_empty(), "{:?}", names(&again));
        let (back, errs) = undo(&LocalFs, &[r], &done);
        assert!(errs.is_empty() && back == done.len());
        assert!(subbed.exists() && r.join("Argylle.2024.1080p.WEB-DL.mkv").exists());
        assert!(!r.join("Argylle (2024) [1080p]").exists() && !r.join("Heat (1995) [1080p]").exists());

        // with subtitles: renamed together
        let o = Options { with_subs: true, tv: false, ..Default::default() };
        let pv = plan(&LocalFs, r, &[], &titles, &o).unwrap();
        let heat = pv.items.iter().find(|i| i.from == s(&subbed)).unwrap();
        assert_eq!(heat.steps.len(), 3);
        assert!(heat.steps.iter().any(|st| st.to.ends_with("Heat (1995) [1080p BluRay].bg.srt")));
        // apply refuses paths outside the roots and never overwrites
        let bad = Item { kind: "movie".into(), group: "".into(), from: "".into(), to: "".into(), notes: vec![], steps: vec![Moved { from: j("Two/A.2001.mkv"), to: j("Two/B.2002.mkv") }, Moved { from: "/etc/x".into(), to: j("x") }] };
        let (done, errs) = apply(&LocalFs, &[r], &[bad]);
        assert!(done.is_empty() && errs.len() == 1);
    }

    #[test]
    fn tv_episodes() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        touch(r, "Silo.S01E02.Holiday.1080p.WEB-DL.mkv");
        touch(r, "Silo/Season 2/silo.s02e01.2160p.mkv");
        touch(r, "The Office/S03/S03E04.mkv");
        touch(r, "Show.S01E01E02.mkv");
        let pv = plan(&LocalFs, r, &[r], &HashMap::new(), &Options { subfolders: true, ..Default::default() }).unwrap();
        let j = |p: &str| s(&p.split('/').fold(r.to_path_buf(), |p, s| p.join(s)));
        let n: Vec<_> = pv.items.iter().map(|i| i.to.clone()).collect();
        assert!(n.contains(&j("Silo/Season 01/Silo - S01E02 - Holiday [1080p WEB-DL].mkv")), "{n:?}");
        assert!(n.contains(&j("Silo/Season 2/silo - S02E01 [2160p].mkv")), "{n:?}");
        assert!(n.contains(&j("The Office/S03/The Office - S03E04.mkv")), "{n:?}");
        assert!(pv.skipped.iter().any(|k| k.path.ends_with("Show.S01E01E02.mkv")));
        assert!(pv.items.iter().all(|i| i.kind == "tv"));
        let (done, errs) = apply(&LocalFs, &[r], &pv.items);
        assert!(errs.is_empty());
        undo(&LocalFs, &[r], &done);
        assert!(r.join("Silo.S01E02.Holiday.1080p.WEB-DL.mkv").exists() && !r.join("Silo").join("Season 01").exists());
        assert!(r.join("Silo").join("Season 2").exists());
    }

    #[test]
    fn clean_names_parse_back() {
        let n = movie_name("Spider-Man - No Way Home", "2021", "", &name_tags("2160p.UHD.BluRay.REMUX.HDR"), true);
        assert_eq!(n, "Spider-Man - No Way Home (2021) [2160p REMUX HDR] [BG Audio]");
        let (t, y, cut) = parse_name(&n);
        assert_eq!((t.as_str(), y.as_str()), ("Spider-Man - No Way Home", "2021"));
        assert_eq!(quality(&n[cut..]), quality("2160p.UHD.REMUX.HDR"));
        assert!(hdr(&n) && bg_audio_tag(&n));
        assert_eq!(safe_name("What? A: Movie. "), "What A - Movie");
    }

    fn bg_text() -> Vec<u8> {
        "1\n00:00:01,000 --> 00:00:02,000\nЗдравей, как си днес? Добре съм, благодаря.\n\n".repeat(20).into_bytes()
    }
    fn write(r: &Path, rel: &str, b: &[u8]) -> PathBuf {
        let p = touch(r, rel);
        fs::write(&p, b).unwrap();
        p
    }

    #[test]
    fn match_subtitle_names() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        let bg = bg_text();
        touch(r, "Heat (1995) [1080p]/Heat (1995) [1080p BluRay].mkv");
        let yts = write(r, "Heat (1995) [1080p]/Subs/2_Bulgarian.srt", &bg);
        write(r, "Heat (1995) [1080p]/Subs/3_English.srt", &"Hello there my friend. ".repeat(30).into_bytes());
        touch(r, "Star.Wars.1977.1080p.mkv");
        touch(r, "Star.Wars.The.Empire.Strikes.Back.1980.1080p.mkv");
        let sw = write(r, "star_wars_bg.srt", &bg);
        let esb = write(r, "star wars the empire strikes back.srt", &bg);
        write(r, "random_bg.srt", &bg); // which video? unknown
        touch(r, "Dune (2021) [720p]/Dune (2021) [720p].mkv");
        write(r, "Dune (2021) [720p]/Dune (2021) [720p].bg.srt", &bg);
        let extra = write(r, "Dune (2021) [720p]/dune.bulgarian.srt", &bg); // already has one
        touch(r, "Silo/Season 01/Silo - S01E01.mkv");
        touch(r, "Silo/Season 01/Silo - S01E02.mkv");
        let e2 = write(r, "Silo/Season 01/silo.s01e02.bg.srt", &bg);

        // off: nothing about subtitles
        let off = plan(&LocalFs, r, &[r], &HashMap::new(), &Options { subfolders: false, ..Default::default() }).unwrap();
        assert!(off.items.iter().all(|i| i.steps.iter().all(|st| !st.from.ends_with(".srt"))));

        let o = Options { subfolders: false, match_subs: true, ..Default::default() };
        let pv = plan(&LocalFs, r, &[r], &HashMap::new(), &o).unwrap();
        let to = |p: &PathBuf| pv.items.iter().flat_map(|i| &i.steps).find(|st| st.from == s(p)).map(|st| st.to.clone());
        let j = |p: &str| s(&p.split('/').fold(r.to_path_buf(), |p, s| p.join(s)));
        assert_eq!(to(&yts), Some(j("Heat (1995) [1080p]/Heat (1995) [1080p BluRay].bg.srt")));
        assert_eq!(to(&sw), Some(j("Star Wars (1977) [1080p].bg.srt")));
        assert_eq!(to(&esb), Some(j("Star Wars The Empire Strikes Back (1980) [1080p].bg.srt")));
        assert_eq!(to(&e2), Some(j("Silo/Season 01/Silo - S01E02.bg.srt")));
        assert!(to(&extra).is_none());
        for w in ["random_bg.srt", "dune.bulgarian.srt"] {
            assert!(pv.skipped.iter().any(|k| k.path.ends_with(w)), "{w}: {:?}", pv.skipped);
        }
        assert!(!pv.items.iter().flat_map(|i| &i.steps).any(|st| st.from.ends_with("3_English.srt")));
        let (done, errs) = apply(&LocalFs, &[r], &pv.items);
        assert!(errs.is_empty(), "{errs:?}");
        assert!(Path::new(&j("Heat (1995) [1080p]/Heat (1995) [1080p BluRay].bg.srt")).exists());
        // second run: subtitles are matched now
        let again = plan(&LocalFs, r, &[r], &HashMap::new(), &o).unwrap();
        assert!(!again.items.iter().flat_map(|i| &i.steps).any(|st| st.from.ends_with(".srt")), "{:?}", names(&again));
        undo(&LocalFs, &[r], &done);
        assert!(yts.exists() && sw.exists() && e2.exists() && r.join("Heat (1995) [1080p]").join("Subs").exists());
    }

    #[test]
    fn subtitles_kept_when_name_kept() {
        // with_subs off: the movie keeps its name, but a stray Bulgarian subtitle still gets that name
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        touch(r, "Old/Heat.1995.1080p.BluRay.mkv");
        touch(r, "Old/Heat.1995.1080p.BluRay.en.srt");
        let b = write(r, "Old/Subs/Bulgarian.srt", &bg_text());
        let o = Options { match_subs: true, tv: false, ..Default::default() };
        let pv = plan(&LocalFs, r, &[], &HashMap::new(), &o).unwrap();
        assert_eq!(pv.items.len(), 1);
        assert_eq!(pv.items[0].steps.len(), 1);
        assert_eq!(pv.items[0].steps[0].from, s(&b));
        assert!(pv.items[0].steps[0].to.ends_with("Heat.1995.1080p.BluRay.bg.srt"));
        assert!(pv.items[0].notes[0].starts_with("File name kept"));
    }
    #[test]
    fn works_on_a_nas_fs() {
        use crate::fsx::MemFs;
        let f = |p: &str, n: usize| (PathBuf::from(p), vec![0u8; n], 0);
        let fs = MemFs::new(vec![
            f("/nas/v/M/Heat.1995.1080p.BluRay.mkv", 10),
            f("/nas/v/M/Heat.1995.1080p.BluRay.srt", 1),
            f("/nas/v/M/Heat (1995)/Heat.1995.720p.mkv", 5),
        ]);
        let r = Path::new("/nas/v/M");
        let g = crate::dups::find_duplicates(&fs, r, false).unwrap();
        assert_eq!(g.len(), 1);
        let keep = g[0].copies[0].path.clone();
        let other = g[0].copies[1].path.clone();
        let (moved, errs) = crate::dups::move_extras(&fs, r, &[crate::dups::Plan { keep: keep.clone(), moves: vec![other.clone()] }]);
        assert!(errs.is_empty() && moved.len() == 1 && moved[0].to.contains("_Duplicates"));
        let o = Options { with_subs: true, ..Default::default() };
        let pv = plan(&fs, r, &[], &HashMap::new(), &o).unwrap();
        let (done, errs) = apply(&fs, &[r], &pv.items);
        assert!(errs.is_empty(), "{errs:?}");
        assert!(fs.is_file(Path::new("/nas/v/M/Heat (1995) [1080p]/Heat (1995) [1080p BluRay].mkv")));
        assert!(fs.is_file(Path::new("/nas/v/M/Heat (1995) [1080p]/Heat (1995) [1080p BluRay].srt")));
        let (n, errs) = undo(&fs, &[r], &done);
        assert!(errs.is_empty() && n == done.len() && fs.is_file(Path::new(&keep)));
        let (n, _) = crate::dups::undo(&fs, &moved);
        assert!(n == 1 && fs.is_file(Path::new(&other)));
    }
}
