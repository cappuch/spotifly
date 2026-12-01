//! Lyrics from LRCLIB (https://lrclib.net), an open lyrics database.

use crate::model::*;
use anyhow::Result;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    #[serde(default)]
    instrumental: bool,
    plain_lyrics: Option<String>,
    synced_lyrics: Option<String>,
}

pub fn fetch(agent: &ureq::Agent, track: &Track) -> Result<Lyrics> {
    let Some(artist) = track.artists.first() else { return Ok(Lyrics::Missing) };
    let secs = (track.duration_ms as f64 / 1000.0).round().clamp(1.0, 3600.0) as u64;
    let base = crate::auth::endpoint("GPUI_SPOT_LRCLIB_BASE", "https://lrclib.net");
    let res = agent
        .get(&format!("{base}/api/get"))
        .query("track_name", &track.title)
        .query("artist_name", &artist.name)
        .query("album_name", &track.album)
        .query("duration", &secs.to_string())
        .call();
    let record: Record = match res {
        Ok(r) => r.into_json()?,
        Err(ureq::Error::Status(404, _)) => return Ok(Lyrics::Missing),
        Err(e) => return Err(e.into()),
    };
    Ok(convert(record))
}

fn convert(r: Record) -> Lyrics {
    if let Some(lines) = r.synced_lyrics.as_deref().map(parse_lrc).filter(|l| !l.is_empty()) {
        return Lyrics::Synced(lines);
    }
    match r.plain_lyrics.filter(|p| !p.trim().is_empty()) {
        Some(p) => Lyrics::Plain(p.lines().map(|l| l.trim().to_string().into()).collect()),
        None if r.instrumental => Lyrics::Instrumental,
        None => Lyrics::Missing,
    }
}

/// Parses `[mm:ss.xx] text`, including several stamps on one line.
pub fn parse_lrc(src: &str) -> Vec<LyricLine> {
    let mut out = Vec::new();
    for line in src.lines() {
        let mut rest = line.trim();
        let mut stamps = Vec::new();
        while let Some((tag, tail)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            let Some(ms) = parse_stamp(tag) else { break };
            stamps.push(ms);
            rest = tail.trim_start();
        }
        for at_ms in stamps {
            out.push(LyricLine { at_ms, text: rest.to_string().into() });
        }
    }
    out.sort_by_key(|l| l.at_ms);
    out
}

fn parse_stamp(tag: &str) -> Option<u64> {
    let (m, s) = tag.split_once(':')?;
    let m: u64 = m.parse().ok()?;
    let s: f64 = s.replace(':', ".").parse().ok()?;
    (s.is_finite() && s >= 0.0).then(|| m * 60_000 + (s * 1000.0).round() as u64)
}

/// The line being sung at `ms`, or `None` before the first one.
pub fn active_line(lines: &[LyricLine], ms: u64) -> Option<usize> {
    lines.partition_point(|l| l.at_ms <= ms).checked_sub(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lrc() {
        let l = parse_lrc("[ar:Someone]\n[00:01.50] one\n[00:10.00][00:05.25] two\n[00:07.00]\n");
        assert_eq!(l.iter().map(|l| l.at_ms).collect::<Vec<_>>(), [1500, 5250, 7000, 10000]);
        assert_eq!(l[1].text.as_ref(), "two");
        assert_eq!(active_line(&l, 0), None);
        assert_eq!(active_line(&l, 1500), Some(0));
        assert_eq!(active_line(&l, 99_999), Some(3));
    }
    #[test]
    fn conversion() {
        let rec = |p: Option<&str>, i| Record { instrumental: i, plain_lyrics: p.map(Into::into), synced_lyrics: None };
        assert_eq!(convert(rec(None, true)), Lyrics::Instrumental);
        assert_eq!(convert(rec(None, false)), Lyrics::Missing);
        assert!(matches!(convert(rec(Some("a\nb"), false)), Lyrics::Plain(l) if l.len() == 2));
    }
}
