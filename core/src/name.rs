use regex::Regex;
use std::sync::OnceLock;

fn re(cell: &'static OnceLock<Regex>, p: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(p).unwrap())
}
macro_rules! rx {
    ($p:expr) => {{
        static C: OnceLock<Regex> = OnceLock::new();
        re(&C, $p)
    }};
}

/// Windows-safe file or folder name.
pub fn safe_name(s: &str) -> String {
    let s = s.replace(':', " -").replace(['<', '>', '"', '/', '\\', '|', '?', '*'], "");
    let s = rx!(r"\s+").replace_all(&s, " ");
    s.trim_matches(|c: char| c == ' ' || c == '.').to_string()
}

pub fn is_video(ext: &str) -> bool {
    matches!(ext, "mkv" | "mp4" | "avi" | "ts" | "m4v" | "mov" | "wmv")
}
pub fn is_sub(ext: &str) -> bool {
    matches!(ext, "srt" | "ass" | "ssa" | "vtt" | "sub" | "idx" | "sup")
}
/// Subtitle formats that are plain text (can be checked for Bulgarian).
pub fn is_text_sub(ext: &str) -> bool {
    matches!(ext, "srt" | "ass" | "ssa" | "vtt")
}
/// "sample" as a word in a file or folder name.
pub fn is_sample(s: &str) -> bool {
    rx!(r"(?i)(^|[^a-z])samples?([^a-z]|$)").is_match(s)
}
/// Adverts that download sites put next to movies (YTS.jpg, RARBG.txt, www.site.com.txt ...).
pub fn is_ad_name(s: &str) -> bool {
    rx!(r"(?i)yts|yify|rarbg|eztv|ettv|1337x|torrent|proxies|downloaded[ ._-]from|(^|[^a-z])www[.]|[.](com|org|net|mx|am|lt|to|ag)([^a-z]|$)").is_match(s)
}
pub fn is_episode(base: &str) -> bool {
    rx!(r"(?i)S\d{1,2}[ ._-]?E\d{1,3}|(?:^|[^a-z0-9])\d{1,2}x\d{2}(?:[^0-9]|$)").is_match(base)
}
/// Byte position where the episode marker starts, with (season, episode).
pub fn episode_at(base: &str) -> Option<(usize, u32, u32)> {
    episode_span(base).map(|(a, _, s, e)| (a, s, e))
}
/// (start, end, season, episode) of the episode marker.
pub fn episode_span(base: &str) -> Option<(usize, usize, u32, u32)> {
    let c = rx!(r"(?i)S(\d{1,2})[ ._-]?E(\d{1,3})|(?:^|[^a-z0-9])(\d{1,2})x(\d{2})(?:[^0-9]|$)").captures(base)?;
    let n = |a: usize, b: usize| c.get(a).or(c.get(b)).and_then(|m| m.as_str().parse().ok()).unwrap_or(0);
    let m = c.get(0)?;
    Some((m.start(), m.end(), n(1, 3), n(2, 4)))
}
pub fn is_season_dir(name: &str) -> bool {
    rx!(r"(?i)^((season|series|сезон)[ ._-]*\d{1,2}|s\d{1,2})$").is_match(name.trim())
}
pub fn bg_audio_tag(s: &str) -> bool {
    rx!(r"(?i)bg[ ._-]?aud|bulgarian").is_match(s)
}
pub fn bg_sub_tag(stem: &str) -> bool {
    rx!(r"(?i)(^|[ ._-])(bg|bul|bulgarian)([ ._-]|$)").is_match(stem)
}
pub fn hdr(s: &str) -> bool {
    rx!(r"(?i)(^|[^a-z0-9])(HDR(10)?\+?|DV|DoVi)([^a-z0-9]|$)").is_match(s)
}

fn alnum(b: u8) -> bool {
    b.is_ascii_alphanumeric()
}
fn boundary(s: &str, i: usize, j: usize) -> bool {
    let b = s.as_bytes();
    (i == 0 || !alnum(b[i - 1])) && (j == b.len() || !alnum(b[j]))
}
fn tidy(s: &str) -> String {
    let s = s.replace(['.', '_'], " ");
    let s = rx!(r"\s+").replace_all(&s, " ");
    s.trim_matches(|c| c == ' ' || c == '-' || c == '(' || c == '[').to_string()
}
fn current_year() -> u32 {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    1970 + (secs / 31_556_952) as u32
}

