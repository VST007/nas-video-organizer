//! Reads the audio and subtitle track languages from a Matroska (.mkv) file header.
//! Only small reads near the start of the file (plus one seek when SeekHead points further on).
use serde::{Deserialize, Serialize};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Tracks {
    /// Language codes as written in the file, e.g. "eng", "bul" (or "bg").
    pub audio: Vec<String>,
    pub subs: Vec<String>,
    /// Every audio and subtitle track, in file order.
    pub details: Vec<Track>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Track {
    /// "audio" or "subs"
    pub kind: String,
    pub lang: String,
    /// Short codec name: AC3, DTS, TrueHD, AAC, SRT, PGS ...
    pub codec: String,
    pub channels: u32,
    pub default: bool,
    pub forced: bool,
    pub name: String,
}

/// Matroska CodecID -> short name.
pub fn codec_name(id: &str) -> String {
    let n = match id {
        "A_AC3" => "AC3",
        "A_EAC3" => "E-AC3",
        "A_TRUEHD" => "TrueHD",
        "A_FLAC" => "FLAC",
        "A_OPUS" => "Opus",
        "A_VORBIS" => "Vorbis",
        "A_MPEG/L3" => "MP3",
        "A_MPEG/L2" => "MP2",
        "S_TEXT/UTF8" | "S_TEXT/ASCII" => "SRT",
        "S_TEXT/ASS" | "S_ASS" => "ASS",
        "S_TEXT/SSA" | "S_SSA" => "SSA",
        "S_TEXT/WEBVTT" => "VTT",
        "S_HDMV/PGS" => "PGS",
        "S_VOBSUB" => "VobSub",
        "S_DVBSUB" => "DVB",
        _ if id.starts_with("A_DTS") => "DTS",
        _ if id.starts_with("A_AAC") => "AAC",
        _ if id.starts_with("A_PCM") => "PCM",
        _ => return id.get(2..).unwrap_or(id).to_string(),
    };
    n.into()
}

pub fn is_bg(lang: &str) -> bool {
    let l = lang.to_lowercase();
    l == "bul" || l == "bg" || l.starts_with("bg-") || l.contains("bulgarian")
}
impl Tracks {
    pub fn bg_audio(&self) -> bool {
        self.audio.iter().any(|l| is_bg(l))
    }
    pub fn bg_subs(&self) -> bool {
        self.subs.iter().any(|l| is_bg(l))
    }
}

const SEGMENT: u64 = 0x1853_8067;
const SEEKHEAD: u64 = 0x114D_9B74;
const SEEK: u64 = 0x4DBB;
const SEEK_ID: u64 = 0x53AB;
const SEEK_POS: u64 = 0x53AC;
const TRACKS: u64 = 0x1654_AE6B;
const CLUSTER: u64 = 0x1F43_B675;
const ENTRY: u64 = 0xAE;
const TYPE: u64 = 0x83;
const LANG: u64 = 0x22_B59C;
const LANG_BCP47: u64 = 0x22_B59D;
const NAME: u64 = 0x536E;
const CODEC: u64 = 0x86;
const AUDIO: u64 = 0xE1;
const CHANNELS: u64 = 0x9F;
const FLAG_DEFAULT: u64 = 0x88;
const FLAG_FORCED: u64 = 0x55AA;
const UNKNOWN: u64 = u64::MAX;
const MAX_TRACKS_BYTES: u64 = 4 << 20;

fn vint<R: Read>(r: &mut R, keep_marker: bool) -> Option<(u64, u64)> {
    let mut b = [0u8; 1];
    r.read_exact(&mut b).ok()?;
    let len = b[0].leading_zeros() as u64 + 1;
    if len > 8 {
        return None;
    }
    let mut v = if keep_marker { b[0] as u64 } else { (b[0] as u64) & (0xFF >> len) };
    let mut all_ones = v == (0xFF >> len);
    for _ in 1..len {
        r.read_exact(&mut b).ok()?;
        v = (v << 8) | b[0] as u64;
        all_ones &= b[0] == 0xFF;
    }
    if !keep_marker && all_ones {
        v = UNKNOWN;
    }
    Some((v, len))
}
/// (id, size, header length)
fn header<R: Read>(r: &mut R) -> Option<(u64, u64, u64)> {
    let (id, a) = vint(r, true)?;
    let (size, b) = vint(r, false)?;
    Some((id, size, a + b))
}
/// Children of an in-memory element body.
fn children(mut d: &[u8]) -> Vec<(u64, &[u8])> {
    let mut out = Vec::new();
    while !d.is_empty() {
        let mut c = d;
        let Some((id, size, hl)) = header(&mut c) else { break };
        let start = hl as usize;
        let end = if size == UNKNOWN { d.len() } else { start.saturating_add(size as usize).min(d.len()) };
        if start > d.len() {
            break;
        }
        out.push((id, &d[start..end]));
        d = &d[end..];
    }
    out
}
fn uint(d: &[u8]) -> u64 {
    d.iter().take(8).fold(0, |v, b| (v << 8) | *b as u64)
}
fn text(d: &[u8]) -> String {
    String::from_utf8_lossy(d).trim_end_matches('\0').trim().to_string()
}

fn parse_tracks(body: &[u8]) -> Tracks {
    let mut t = Tracks::default();
    for (id, e) in children(body) {
        if id != ENTRY {
            continue;
        }
        let (mut kind, mut lang, mut bcp, mut name) = (0, String::from("eng"), String::new(), String::new());
        let (mut codec, mut channels, mut default, mut forced) = (String::new(), 0, true, false);
        for (cid, v) in children(e) {
            match cid {
                TYPE => kind = uint(v),
                LANG => lang = text(v),
                LANG_BCP47 => bcp = text(v),
                NAME => name = text(v),
                CODEC => codec = codec_name(&text(v)),
                FLAG_DEFAULT => default = uint(v) != 0,
                FLAG_FORCED => forced = uint(v) != 0,
                AUDIO => {
                    if let Some((_, c)) = children(v).into_iter().find(|(i, _)| *i == CHANNELS) {
                        channels = uint(c) as u32;
                    }
                }
                _ => {}
            }
        }
        let mut l = if bcp.is_empty() { lang } else { bcp };
        if !is_bg(&l) && name.to_lowercase().contains("bulgarian") {
            l = "bul".into();
        }
        let k = match kind {
            2 => "audio",
            0x11 => "subs",
            _ => continue,
        };
        t.details.push(Track { kind: k.into(), lang: l.clone(), codec, channels, default, forced, name });
        if k == "audio" { t.audio.push(l) } else { t.subs.push(l) }
    }
    t
}

/// Track languages of a Matroska stream, or None when it is not Matroska or has no Tracks.
pub fn read_tracks<R: Read + Seek>(r: &mut R) -> Option<Tracks> {
    let (id, size, _) = header(r)?;
    if id != 0x1A45_DFA3 {
        return None;
    }
    r.seek(SeekFrom::Current(size as i64)).ok()?;
    let (id, seg_size, _) = header(r)?;
    if id != SEGMENT {
        return None;
    }
    let seg_start = r.stream_position().ok()?;
    let seg_end = if seg_size == UNKNOWN { u64::MAX } else { seg_start + seg_size };
    let mut tracks_pos = None;
    let mut pos = seg_start;
    // Walk top-level elements until Tracks; stop at the first Cluster and use SeekHead instead.
    for _ in 0..64 {
        if pos >= seg_end {
            break;
        }
        r.seek(SeekFrom::Start(pos)).ok()?;
        let Some((id, size, hl)) = header(r) else { break };
        let body = pos + hl;
        if id == TRACKS {
            return read_body(r, body, size).map(|b| parse_tracks(&b));
        }
        if id == SEEKHEAD {
            if let Some(b) = read_body(r, body, size) {
                for (sid, s) in children(&b) {
                    if sid != SEEK {
                        continue;
                    }
                    let kids = children(s);
                    let target = kids.iter().find(|(k, _)| *k == SEEK_ID).map(|(_, v)| uint(v));
                    let at = kids.iter().find(|(k, _)| *k == SEEK_POS).map(|(_, v)| uint(v));
                    if let (Some(TRACKS), Some(at)) = (target, at) {
                        tracks_pos = Some(seg_start + at);
                    }
                }
            }
        }
        if id == CLUSTER || size == UNKNOWN {
            break;
        }
        pos = body + size;
    }
    let p = tracks_pos?;
    r.seek(SeekFrom::Start(p)).ok()?;
    let (id, size, hl) = header(r)?;
    (id == TRACKS).then_some(())?;
    read_body(r, p + hl, size).map(|b| parse_tracks(&b))
}
fn read_body<R: Read + Seek>(r: &mut R, at: u64, size: u64) -> Option<Vec<u8>> {
    if size == UNKNOWN || size > MAX_TRACKS_BYTES {
        return None;
    }
    r.seek(SeekFrom::Start(at)).ok()?;
    let mut b = vec![0u8; size as usize];
    r.read_exact(&mut b).ok()?;
    Some(b)
}

fn is_mkv(path: &Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    ext == "mkv" || ext == "mka" || ext == "webm"
}

/// Track languages of an .mkv file (None for other files or when unreadable).
pub fn tracks(path: &Path) -> Option<Tracks> {
    if !is_mkv(path) {
        return None;
    }
    let f = std::fs::File::open(path).ok()?;
    read_tracks(&mut std::io::BufReader::with_capacity(16 * 1024, f))
}

/// Same through an `Fs` (a NAS over SMB): reads 64 KB blocks, usually just one per file.
pub fn tracks_in(fs: &dyn crate::fsx::Fs, path: &Path) -> Option<Tracks> {
    if !is_mkv(path) {
        return None;
    }
    read_tracks(&mut crate::fsx::FsReader::new(fs, path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    fn el(id: u64, body: &[u8]) -> Vec<u8> {
        let mut v: Vec<u8> = id.to_be_bytes().iter().copied().skip_while(|b| *b == 0).collect();
        v.push(0x01); // 8-byte size
        v.extend_from_slice(&(body.len() as u64).to_be_bytes()[1..]);
        v.extend_from_slice(body);
        v
    }
    fn track(kind: u8, lang: Option<&str>, name: &str) -> Vec<u8> {
        let mut b = el(TYPE, &[kind]);
        if kind == 2 {
            b.extend(el(CODEC, b"A_DTS"));
            b.extend(el(AUDIO, &el(CHANNELS, &[6])));
        }
        if kind == 0x11 {
            b.extend(el(CODEC, b"S_HDMV/PGS"));
            b.extend(el(FLAG_DEFAULT, &[0]));
            b.extend(el(FLAG_FORCED, &[1]));
        }
        if let Some(l) = lang {
            b.extend(el(LANG, l.as_bytes()));
        }
        b.extend(el(NAME, name.as_bytes()));
        el(ENTRY, &b)
    }
    fn file(seekhead_first: bool) -> Vec<u8> {
        let tracks = el(
            TRACKS,
            &[track(1, Some("und"), ""), track(2, Some("eng"), ""), track(2, Some("rus"), "Bulgarian dub"), track(0x11, None, ""), track(0x11, Some("bul"), "")].concat(),
        );
        let info = el(0x1549_A966, b"info");
        let cluster = el(CLUSTER, &[0u8; 100]);
        let seg_body = if seekhead_first {
            // SeekHead -> Info -> Cluster -> Tracks (Tracks after the cluster, found through SeekHead)
            let sh_len = el(SEEKHEAD, &el(SEEK, &[el(SEEK_ID, &TRACKS.to_be_bytes()[4..]), el(SEEK_POS, &[0u8; 8])].concat())).len();
            let at = (sh_len + info.len() + cluster.len()) as u64;
            let sh = el(SEEKHEAD, &el(SEEK, &[el(SEEK_ID, &TRACKS.to_be_bytes()[4..]), el(SEEK_POS, &at.to_be_bytes())].concat()));
            [sh, info, cluster, tracks].concat()
        } else {
            [info, tracks, cluster].concat()
        };
        [el(0x1A45_DFA3, b"hdr"), el(SEGMENT, &seg_body)].concat()
    }
    #[test]
    fn codecs() {
        assert_eq!(codec_name("A_AAC/MPEG4/LC"), "AAC");
        assert_eq!(codec_name("S_TEXT/UTF8"), "SRT");
        assert_eq!(codec_name("A_DTS/MA"), "DTS");
        assert_eq!(codec_name("A_ALAC"), "ALAC");
    }
    #[test]
    fn reads_track_languages() {
        for sh in [false, true] {
            let t = read_tracks(&mut Cursor::new(file(sh))).expect("tracks");
            assert_eq!(t.audio, ["eng", "bul"]);
            assert_eq!(t.subs, ["eng", "bul"]);
            assert!(t.bg_audio() && t.bg_subs());
            assert_eq!(t.details.len(), 4);
            let a = &t.details[1];
            assert_eq!((a.kind.as_str(), a.lang.as_str(), a.codec.as_str(), a.channels, a.default, a.name.as_str()), ("audio", "bul", "DTS", 6, true, "Bulgarian dub"));
            let s = &t.details[3];
            assert_eq!((s.kind.as_str(), s.codec.as_str(), s.default, s.forced), ("subs", "PGS", false, true));
        }
        assert!(read_tracks(&mut Cursor::new(b"not a matroska file".to_vec())).is_none());
        assert!(read_tracks(&mut Cursor::new(file(false)[..40].to_vec())).is_none());
    }
    #[test]
    fn reads_through_fs() {
        use crate::fsx::{FsReader, MemFs};
        use std::path::PathBuf;
        let big: Vec<u8> = (0..200_000u32).map(|i| (i * 7 % 251) as u8).collect();
        let fs = MemFs::new(vec![
            (PathBuf::from("/n/s/a.mkv"), file(false), 0),
            (PathBuf::from("/n/s/b.mkv"), file(true), 0),
            (PathBuf::from("/n/s/big.bin"), big.clone(), 0),
        ]);
        for f in ["/n/s/a.mkv", "/n/s/b.mkv"] {
            assert_eq!(tracks_in(&fs, Path::new(f)).expect("tracks").subs, ["eng", "bul"]);
        }
        let p = Path::new("/n/s/big.bin");
        let mut r = FsReader::new(&fs, p);
        let mut all = Vec::new();
        r.read_to_end(&mut all).unwrap();
        assert_eq!(all, big);
        r.seek(SeekFrom::Start(65_530)).unwrap();
        let mut b = [0u8; 20];
        r.read_exact(&mut b).unwrap();
        assert_eq!(&b[..], &big[65_530..65_550]);
        assert!(tracks_in(&fs, Path::new("/n/s/big.bin")).is_none());
    }
}
