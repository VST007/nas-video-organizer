use crate::fsx::Fs;
use crate::name::check_bulgarian;
use serde_json::json;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

const UA: &str = "VideoOrganizer v1.0";

/// Subtitle bytes to text: UTF-8 when valid, otherwise Windows-1251 (common for old Bulgarian files).
pub fn decode_text(b: &[u8]) -> String {
    let b = b.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(b);
    match std::str::from_utf8(b) {
        Ok(s) => s.to_string(),
        Err(_) => encoding_rs::WINDOWS_1251.decode(b).0.into_owned(),
    }
}

/// Reads the start of a subtitle file and checks whether it is Bulgarian.
pub fn looks_bulgarian_file(p: &Path) -> bool {
    looks_bulgarian_head(p, 60_000)
}
/// Same, reading only the first `n` bytes (quicker for many files on a NAS).
pub fn looks_bulgarian_head(p: &Path, n: usize) -> bool {
    let mut buf = vec![0u8; n];
    let Ok(mut f) = std::fs::File::open(p) else { return false };
    let n = f.read(&mut buf).unwrap_or(0);
    looks_bulgarian_bytes(&buf[..n])
}
/// Is this (start of a) subtitle Bulgarian?
pub fn looks_bulgarian_bytes(b: &[u8]) -> bool {
    !b.is_empty() && check_bulgarian(&decode_text(b)).is_none()
}

pub struct OsAuth<'a> {
    pub api_key: &'a str,
    pub user: &'a str,
    pub pass: &'a str,
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout(Duration::from_secs(40)).build()
}
fn status_msg(e: ureq::Error, what: &str) -> String {
    match e {
        ureq::Error::Status(401, _) => format!("OpenSubtitles refused the {what} (check your API key, user name and password)."),
        ureq::Error::Status(406, _) => "OpenSubtitles daily download limit reached. Try again tomorrow.".into(),
        ureq::Error::Status(429, _) => "OpenSubtitles says too many requests. Wait a minute and retry.".into(),
        ureq::Error::Status(c, _) => format!("OpenSubtitles error {c} during {what}."),
        e => format!("Cannot reach OpenSubtitles: {e}"),
    }
}

/// Where a new subtitle goes: `<base>.srt` when `plain` and free, else `<base>.bg.srt`.
/// Existing files are never overwritten.
pub fn sub_dest(base: &Path, plain: bool) -> Result<PathBuf, String> {
    sub_dest_in(&crate::fsx::LocalFs, base, plain)
}
/// `sub_dest` through an `Fs` (also a NAS over SMB).
pub fn sub_dest_in(fs: &dyn Fs, base: &Path, plain: bool) -> Result<PathBuf, String> {
    let taken = |p: &PathBuf| fs.exists(p);
    let srt = PathBuf::from(format!("{}.srt", base.display()));
    let bg = PathBuf::from(format!("{}.bg.srt", base.display()));
    if plain && !taken(&srt) {
        return Ok(srt);
    }
    if !taken(&bg) {
        return Ok(bg);
    }
    Err(format!("{} already exists. Nothing was changed.", bg.file_name().unwrap_or_default().to_string_lossy()))
}

/// Downloads the best Bulgarian subtitle for a TMDB movie id and saves it (UTF-8) at `sub_dest(dest_base, plain)`.
pub fn download_bulgarian(a: &OsAuth, tmdb_id: u64, dest_base: &Path, plain: bool) -> Result<PathBuf, String> {
    download_bulgarian_in(&crate::fsx::LocalFs, a, tmdb_id, dest_base, plain)
}