/// "Title.2023.1080p.WEB-DL" -> (title, year, byte position where the tags start)
pub fn parse_name(s: &str) -> (String, String, usize) {
    let tag_re = rx!(
        r"(?i)2160p|1080[pi]|720p|576p|480p|4K|UHD|REMUX|WEB-?DL|WEB-?Rip|Blu-?Ray|BRRip|BDRip|HDRip|HDTV|DVDRip"
    );
    let tag = tag_re
        .find_iter(s)
        .find(|m| boundary(s, m.start(), m.end()))
        .map_or(s.len(), |m| m.start());
    let max = current_year() + 1;
    let mut year = String::new();
    let mut yi = None;
    for m in rx!(r"(?:19|20)\d\d").find_iter(s) {
        let y: u32 = m.as_str().parse().unwrap_or(0);
        if m.start() > 0 && m.start() < tag && boundary(s, m.start(), m.end()) && y <= max {
            yi = Some(m.start());
            year = m.as_str().to_string();
        }
    }
    let cut = yi.unwrap_or(tag);
    (tidy(&s[..cut]), year, cut)
}

/// Lower-case letters and digits only, for matching titles.
pub fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect()
}

/// Returns None when the text looks Bulgarian, or the reason it does not.
pub fn check_bulgarian(text: &str) -> Option<&'static str> {
    const ODD: &str = "ыэёјљњђћџѓќѕіїєґЫЭЁЈЉЊЂЋЏЃЌЅІЇЄҐ";
    let (mut letters, mut cyr, mut odd) = (0u32, 0u32, 0u32);
    for c in text.chars().filter(|c| c.is_alphabetic()) {
        letters += 1;
        if ('\u{400}'..='\u{4FF}').contains(&c) {
            cyr += 1;
            if ODD.contains(c) {
                odd += 1;
            }
        }
    }
    if letters < 200 {
        Some("The file is very short.")
    } else if (cyr as f64) / (letters as f64) < 0.6 {
        Some("Most of the text is not in Cyrillic letters, so it is probably not Bulgarian.")
    } else if (odd as f64) / (cyr as f64) > 0.003 {
        Some("It contains letters Bulgarian does not use (Russian, Ukrainian, Serbian or Macedonian?).")
    } else {
        None
    }
}

/// (resolution, source, score) from the text after the title
pub fn quality(tail: &str) -> (u32, String, u32) {
    let res = if let Some(c) = rx!(r"(?i)(2160|1080|720|576|480)[pi]").captures(tail) {
        c[1].parse().unwrap_or(0)
    } else if rx!(r"(?i)(^|[^a-z0-9])(4K|UHD)([^a-z0-9]|$)").is_match(tail) {
        2160
    } else {
        0
    };
    let mut pts = match res {
        2160 => 400,
        1080 => 300,
        720 => 200,
        0 => 0,
        _ => 100,
    };
    let src_pts = |m: &str| match m.to_uppercase().replace('-', "").as_str() {
        "REMUX" => 90,
        "BLURAY" => 70,
        "BRRIP" | "BDRIP" => 60,
        "WEBDL" | "WEB" => 55,
        "WEBRIP" => 40,
        "HDTV" => 20,
        _ => 0,
    };
    // the best source word counts ("BluRay.REMUX" is a REMUX)
    // plain "WEB" counts only as a whole word
    let src = rx!(r"(?i)REMUX|Blu-?Ray|BRRip|BDRip|WEB-?DL|WEB-?Rip|HDTV|WEB")
        .find_iter(tail)
        .filter(|m| m.len() > 3 || boundary(tail, m.start(), m.end()))
        .map(|m| m.as_str().to_uppercase())
        .max_by_key(|m| src_pts(m))
        .unwrap_or_default();
    pts += src_pts(&src);
    if hdr(tail) {
        pts += 8;
    }
    (res, src, pts)
}

/// "1080p", "1080i", "2160p" (4K/UHD) or "".
pub fn res_tag(tail: &str) -> String {
    if let Some(c) = rx!(r"(?i)(2160|1080|720|576|480)([pi])").captures(tail) {
        format!("{}{}", &c[1], c[2].to_lowercase())
    } else if rx!(r"(?i)(^|[^a-z0-9])(4K|UHD)([^a-z0-9]|$)").is_match(tail) {
        "2160p".into()
    } else {
        String::new()
    }
}
/// Edition words, e.g. "UNRATED", "Extended Director's Cut" ("" when none).
pub fn edition(tail: &str) -> String {
    let re = rx!(r"(?i)UNRATED|UNCUT|EXTENDED|DIRECTOR'?S[ ._-]?CUT|REMASTERED|IMAX|THEATRICAL|CRITERION|SPECIAL[ ._-]EDITION|ULTIMATE[ ._-](?:CUT|EDITION)");
    let mut out: Vec<&str> = Vec::new();
    for m in re.find_iter(tail).filter(|m| boundary(tail, m.start(), m.end())) {
        let w = m.as_str().to_uppercase();
        let e = match w.chars().next().unwrap_or(' ') {
            _ if w.starts_with("DIRECTOR") => "Director's Cut",
            _ if w.starts_with("SPECIAL") => "Special Edition",
            _ if w.starts_with("ULTIMATE") => "Ultimate Edition",
            _ => match w.as_str() {
                "UNRATED" => "UNRATED",
                "UNCUT" => "UNCUT",
                "EXTENDED" => "Extended",
                "REMASTERED" => "Remastered",
                "IMAX" => "IMAX",
                "THEATRICAL" => "Theatrical",
                _ => "Criterion",
            },
        };
        if !out.contains(&e) {
            out.push(e);
        }
    }
    out.join(" ")
}

