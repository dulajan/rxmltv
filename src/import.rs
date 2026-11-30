//! Importing XMLTV from other places (http, https, ftp, ftps, sftp, dav, smb, nfs, or a file) and merging it into
//! the guide that is written. Files may be plain or gzip-compressed; the transfer is done by `curl` (and `nfs-cat`
//! for nfs://), like the upload, so rxmltv has no TLS or SSH code of its own.
//!
//! A source is written as `URL [key=PATH] [insecure]`, for example
//! `https://example.com/guide.xml.gz` or `sftp://user@host/epg.xml key=/home/me/.ssh/id_ed25519`.
//! A user name and password go in the URL: `ftp://user:password@host/epg.xml`.
#![cfg_attr(not(feature = "tui"), allow(dead_code))]

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use chrono::{DateTime, NaiveDateTime};
use flate2::read::GzDecoder;
use tokio::process::Command;

use crate::t;
use crate::util::expand_home;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportSource {
    pub url: String,
    /// An SSH private key (sftp).
    pub key: Option<String>,
    /// Do not verify the TLS certificate or the SSH host key.
    pub insecure: bool,
    /// Take only these channels (XMLTV ids) from the file; empty: all of them.
    pub only: Vec<String>,
}

/// How a source is read.
#[derive(Debug, PartialEq, Eq)]
enum Kind {
    File(PathBuf),
    /// Something curl can fetch (the URL, with dav:// turned into http://).
    Curl(String),
    Nfs(String),
}

impl ImportSource {
    /// `URL [key=PATH] [insecure] [only=id,id]`
    pub fn parse(line: &str) -> Result<ImportSource, String> {
        let mut words = line.split_whitespace();
        let Some(url) = words.next() else { return Err(t!("An import source needs an address.").to_string()) };
        let mut source = ImportSource { url: url.to_string(), key: None, insecure: false, only: Vec::new() };
        for word in words {
            if let Some(key) = word.strip_prefix("key=") {
                source.key = Some(key.to_string());
            } else if word == "insecure" {
                source.insecure = true;
            } else if let Some(ids) = word.strip_prefix("only=") {
                source.only = ids.split(',').map(str::trim).filter(|id| !id.is_empty()).map(str::to_string).collect();
            } else {
                return Err(t!("Unknown option \"{word}\" (use key=PATH, insecure or only=ID,ID).", word = word));
            }
        }
        source.kind()?; // refuse an address that cannot be read
        Ok(source)
    }

    pub fn to_line(&self) -> String {
        let mut line = self.url.clone();
        if let Some(key) = &self.key {
            line.push_str(&format!(" key={key}"));
        }
        if self.insecure {
            line.push_str(" insecure");
        }
        if !self.only.is_empty() {
            line.push_str(&format!(" only={}", self.only.join(",")));
        }
        line
    }

    /// Is this channel wanted from the source?
    pub fn wants(&self, channel_id: &str) -> bool {
        self.only.is_empty() || self.only.iter().any(|id| id == channel_id)
    }

    /// Does the address carry a password?
    pub fn has_credentials(&self) -> bool {
        match self.url.split_once("://") {
            Some((_, rest)) => {
                rest.split('/').next().is_some_and(|authority| authority.contains('@') && authority.contains(':'))
            }
            None => false,
        }
    }

    /// The address for messages: a password in it is hidden.
    pub fn display(&self) -> String {
        redact_url(&self.url)
    }

