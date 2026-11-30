//! The picture cache: channel logos and programme pictures, kept in `<cache>/images/logos` and
//! `<cache>/images/pictures`. Pictures are downloaded with `curl` (or `wget`), so https works without TLS code here.
//! The terminal UI shows them (tui/images.rs); an update can fetch them ahead, and removes the ones that are no
//! longer needed.
#![cfg_attr(not(feature = "tui"), allow(dead_code))]

use std::collections::HashSet;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Logo,
    Picture,
}

/// The folder for this kind of picture, `<cache>/images/logos` or `<cache>/images/pictures`.
pub fn folder(cache_dir: &Path, kind: Kind) -> PathBuf {
    cache_dir.join("images").join(match kind {
        Kind::Logo => "logos",
        Kind::Picture => "pictures",
    })
}

/// A short stable file name for an address (FNV-1a).
pub fn cache_name(url: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in url.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

const USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) rxmltv";

/// The last line a program wrote to its error output.
fn last_line(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Curl,
    Wget,
}

struct Failure {
    /// The program is not installed.
    missing: bool,
    /// The secure connection could not be made (as opposed to "not found", a time-out ...).
    tls: bool,
    message: String,
}

/// Is this a failure to set up TLS? curl exits with 35 for a failed handshake; wget with 5 for a TLS problem.
fn is_tls_failure(tool: Tool, code: Option<i32>, message: &str) -> bool {
    let text = message.to_ascii_lowercase();
    (tool == Tool::Curl && code == Some(35))
        || (tool == Tool::Wget && code == Some(5))
        || text.contains("tls")
        || text.contains("ssl")
        || text.contains("dh key")
}

/// One download with one program. `relaxed`: allow older, weaker TLS parameters (OpenSSL security level 1), which some
/// sites that serve public pictures still need; the certificate is still checked.
fn run_tool(tool: Tool, url: &str, relaxed: bool) -> Result<Vec<u8>, Failure> {
    let mut command = match tool {
        Tool::Curl => {
            let mut c = Command::new("curl");
            c.args(["-q", "-sS", "-fL", "--max-time", "30", "--max-filesize", "8000000", "-A", USER_AGENT]);
            if relaxed {
                c.args(["--ciphers", "DEFAULT@SECLEVEL=1"]);
            }
            c.args(["--", url]);
            c
        }
        Tool::Wget => {
            if relaxed {
                // wget has no such option
                return Err(Failure { missing: false, tls: false, message: String::new() });
            }
            let mut c = Command::new("wget");
            c.args(["-q", "-O", "-", "--timeout=30", "-U", USER_AGENT, "--", url]);
            c
        }
    };
    let name = if tool == Tool::Curl { "curl" } else { "wget" };

    match command.stdin(Stdio::null()).output() {
        Ok(output) if output.status.success() && !output.stdout.is_empty() => Ok(output.stdout),
        Ok(output) => {
            let why = last_line(&output.stderr);
            let message = if why.is_empty() { format!("{name} stopped with {}", output.status) } else { why };
            Err(Failure { missing: false, tls: is_tls_failure(tool, output.status.code(), &message), message })
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            Err(Failure { missing: true, tls: false, message: format!("{name} is not installed") })
        }
        Err(e) => Err(Failure { missing: false, tls: false, message: format!("cannot run {name}: {e}") }),
    }
}

/// Tries a download; when the secure connection fails, again with weaker TLS parameters, and then over plain http.
fn attempts(tool: Tool, url: &str) -> Result<Vec<u8>, Failure> {
    let failure = match run_tool(tool, url, false) {
        Ok(bytes) => return Ok(bytes),
        Err(failure) => failure,
    };
    if failure.missing || !failure.tls {
        return Err(failure);
    }
    if let Ok(bytes) = run_tool(tool, url, true) {
        return Ok(bytes);
    }
    if let Some(rest) = url.strip_prefix("https://") {
        if let Ok(bytes) = run_tool(tool, &format!("http://{rest}"), false) {
            return Ok(bytes);
        }
    }
    Err(failure)
}