/// Same, saving through an `Fs` (on Android: a new file on the NAS; existing files are never replaced).
pub fn download_bulgarian_in(fs: &dyn Fs, a: &OsAuth, tmdb_id: u64, dest_base: &Path, plain: bool) -> Result<PathBuf, String> {
    sub_dest_in(fs, dest_base, plain)?; // fail early if both names are taken
    let ag = agent();
    let login: serde_json::Value = ag
        .post("https://api.opensubtitles.com/api/v1/login")
        .set("Api-Key", a.api_key)
        .set("User-Agent", UA)
        .set("Accept", "application/json")
        .send_json(json!({"username": a.user, "password": a.pass}))
        .map_err(|e| status_msg(e, "login"))?
        .into_json()
        .map_err(|e| e.to_string())?;
    let token = login["token"].as_str().ok_or("OpenSubtitles gave no login token.")?;
    let host = login["base_url"].as_str().filter(|h| h.ends_with("opensubtitles.com")).unwrap_or("api.opensubtitles.com");
    let base = format!("https://{host}/api/v1");
    let auth = format!("Bearer {token}");

    let found: serde_json::Value = ag
        .get(&format!("{base}/subtitles"))
        .query("tmdb_id", &tmdb_id.to_string())
        .query("languages", "bg")
        .query("type", "movie")
        .set("Api-Key", a.api_key)
        .set("Authorization", &auth)
        .set("User-Agent", UA)
        .call()
        .map_err(|e| status_msg(e, "search"))?
        .into_json()
        .map_err(|e| e.to_string())?;
    let mut cands: Vec<(u64, u64)> = found["data"]
        .as_array()
        .map(|d| {
            d.iter()
                .filter_map(|x| {
                    let at = &x["attributes"];
                    Some((at["files"][0]["file_id"].as_u64()?, at["download_count"].as_u64().unwrap_or(0)))
                })
                .collect()
        })
        .unwrap_or_default();
    if cands.is_empty() {
        return Err("No Bulgarian subtitle found on OpenSubtitles for this movie.".into());
    }
    cands.sort_by(|x, y| y.1.cmp(&x.1));
    let mut last = String::new();
    for (file_id, _) in cands.into_iter().take(5) {
        let d: serde_json::Value = ag
            .post(&format!("{base}/download"))
            .set("Api-Key", a.api_key)
            .set("Authorization", &auth)
            .set("User-Agent", UA)
            .send_json(json!({"file_id": file_id}))
            .map_err(|e| status_msg(e, "download"))?
            .into_json()
            .map_err(|e| e.to_string())?;
        let link = d["link"].as_str().ok_or("OpenSubtitles gave no download link.")?;
        let mut bytes = Vec::new();
        ag.get(link).call().map_err(|e| e.to_string())?.into_reader().take(5_000_000).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        let text = decode_text(&bytes);
        match check_bulgarian(&text) {
            None => {
                let dest = sub_dest_in(fs, dest_base, plain)?; // re-check: never overwrite
                fs.create_new(&dest, text.as_bytes()).map_err(|e| format!("Cannot save the subtitle: {e}"))?;
                return Ok(dest);
            }
            Some(why) => last = why.to_string(),
        }
    }
    Err(format!("The subtitles found did not look Bulgarian. {last}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decodes_cp1251() {
        let (bytes, _, _) = encoding_rs::WINDOWS_1251.encode("Здравей");
        assert_eq!(decode_text(&bytes), "Здравей");
        assert_eq!(decode_text("\u{feff}ok".as_bytes()), "ok");
    }
    #[test]
    fn picks_free_name() {
        let d = tempfile::tempdir().unwrap();
        let base = d.path().join("Klara 2026");
        let name = |p: PathBuf| p.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(name(sub_dest(&base, true).unwrap()), "Klara 2026.srt");
        assert_eq!(name(sub_dest(&base, false).unwrap()), "Klara 2026.bg.srt");
        std::fs::write(d.path().join("Klara 2026.srt"), "x").unwrap();
        assert_eq!(name(sub_dest(&base, true).unwrap()), "Klara 2026.bg.srt");
        std::fs::write(d.path().join("Klara 2026.bg.srt"), "x").unwrap();
        assert!(sub_dest(&base, true).is_err());
    }
    #[test]
    fn picks_free_name_in_fs() {
        use crate::fsx::MemFs;
        let fs = MemFs::new(vec![(PathBuf::from("/n/s/M/Heat.mkv"), vec![1], 0)]);
        let base = Path::new("/n/s/M/Heat");
        let d = sub_dest_in(&fs, base, true).unwrap();
        assert_eq!(d, PathBuf::from("/n/s/M/Heat.srt"));
        fs.create_new(&d, b"x").unwrap();
        assert!(fs.create_new(&d, b"y").is_err());
        assert_eq!(sub_dest_in(&fs, base, true).unwrap(), PathBuf::from("/n/s/M/Heat.bg.srt"));
    }
}
