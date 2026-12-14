//! Watched marks shared by the Windows app and the phone: one small JSON file in the movie folder on the NAS.
//! Each mark has a time, so the newest change wins (also "not watched any more").
use crate::fsx::Fs;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The shared file, next to the movies (e.g. `Z:\Movies\.videoorganizer-watched.json`).
pub const FILE: &str = ".videoorganizer-watched.json";

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq)]
pub struct Mark {
    /// Watched (true) or marked not watched again (false).
    pub w: bool,
    /// Seconds since 1970 when it was set (0 = before marks had times).
    pub t: u64,
}

pub type Marks = BTreeMap<String, Mark>;

pub fn path(movie_root: &Path) -> PathBuf {
    movie_root.join(FILE)
}

/// Newest mark per movie; on equal times "watched" wins.
pub fn merge(a: &Marks, b: &Marks) -> Marks {
    let mut out = a.clone();
    for (k, m) in b {
        match out.get(k) {
            Some(o) if (o.t, o.w) >= (m.t, m.w) => {}
            _ => {
                out.insert(k.clone(), *m);
            }
        }
    }
    out
}

/// Reads the shared file, merges it with `local` and writes it back when something changed.
/// When the NAS cannot be read, nothing is written (so marks from the other device are never lost).
pub fn sync(fs: &dyn Fs, movie_root: &Path, local: &Marks) -> Result<Marks, String> {
    let p = path(movie_root);
    let remote: Marks = match fs.read_file(&p)? {
        Some(b) => serde_json::from_slice(&b).map_err(|e| format!("{FILE} is damaged ({e}); not changed."))?,
        None => Marks::new(),
    };
    let all = merge(&remote, local);
    if all != remote {
        let s = serde_json::to_vec_pretty(&all).map_err(|e| e.to_string())?;
        fs.put_app_file(&p, &s)?;
    }
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsx::MemFs;
    fn m(w: bool, t: u64) -> Mark {
        Mark { w, t }
    }
    #[test]
    fn newest_wins_and_file_is_shared() {
        let fs = MemFs::new(vec![(PathBuf::from("/n/s/M/A (2000)/A.mkv"), vec![1], 0)]);
        let root = Path::new("/n/s/M");
        let pc: Marks = [("a|2000".into(), m(true, 10)), ("b|2001".into(), m(true, 0))].into();
        assert_eq!(sync(&fs, root, &pc).unwrap(), pc); // file created
        let phone: Marks = [("a|2000".into(), m(false, 20)), ("c|2002".into(), m(true, 5))].into();
        let all = sync(&fs, root, &phone).unwrap();
        assert_eq!(all["a|2000"], m(false, 20));
        assert_eq!(all.len(), 3);
        assert_eq!(sync(&fs, root, &Marks::new()).unwrap(), all); // read back from the file
    }
}