/// Tags for a clean file name: "1080p BluRay", "2160p REMUX HDR", "1080i HDTV". `quality()` reads them back.
pub fn name_tags(tail: &str) -> String {
    let (_, src, _) = quality(tail);
    let src = match src.replace('-', "").as_str() {
        "REMUX" => "REMUX",
        "BLURAY" => "BluRay",
        "BRRIP" => "BRRip",
        "BDRIP" => "BDRip",
        "WEBDL" => "WEB-DL",
        "WEBRIP" => "WEBRip",
        "WEB" => "WEB",
        "HDTV" => "HDTV",
        _ => "",
    };
    [res_tag(tail).as_str(), src, if hdr(tail) { "HDR" } else { "" }].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names() {
        let (t, y, _) = parse_name("A.Haunting.in.Venice.2023.1080p.WEB-DL");
        assert_eq!((t.as_str(), y.as_str()), ("A Haunting in Venice", "2023"));
        let (t, y, _) = parse_name("2012.2009.1080p.BluRay");
        assert_eq!((t.as_str(), y.as_str()), ("2012", "2009"));
        let (t, y, _) = parse_name("Argylle (2024) [1080p]");
        assert_eq!((t.as_str(), y.as_str()), ("Argylle", "2024"));
        assert!(is_episode("Silo.S01E02.1080p") && !is_episode("Se7en.1995"));
        assert_eq!(episode_at("Silo.S01E02.1080p"), Some((5, 1, 2)));
        assert_eq!(episode_at("Friends 3x07"), Some((7, 3, 7)));
        assert!(is_season_dir("Season 2") && is_season_dir("S01") && !is_season_dir("Silo"));
    }
    #[test]
    fn quality_and_bulgarian() {
        let (r, s, p) = quality("2160p REMUX HDR");
        assert_eq!((r, s.as_str(), p), (2160, "REMUX", 498));
        assert!(check_bulgarian(&"Здравей, как си днес? ".repeat(30)).is_none());
        assert!(check_bulgarian(&"Hello how are you today my friend ".repeat(30)).is_some());
        assert!(check_bulgarian(&"Привет, как дела? Ёлка ы э ".repeat(30)).is_some());
        assert!(bg_sub_tag("Movie.bg") && !bg_sub_tag("Movie.english"));
    }
    #[test]
    fn tags_parse_back() {
        for t in ["1080p.BluRay.x264", "2160p.UHD.REMUX.HDR", "720p.WEB-Rip", "1080i.HDTV", "4K.WEBDL.DV", "x264", "1080p.Blu-Ray"] {
            let n = name_tags(t);
            assert_eq!(quality(&n), (quality(t).0, quality(&n).1, quality(t).2), "{t} -> {n}");
        }
        assert_eq!(name_tags("1080i.HDTV"), "1080i HDTV");
        assert_eq!(name_tags("2160p.UHD.REMUX.HDR"), "2160p REMUX HDR");
        assert_eq!(name_tags("WEB-Rip.720p"), "720p WEBRip");
        assert_eq!(name_tags("internal.1080p.web.x264"), "1080p WEB");
        assert_eq!(quality("1080p.WEB").2, quality("1080p.WEB-DL").2);
        assert_eq!(quality("[1080p] Charlottes Webster").1, "");
        assert_eq!(edition("UNRATED.1080p.BluRay"), "UNRATED");
        assert_eq!(edition("Extended.Directors.Cut.1080p [UNRATED] Extended"), "Extended Director's Cut UNRATED");
        assert_eq!(edition("1080p.BluRay.x264"), "");
        assert!(is_sample("movie-sample") && is_sample("Sample") && !is_sample("Sampler"));
        assert!(is_ad_name("www.YTS.MX.jpg") && is_ad_name("RARBG.txt") && is_ad_name("YIFYStatus.com.txt") && !is_ad_name("poster.jpg"));
    }
}