    fn kind(&self) -> Result<Kind, String> {
        let url = self.url.trim();
        let Some((scheme, rest)) = url.split_once("://") else {
            return Ok(Kind::File(expand_home(url)));
        };
        match scheme.to_ascii_lowercase().as_str() {
            "file" => {
                let path = rest.strip_prefix("localhost").unwrap_or(rest);
                Ok(Kind::File(expand_home(&percent_decode(path))))
            }
            "http" | "https" | "ftp" | "ftps" | "sftp" | "smb" => Ok(Kind::Curl(url.to_string())),
            "dav" => Ok(Kind::Curl(format!("http://{rest}"))),
            "davs" => Ok(Kind::Curl(format!("https://{rest}"))),
            "nfs" => Ok(Kind::Nfs(url.to_string())),
            other => Err(t!(
                "The address scheme \"{scheme}\" is not supported (file, http, https, dav, ftp, ftps, sftp, smb, nfs).",
                scheme = other
            )),
        }
    }
}

/// The `src` of the `<icon>` in the text of a `<channel>` element.
pub fn icon_src(channel_xml: &str) -> Option<String> {
    let icon = &channel_xml[channel_xml.find("<icon")?..];
    let rest = &icon[icon.find("src=")? + 4..];
    let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let end = rest[1..].find(quote)?;
    let src = rest[1..1 + end].trim();
    (!src.is_empty()).then(|| src.to_string())
}