/// Downloads with curl, or with wget if there is no curl.
fn fetch_bytes(url: &str) -> Result<Vec<u8>, String> {
    for tool in [Tool::Curl, Tool::Wget] {
        match attempts(tool, url) {
            Err(failure) if failure.missing => continue, // not installed: the other program
            result => return result.map_err(|failure| failure.message),
        }
    }
    Err("neither curl nor wget is installed (install curl to see pictures)".to_string())
}

/// The bytes of a picture: from the cache folder `dir`, or downloaded (and kept there when `keep` is true).
pub fn download(dir: &Path, url: &str, keep: bool) -> Result<Vec<u8>, String> {
    let file = dir.join(cache_name(url));
    if let Ok(bytes) = std::fs::read(&file) {
        if !bytes.is_empty() {
            return Ok(bytes);
        }
    }
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(format!("not a web address: {url}"));
    }
    let bytes = fetch_bytes(url)?;
    if keep {
        let _ = std::fs::create_dir_all(dir);
        let _ = std::fs::write(&file, &bytes);
    }
    Ok(bytes)
}

/// Notes a failure in `errors.log` in the images folder, so that it can be looked up.
pub fn log_failure(cache_dir: &Path, url: &str, why: &str) {
    let dir = cache_dir.join("images");
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("errors.log")) {
        let _ = writeln!(file, "{url}  {why}");
    }
}

// ---------- tidying ----------

#[derive(Default, Debug, PartialEq, Eq)]
pub struct Pruned {
    pub files: usize,
    pub bytes: u64,
}

fn remove_files(dir: &Path, mut doomed: impl FnMut(&str, &std::fs::Metadata) -> bool, report: &mut Pruned) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else { continue };
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
        if meta.is_file() && doomed(name, &meta) && std::fs::remove_file(&path).is_ok() {
            report.files += 1;
            report.bytes += meta.len();
        }
    }
}

fn older_than(meta: &std::fs::Metadata, age: Duration) -> bool {
    meta.modified().ok().and_then(|m| SystemTime::now().duration_since(m).ok()).is_some_and(|a| a >= age)
}

/// Removes pictures that are no longer needed: logos of channels that are not in the guide any more (`keep_logos`
/// holds the file names of the current ones; empty means "do not touch the logos"), and programme pictures older
/// than `picture_days` days, together with files of earlier versions that sat loose in the images folder.
pub fn prune(cache_dir: &Path, keep_logos: &HashSet<String>, picture_days: u32) -> Pruned {
    let mut report = Pruned::default();
    let age = Duration::from_secs(u64::from(picture_days) * 86_400);

    if !keep_logos.is_empty() {
        remove_files(&folder(cache_dir, Kind::Logo), |name, _| !keep_logos.contains(name), &mut report);
    }
    remove_files(&folder(cache_dir, Kind::Picture), |_, meta| older_than(meta, age), &mut report);
    remove_files(&cache_dir.join("images"), |name, meta| name != "errors.log" && older_than(meta, age), &mut report);
    report
}

/// Removes every picture and the error log (`--purge-cache`).
pub fn purge(cache_dir: &Path) -> Pruned {
    let mut report = Pruned::default();
    for dir in [folder(cache_dir, Kind::Logo), folder(cache_dir, Kind::Picture), cache_dir.join("images")] {
        remove_files(&dir, |_, _| true, &mut report);
    }
    report
}