/// `ftp://user:secret@host/x` -> `ftp://user:***@host/x`
pub fn redact_url(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else { return url.to_string() };
    let (authority, path) = match rest.split_once('/') {
        Some((a, p)) => (a, Some(p)),
        None => (rest, None),
    };
    let Some((userinfo, host)) = authority.rsplit_once('@') else { return url.to_string() };
    let user = userinfo.split_once(':').map(|(u, _)| format!("{u}:***")).unwrap_or_else(|| userinfo.to_string());
    match path {
        Some(p) => format!("{scheme}://{user}@{host}/{p}"),
        None => format!("{scheme}://{user}@{host}"),
    }
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let value = std::str::from_utf8(&bytes[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok());
            if let Some(value) = value {
                out.push(value);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

// ---------- fetching ----------

/// The bytes of the source (still compressed if they were).
pub async fn fetch(source: &ImportSource) -> Result<Vec<u8>, String> {
    match source.kind()? {
        Kind::File(path) => tokio::fs::read(&path)
            .await
            .map_err(|e| t!("Cannot read {path}: {error}", path = path.display(), error = e)),
        Kind::Nfs(url) => {
            run_for_output(
                "nfs-cat",
                &[url],
                None,
                t!("The nfs-cat program was not found. Install it (libnfs-utils) to read from NFS."),
            )
            .await
        }
        Kind::Curl(url) => {
            let mut config = String::new();
            config.push_str(&format!("url = {}\n", crate::upload::cfg_quote(&url)));
            config.push_str("silent\nshow-error\nfail\nlocation\ncompressed\nconnect-timeout = 30\nmax-time = 900\n");
            if let Some(key) = &source.key {
                config.push_str(&format!("key = {}\n", crate::upload::cfg_quote(&expand_home(key).to_string_lossy())));
            }
            if source.insecure {
                config.push_str("insecure\n");
            }
            run_for_output(
                "curl",
                &["-q".to_string(), "-K".to_string(), "-".to_string()],
                Some(config),
                t!("The curl program was not found. Importing needs curl (with FTP/SFTP support) on the PATH."),
            )
            .await
        }
    }
}

/// Runs a program and returns what it writes to standard output. `stdin_text` goes to its standard input.
async fn run_for_output(
    program: &str,
    args: &[String],
    stdin_text: Option<String>,
    not_found: &str,
) -> Result<Vec<u8>, String> {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(if stdin_text.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = command.spawn().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            not_found.to_string()
        } else {
            t!("Cannot start {program}: {error}", program = program, error = e)
        }
    })?;

    if let Some(text) = stdin_text {
        use tokio::io::AsyncWriteExt;
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(text.as_bytes())
                .await
                .map_err(|e| t!("Cannot talk to curl: {error}", error = e))?;
        }
    }

    let output = child
        .wait_with_output()
        .await
        .map_err(|e| t!("Cannot wait for {program}: {error}", program = program, error = e))?;
    if output.status.success() {
        return Ok(output.stdout);
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let last = stderr.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string();
    Err(if last.is_empty() {
        t!("{program} stopped with {status}.", program = program, status = output.status)
    } else {
        last
    })
}

/// The XML text of fetched bytes: unzipped if they are gzip, and UTF-8.
pub fn into_text(bytes: Vec<u8>) -> Result<String, String> {
    let bytes = if bytes.starts_with(&[0x1f, 0x8b]) {
        let mut plain = Vec::new();
        GzDecoder::new(&bytes[..])
            .read_to_end(&mut plain)
            .map_err(|e| t!("Cannot decompress the data: {error}", error = e))?;
        plain
    } else {
        bytes
    };
    let text = String::from_utf8(bytes).map_err(|_| t!("The file is not UTF-8 text.").to_string())?;
    Ok(text.strip_prefix('\u{feff}').map(str::to_string).unwrap_or(text))
}

// ---------- reading ----------

/// A time as XMLTV writes it ("20261029200000 +0100", or without the offset: UTC) as a timestamp.
pub fn parse_xmltv_time(text: &str) -> Option<i64> {
    let text = text.trim();
    DateTime::parse_from_str(text, "%Y%m%d%H%M%S %z")
        .map(|d| d.timestamp())
        .ok()
        .or_else(|| NaiveDateTime::parse_from_str(text, "%Y%m%d%H%M%S").ok().map(|n| n.and_utc().timestamp()))
}

pub struct ImportedChannel {
    pub id: String,
    /// The first display name (for choosing channels).
    pub name: String,
    pub xml: String,
}

pub struct ImportedProgramme {
    pub channel: String,
    pub start: i64,
    pub stop: i64,
    pub xml: String,
}

pub struct Imported {
    pub channels: Vec<ImportedChannel>,
    pub programmes: Vec<ImportedProgramme>,
}

/// The `<channel>` and `<programme>` elements of an XMLTV document, each as the original text.
pub fn parse_xmltv(text: &str) -> Result<Imported, String> {
    parse_xmltv_with(text, &|_, _| true)
}

/// Like `parse_xmltv`, but only programmes for which `wanted(channel, start)` is true are kept (the others cost no memory).
pub fn parse_xmltv_with(text: &str, wanted: &dyn Fn(&str, i64) -> bool) -> Result<Imported, String> {
    let mut options = roxmltree::ParsingOptions::default();
    options.allow_dtd = true;
    let doc = roxmltree::Document::parse_with_options(text, options)
        .map_err(|e| t!("Not valid XML: {error}", error = e))?;
    let root = doc.root_element();
    if root.tag_name().name() != "tv" {
        return Err(t!("Not an XMLTV file (the root element is not <tv>).").to_string());
    }

    let mut channels = Vec::new();
    let mut programmes = Vec::new();
    for node in root.children().filter(|n| n.is_element()) {
        match node.tag_name().name() {
            "channel" => {
                if let Some(id) = node.attribute("id") {
                    let name = node
                        .children()
                        .find(|c| c.is_element() && c.tag_name().name() == "display-name")
                        .and_then(|c| c.text())
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    channels.push(ImportedChannel { id: id.to_string(), name, xml: text[node.range()].to_string() });
                }
            }
            "programme" => {
                let (Some(channel), Some(start)) =
                    (node.attribute("channel"), node.attribute("start").and_then(parse_xmltv_time))
                else {
                    continue;
                };
                if !wanted(channel, start) {
                    continue;
                }
                let stop = node.attribute("stop").and_then(parse_xmltv_time).unwrap_or(start);
                programmes.push(ImportedProgramme {
                    channel: channel.to_string(),
                    start,
                    stop,
                    xml: text[node.range()].to_string(),
                });
            }
            _ => {}
        }
    }
    Ok(Imported { channels, programmes })
}

// ---------- merging ----------

/// What the imports added.
#[derive(Default)]
pub struct Merged {
    /// `<channel>` elements to add after the guide's own.
    pub channels: Vec<String>,
    pub programmes: usize,
    /// Sources that could not be read.
    pub failures: usize,
    /// Programmes of earlier days kept from the previous output file.
    pub retained: usize,
}

/// Reads every source and writes the programmes that are new into `programmes_out` (as XML text).
///
/// - A channel the guide already has (same id) keeps its own programmes; the import adds programmes only where the
///   guide has none: before its first or after its last (`own_spans`: id -> (first start, last end)), so an import
///   with more days extends the guide.
/// - A channel that is new is added with all its programmes.
/// - The same programme (channel and start) from two imports is written once.
/// - A source with `only=` gives just those channels.
/// - `retain`: (the previous output file, from, to): its programmes that start in that time, of channels that are in
///   the new guide, are kept, so that earlier days do not vanish when the guide is updated.
pub async fn merge(
    sources: &[ImportSource],
    own_ids: &HashSet<String>,
    own_spans: &HashMap<String, (i64, i64)>,
    retain: Option<(&Path, i64, i64)>,
    programmes_out: &mut impl Write,
) -> std::io::Result<Merged> {
    let mut merged = Merged::default();
    let mut added_channels: HashSet<String> = HashSet::new();
    let mut seen: HashSet<(String, i64)> = HashSet::new();

    for source in sources {
        crate::progress::info(t!("Importing {url} ...", url = source.display()));
        let wanted = |channel: &str, _start: i64| source.wants(channel);
        let parsed = fetch(source).await.and_then(into_text).and_then(|text| parse_xmltv_with(&text, &wanted));
        let imported = match parsed {
            Ok(imported) => imported,
            Err(e) => {
                crate::progress::warn(t!("Import of {url} failed: {error}", url = source.display(), error = e));
                merged.failures += 1;
                continue;
            }
        };

        let (mut new_channels, mut new_programmes) = (0usize, 0usize);
        for channel in imported.channels {
            if source.wants(&channel.id) && !own_ids.contains(&channel.id) && added_channels.insert(channel.id.clone()) {
                merged.channels.push(channel.xml);
                new_channels += 1;
            }
        }
        for programme in imported.programmes {
            let allowed = if own_ids.contains(&programme.channel) {
                match own_spans.get(&programme.channel) {
                    Some(&(first, last)) => programme.start >= last || programme.stop <= first,
                    None => true, // the channel is in the guide but has no programmes
                }
            } else {
                added_channels.contains(&programme.channel)
            };
            if allowed && seen.insert((programme.channel.clone(), programme.start)) {
                programmes_out.write_all(programme.xml.as_bytes())?;
                programmes_out.write_all(b"\n")?;
                new_programmes += 1;
            }
        }
        merged.programmes += new_programmes;
        crate::progress::info(t!(
            "Imported {channels} new channels and {programmes} programmes from {url}.",
            channels = new_channels,
            programmes = new_programmes,
            url = source.display()
        ));
    }

    // earlier days from the previous output file
    if let Some((path, from, to)) = retain {
        let wanted = |_: &str, start: i64| start >= from && start < to;
        let old = std::fs::read(path)
            .map_err(|e| e.to_string())
            .and_then(into_text)
            .and_then(|text| parse_xmltv_with(&text, &wanted));
        // no previous file (the first update) or one that cannot be read: there is nothing to keep
        if let Ok(old) = old {
            for programme in old.programmes {
                let ours = own_ids.contains(&programme.channel);
                if !ours && !added_channels.contains(&programme.channel) {
                    continue; // a channel that is not in the new guide
                }
                if ours {
                    if let Some(&(first, last)) = own_spans.get(&programme.channel) {
                        if !(programme.start >= last || programme.stop <= first) {
                            continue; // overlaps what the guide has now
                        }
                    }
                }
                if seen.insert((programme.channel.clone(), programme.start)) {
                    programmes_out.write_all(programme.xml.as_bytes())?;
                    programmes_out.write_all(b"\n")?;
                    merged.retained += 1;
                }
            }
        }
    }
    Ok(merged)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sources_are_parsed() {
        let s = ImportSource::parse("https://example.com/guide.xml.gz").unwrap();
        assert_eq!(
            s,
            ImportSource { url: "https://example.com/guide.xml.gz".into(), key: None, insecure: false, only: Vec::new() }
        );

        let s = ImportSource::parse("sftp://me@host/epg.xml  key=/home/me/.ssh/id_ed25519 insecure").unwrap();
        assert_eq!(s.key.as_deref(), Some("/home/me/.ssh/id_ed25519"));
        assert!(s.insecure);
        assert_eq!(ImportSource::parse(&s.to_line()).unwrap(), s);

        assert!(ImportSource::parse("   ").is_err());
        assert!(ImportSource::parse("https://x/y shiny").is_err());
        assert!(ImportSource::parse("gopher://x/y").is_err());
    }

    #[test]
    fn addresses_are_understood() {
        let kind = |u: &str| ImportSource { url: u.into(), key: None, insecure: false, only: Vec::new() }.kind().unwrap();
        assert_eq!(kind("file:///srv/epg.xml"), Kind::File(PathBuf::from("/srv/epg.xml")));
        assert_eq!(kind("file://localhost/srv/my%20epg.xml"), Kind::File(PathBuf::from("/srv/my epg.xml")));
        assert_eq!(kind("/srv/epg.xml"), Kind::File(PathBuf::from("/srv/epg.xml")));
        assert_eq!(kind("http://h/x.xml"), Kind::Curl("http://h/x.xml".into()));
        assert_eq!(kind("dav://h/x.xml"), Kind::Curl("http://h/x.xml".into()));
        assert_eq!(kind("davs://h/x.xml"), Kind::Curl("https://h/x.xml".into()));
        assert_eq!(kind("smb://h/share/x.xml"), Kind::Curl("smb://h/share/x.xml".into()));
        assert_eq!(kind("nfs://h/export/x.xml"), Kind::Nfs("nfs://h/export/x.xml".into()));
    }

    #[test]
    fn the_logo_address_is_found_in_a_channel() {
        let xml = r#"<channel id="x"><display-name>X</display-name><icon src="https://example.com/x.png" /></channel>"#;
        assert_eq!(icon_src(xml).as_deref(), Some("https://example.com/x.png"));
        assert_eq!(icon_src("<channel id='x'><icon src='a.png'/></channel>").as_deref(), Some("a.png"));
        assert_eq!(icon_src(r#"<channel id="x"><display-name>X</display-name></channel>"#), None);
        assert_eq!(icon_src(r#"<channel><icon src=""/></channel>"#), None);
    }

    #[test]
    fn passwords_are_hidden_in_messages() {
        assert_eq!(redact_url("ftp://jan:secret@host/epg.xml"), "ftp://jan:***@host/epg.xml");
        assert_eq!(redact_url("ftp://jan@host/epg.xml"), "ftp://jan@host/epg.xml");
        assert_eq!(redact_url("https://host/epg.xml"), "https://host/epg.xml");
        assert!(ImportSource::parse("ftp://jan:secret@host/epg.xml").unwrap().has_credentials());
        assert!(!ImportSource::parse("ftp://jan@host/epg.xml").unwrap().has_credentials());
    }

    #[test]
    fn gzip_and_plain_text_are_read() {
        let xml = "<tv/>";
        let mut gz = Vec::new();
        {
            let mut e = flate2::write::GzEncoder::new(&mut gz, flate2::Compression::default());
            e.write_all(xml.as_bytes()).unwrap();
            e.finish().unwrap();
        }
        assert_eq!(into_text(gz).unwrap(), xml);
        assert_eq!(into_text(xml.as_bytes().to_vec()).unwrap(), xml);
        assert_eq!(into_text(b"\xef\xbb\xbf<tv/>".to_vec()).unwrap(), xml);
        assert!(into_text(vec![0xff, 0xfe, 0x00]).is_err());
    }

    #[test]
    fn xmltv_times_are_read() {
        assert_eq!(parse_xmltv_time("20261029200000 +0100"), parse_xmltv_time("20261029190000 +0000"));
        assert!(parse_xmltv_time("20261029200000").is_some());
        assert_eq!(parse_xmltv_time("nonsense"), None);
    }

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE tv SYSTEM "xmltv.dtd">
<tv>
  <channel id="bbc.uk"><display-name>BBC One</display-name></channel>
  <channel id="cz-ct1-2"><display-name>ČT1 (import)</display-name></channel>
  <programme start="20261030180000 +0100" stop="20261030190000 +0100" channel="bbc.uk"><title>News</title></programme>
  <programme start="20261030190000 +0100" stop="20261030200000 +0100" channel="bbc.uk"><title>Film</title></programme>
  <programme start="20261029200000 +0100" stop="20261029210000 +0100" channel="cz-ct1-2"><title>Already there</title></programme>
  <programme start="20261031200000 +0100" stop="20261031210000 +0100" channel="cz-ct1-2"><title>Extends</title></programme>
  <programme start="20261031200000 +0100" channel="unknown"><title>Nobody's</title></programme>
</tv>"#;

    #[test]
    fn programmes_keep_their_original_text() {
        let imported = parse_xmltv(SAMPLE).unwrap();
        assert_eq!(imported.channels.len(), 2);
        assert_eq!(imported.programmes.len(), 5);
        assert!(imported.programmes[0].xml.starts_with("<programme start=\"20261030180000 +0100\""));
        assert!(imported.programmes[0].xml.ends_with("</programme>"));
        assert!(parse_xmltv("<html/>").is_err());
    }

    #[test]
    fn a_source_can_name_the_channels_it_gives() {
        assert!(ImportSource::parse("https://x/y.xml only=bbc.uk, cz-ct1-2").is_err()); // no spaces between the ids
        let s = ImportSource::parse("https://x/y.xml only=bbc.uk,cz-ct1-2 insecure").unwrap();
        assert_eq!(s.only, vec!["bbc.uk".to_string(), "cz-ct1-2".to_string()]);
        assert!(s.wants("bbc.uk") && !s.wants("other"));
        assert_eq!(ImportSource::parse(&s.to_line()).unwrap(), s);
        assert!(ImportSource::parse("https://x/y.xml").unwrap().wants("anything"));
    }

    #[tokio::test]
    async fn only_the_chosen_channels_are_imported() {
        let dir = std::env::temp_dir().join(format!("rxmltv-test-{}-import-only", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("one.xml");
        std::fs::write(&file, SAMPLE).unwrap();

        let source = ImportSource::parse(&format!("{} only=cz-ct1-2", file.display())).unwrap();
        let mut out = Vec::new();
        // nothing of our own: CT1 is new from this source, BBC is not wanted
        let merged = merge(&[source], &HashSet::new(), &HashMap::new(), None, &mut out).await.unwrap();
        let text = String::from_utf8(out).unwrap();
        assert_eq!(merged.channels.len(), 1);
        assert!(merged.channels[0].contains("cz-ct1-2"));
        assert!(!text.contains("<title>News</title>"));
        assert!(text.contains("Already there") && text.contains("Extends"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn earlier_days_are_kept_from_the_previous_file() {
        let dir = std::env::temp_dir().join(format!("rxmltv-test-{}-import-keep", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let old = dir.join("old.xml");
        std::fs::write(
            &old,
            r#"<tv>
  <channel id="cz-ct1-2"><display-name>ČT1</display-name></channel>
  <channel id="gone"><display-name>Gone</display-name></channel>
  <programme start="20261027200000 +0100" stop="20261027210000 +0100" channel="cz-ct1-2"><title>Two days ago</title></programme>
  <programme start="20261025200000 +0100" stop="20261025210000 +0100" channel="cz-ct1-2"><title>Too old</title></programme>
  <programme start="20261028200000 +0100" stop="20261028210000 +0100" channel="gone"><title>Not in the new guide</title></programme>
  <programme start="20261029200000 +0100" stop="20261029210000 +0100" channel="cz-ct1-2"><title>Today, already in the new data</title></programme>
</tv>"#,
        )
        .unwrap();

        let today = parse_xmltv_time("20261029000000 +0100").unwrap();
        let from = today - 3 * 86_400; // keep 3 days
        let own_ids: HashSet<String> = ["cz-ct1-2".to_string()].into();
        let own_spans: HashMap<String, (i64, i64)> =
            [("cz-ct1-2".to_string(), (today + 72_000, today + 79_200))].into(); // today 20:00-22:00
        let mut out = Vec::new();
        let merged = merge(&[], &own_ids, &own_spans, Some((old.as_path(), from, today)), &mut out).await.unwrap();
        let text = String::from_utf8(out).unwrap();
        assert_eq!(merged.retained, 1);
        assert!(text.contains("Two days ago"));
        assert!(!text.contains("Too old")); // before the days to keep
        assert!(!text.contains("Not in the new guide")); // the channel is not in the new guide
        assert!(!text.contains("Today")); // today's programmes come from the new data

        // no previous file: nothing to keep, no failure
        let mut out = Vec::new();
        let merged = merge(&[], &own_ids, &own_spans, Some((dir.join("missing.xml").as_path(), from, today)), &mut out)
            .await
            .unwrap();
        assert_eq!(merged.retained, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn imports_are_merged_around_the_guides_own_programmes() {
        let dir = std::env::temp_dir().join(format!("rxmltv-test-{}-import", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let one = dir.join("one.xml");
        let two = dir.join("two.xml.gz");
        std::fs::write(&one, SAMPLE).unwrap();
        {
            let mut e =
                flate2::write::GzEncoder::new(std::fs::File::create(&two).unwrap(), flate2::Compression::default());
            e.write_all(SAMPLE.as_bytes()).unwrap(); // the same again: nothing must be written twice
            e.finish().unwrap();
        }

        // the guide has CT1, 29 Oct 20:00-22:00
        let own_ids: HashSet<String> = ["cz-ct1-2".to_string()].into();
        let start = parse_xmltv_time("20261029200000 +0100").unwrap();
        let own_spans: HashMap<String, (i64, i64)> = [("cz-ct1-2".to_string(), (start, start + 7200))].into();

        let sources = vec![
            ImportSource::parse(one.to_string_lossy().as_ref()).unwrap(),
            ImportSource::parse(&format!("file://{}", two.display())).unwrap(),
            ImportSource::parse("/nonexistent/missing.xml").unwrap(),
        ];
        let mut out = Vec::new();
        let merged = merge(&sources, &own_ids, &own_spans, None, &mut out).await.unwrap();
        let text = String::from_utf8(out).unwrap();

        // BBC is new: added with its two programmes. CT1 is the guide's: only the programme after its span.
        assert_eq!(merged.channels.len(), 1);
        assert!(merged.channels[0].contains("bbc.uk"));
        assert_eq!(merged.programmes, 3);
        assert!(text.contains("<title>News</title>") && text.contains("<title>Film</title>"));
        assert!(text.contains("<title>Extends</title>"));
        assert!(!text.contains("Already there")); // overlaps what the guide has
        assert!(!text.contains("Nobody's")); // a channel nobody declared
        assert_eq!(text.matches("<title>News</title>").count(), 1); // the second copy is skipped
        assert_eq!(merged.failures, 1); // the missing file
        let _ = std::fs::remove_dir_all(&dir);
    }
}