/// Downloads the pictures into the cache, with a few threads at a time. Returns (downloaded or already there, failed).
pub fn prefetch(cache_dir: &Path, jobs: &[(Kind, String)], threads: usize, mut progress: impl FnMut(usize, usize) + Send) -> (usize, usize) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    let next = AtomicUsize::new(0);
    let ok = AtomicUsize::new(0);
    let failed = AtomicUsize::new(0);
    let progress = Mutex::new(&mut progress);

    std::thread::scope(|scope| {
        for _ in 0..threads.max(1) {
            scope.spawn(|| loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                let Some((kind, url)) = jobs.get(index) else { return };
                match download(&folder(cache_dir, *kind), url, true) {
                    Ok(_) => ok.fetch_add(1, Ordering::Relaxed),
                    Err(why) => {
                        log_failure(cache_dir, url, &why);
                        failed.fetch_add(1, Ordering::Relaxed)
                    }
                };
                let done = ok.load(Ordering::Relaxed) + failed.load(Ordering::Relaxed);
                if done % 250 == 0 {
                    if let Ok(mut report) = progress.lock() {
                        (*report)(done, jobs.len());
                    }
                }
            });
        }
    });
    (ok.load(Ordering::Relaxed), failed.load(Ordering::Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tls_failures_are_told_from_other_failures() {
        let dh = "curl: (35) TLS connect error: error:0A00018A:SSL routines::dh key too small";
        assert!(is_tls_failure(Tool::Curl, Some(35), dh));
        assert!(is_tls_failure(Tool::Curl, None, dh));
        assert!(is_tls_failure(Tool::Wget, Some(5), "ERROR: cannot verify"));
        // not found, forbidden, a time-out: weaker TLS would not help
        assert!(!is_tls_failure(Tool::Curl, Some(22), "curl: (22) The requested URL returned error: 404"));
        assert!(!is_tls_failure(Tool::Curl, Some(28), "curl: (28) Connection timed out after 30002 milliseconds"));
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rxmltv-test-{}-imagecache-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn names_are_stable_and_different() {
        assert_eq!(cache_name("https://x/a.png"), cache_name("https://x/a.png"));
        assert_ne!(cache_name("https://x/a.png"), cache_name("https://x/b.png"));
        assert_eq!(cache_name("a").len(), 16);
    }

    #[test]
    fn pictures_come_from_the_cache_and_are_kept_only_on_request() {
        let cache = temp("download");
        let dir = folder(&cache, Kind::Picture);
        std::fs::create_dir_all(&dir).unwrap();
        // a cached picture needs no download
        std::fs::write(dir.join(cache_name("https://example.invalid/p.jpg")), b"data").unwrap();
        assert_eq!(download(&dir, "https://example.invalid/p.jpg", true).unwrap(), b"data");
        // something that is no web address is refused
        assert!(download(&dir, "ftp://example.invalid/p.jpg", true).is_err());
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn unused_logos_and_old_pictures_are_removed() {
        let cache = temp("prune");
        let logos = folder(&cache, Kind::Logo);
        let pictures = folder(&cache, Kind::Picture);
        std::fs::create_dir_all(&logos).unwrap();
        std::fs::create_dir_all(&pictures).unwrap();
        std::fs::write(logos.join("current"), b"1").unwrap();
        std::fs::write(logos.join("gone"), b"22").unwrap();
        std::fs::write(pictures.join("fresh"), b"333").unwrap();
        std::fs::write(cache.join("images").join("errors.log"), b"x").unwrap();

        let keep: HashSet<String> = ["current".to_string()].into();
        let report = prune(&cache, &keep, 7);
        assert_eq!(report, Pruned { files: 1, bytes: 2 }); // only the logo nobody uses
        assert!(logos.join("current").exists() && !logos.join("gone").exists());
        assert!(pictures.join("fresh").exists()); // not old yet

        // no current logos known: the logos are left alone
        std::fs::write(logos.join("other"), b"4").unwrap();
        prune(&cache, &HashSet::new(), 7);
        assert!(logos.join("other").exists());

        // everything is older than 0 days
        let report = prune(&cache, &keep, 0);
        assert!(report.files >= 1);
        assert!(!pictures.join("fresh").exists());
        assert!(cache.join("images").join("errors.log").exists()); // the log stays

        // purge takes the rest
        purge(&cache);
        assert!(!logos.join("current").exists());
        let _ = std::fs::remove_dir_all(&cache);
    }
}
