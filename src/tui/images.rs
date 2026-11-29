//! Pictures in the terminal: channel logos and programme pictures, drawn with the Kitty graphics protocol (kitty,
//! Ghostty, ...) or the iTerm2 inline image protocol (iTerm2, WezTerm). The terminal is recognised from its
//! environment (or set in the settings); anything else, and tmux/screen, gets no pictures and nothing changes.
//!
//! Pictures are fetched by a few background threads (with `curl`, so https works without TLS code here), kept in
//! `<cache>/images`, decoded and shrunk. The text UI reserves the room; after each frame `present` puts the pictures
//! over the reserved cells, and only when what is wanted changed.

use std::collections::{HashMap, HashSet};
use std::io::{self, Cursor, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protocol {
    Kitty,
    Iterm2,
}

impl Protocol {
    pub fn name(self) -> &'static str {
        match self {
            Protocol::Kitty => "kitty",
            Protocol::Iterm2 => "iterm2",
        }
    }
}

/// The graphics protocol this terminal speaks, judging by its environment variables.
pub fn detect_with(env: &dyn Fn(&str) -> Option<String>) -> Option<Protocol> {
    // a multiplexer swallows the escape sequences
    if env("TMUX").is_some() || env("STY").is_some() {
        return None;
    }
    let term = env("TERM").unwrap_or_default();
    let program = env("TERM_PROGRAM").unwrap_or_default();

    if env("KITTY_WINDOW_ID").is_some()
        || term.contains("kitty")
        || term.contains("ghostty")
        || program == "ghostty"
        || env("GHOSTTY_RESOURCES_DIR").is_some()
    {
        return Some(Protocol::Kitty);
    }
    if program == "WezTerm"
        || env("WEZTERM_EXECUTABLE").is_some()
        || program == "iTerm.app"
        || env("ITERM_SESSION_ID").is_some()
        || env("LC_TERMINAL").as_deref() == Some("iTerm2")
    {
        return Some(Protocol::Iterm2);
    }
    None
}

pub fn detect() -> Option<Protocol> {
    detect_with(&|name| std::env::var(name).ok())
}

/// The protocol for a setting: "auto", "kitty", "iterm2" or "off".
pub fn resolve(setting: &str) -> Option<Protocol> {
    match setting {
        "kitty" => Some(Protocol::Kitty),
        "iterm2" => Some(Protocol::Iterm2),
        "off" => None,
        _ => detect(),
    }
}

// ---------- fetching and decoding ----------

/// A decoded picture, shrunk and as PNG (both protocols take that).
pub struct Picture {
    pub id: u32,
    pub width: u32,
    pub height: u32,
    pub png: Vec<u8>,
}

pub enum Lookup {
    Ready(Arc<Picture>),
    Pending,
    /// It could not be had (the reason was reported once and is in errors.log).
    Failed,
}

#[derive(Default)]
struct Shared {
    ready: HashMap<String, Arc<Picture>>,
    failed: HashSet<String>,
    queued: HashSet<String>,
    next_id: u32,
    /// The latest failure that nobody was told about yet.
    unreported: Option<String>,
}

#[derive(Clone)]
pub struct ImageStore {
    shared: Arc<Mutex<Shared>>,
    sender: mpsc::Sender<String>,
}

fn cache_name(url: &str) -> String {
    // FNV-1a: a short stable name for the file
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

/// The bytes of the picture: from the cache, or downloaded and kept.
fn download(dir: &Path, url: &str) -> Result<Vec<u8>, String> {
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
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(&file, &bytes);
    Ok(bytes)
}

/// Notes a failure in `errors.log` next to the pictures, so that it can be looked up.
fn log_failure(dir: &Path, url: &str, why: &str) {
    let _ = std::fs::create_dir_all(dir);
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("errors.log")) {
        let _ = writeln!(file, "{url}  {why}");
    }
}

/// Decodes, shrinks to at most 256 pixels and encodes as PNG: (width, height, png).
fn prepare(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let image = image::load_from_memory(bytes).map_err(|e| e.to_string())?;
    let image = image.thumbnail(256, 256);
    let mut png = Vec::new();
    image.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png).map_err(|e| e.to_string())?;
    Ok((image.width(), image.height(), png))
}

impl ImageStore {
    /// Starts the worker threads; `dir` is where downloaded pictures are kept.
    pub fn start(dir: PathBuf) -> ImageStore {
        let (sender, receiver) = mpsc::channel::<String>();
        let receiver = Arc::new(Mutex::new(receiver));
        let shared = Arc::new(Mutex::new(Shared { next_id: 100, ..Shared::default() }));

        for _ in 0..3 {
            let receiver = receiver.clone();
            let shared = shared.clone();
            let dir = dir.clone();
            std::thread::spawn(move || loop {
                let url = match receiver.lock() {
                    Ok(receiver) => receiver.recv(),
                    Err(_) => return,
                };
                let Ok(url) = url else { return };

                let result = download(&dir, &url).and_then(|bytes| prepare(&bytes));
                if let Err(why) = &result {
                    log_failure(&dir, &url, why);
                }
                let Ok(mut state) = shared.lock() else { return };
                state.queued.remove(&url);
                match result {
                    Ok((width, height, png)) => {
                        state.next_id += 1;
                        let id = state.next_id;
                        state.ready.insert(url, Arc::new(Picture { id, width, height, png }));
                    }
                    Err(why) => {
                        state.unreported = Some(why);
                        state.failed.insert(url);
                    }
                }
            });
        }
        ImageStore { shared, sender }
    }

    /// The picture if it is ready; otherwise it is fetched in the background.
    pub fn get(&self, url: &str) -> Lookup {
        let Ok(mut state) = self.shared.lock() else { return Lookup::Failed };
        if let Some(picture) = state.ready.get(url) {
            return Lookup::Ready(picture.clone());
        }
        if state.failed.contains(url) {
            return Lookup::Failed;
        }
        if state.queued.insert(url.to_string()) && self.sender.send(url.to_string()).is_err() {
            return Lookup::Failed;
        }
        Lookup::Pending
    }

    /// The latest failure that has not been reported yet (once).
    pub fn take_problem(&self) -> Option<String> {
        self.shared.lock().ok().and_then(|mut state| state.unreported.take())
    }
}

// ---------- placing ----------

/// How many cells a picture of this size takes when it must fit in `max_cols` x `max_rows`, keeping its shape
/// (a cell is about twice as high as it is wide).
pub fn fit_cells(width: u32, height: u32, max_cols: u16, max_rows: u16) -> (u16, u16) {
    if width == 0 || height == 0 || max_cols == 0 || max_rows == 0 {
        return (max_cols.max(1), max_rows.max(1));
    }
    let (cell_w, cell_h) = (8.0, 16.0);
    let scale = ((f64::from(max_cols) * cell_w) / f64::from(width)).min((f64::from(max_rows) * cell_h) / f64::from(height));
    let cols = ((f64::from(width) * scale / cell_w).round() as u16).clamp(1, max_cols);
    let rows = ((f64::from(height) * scale / cell_h).round() as u16).clamp(1, max_rows);
    (cols, rows)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placement {
    pub id: u32,
    pub x: u16,
    pub y: u16,
    pub cols: u16,
    pub rows: u16,
}

pub struct ImageLayer {
    setting: String,
    protocol: Option<Protocol>,
    cache_dir: PathBuf,
    store: Option<ImageStore>,
    wanted: Vec<(Placement, Arc<Picture>)>,
    shown: Vec<Placement>,
    shown_with: Option<Protocol>,
    transmitted: HashSet<u32>,
    suppressed: bool,
}

impl ImageLayer {
    pub fn new() -> Self {
        ImageLayer {
            setting: String::new(),
            protocol: None,
            cache_dir: PathBuf::new(),
            store: None,
            wanted: Vec::new(),
            shown: Vec::new(),
            shown_with: None,
            transmitted: HashSet::new(),
            suppressed: false,
        }
    }

    /// Applies the setting ("auto", "kitty", "iterm2", "off") and where pictures are cached.
    pub fn configure(&mut self, setting: &str, cache_dir: &Path) {
        if setting != self.setting {
            self.setting = setting.to_string();
            self.protocol = resolve(setting);
        }
        if self.cache_dir != cache_dir {
            self.cache_dir = cache_dir.to_path_buf();
            self.store = None; // started again, for the new folder, when a picture is needed
        }
    }

    /// Is a picture protocol on (and nothing over the screen that pictures would cover)?
    pub fn active(&self) -> bool {
        self.protocol.is_some() && !self.suppressed
    }

    /// Why a picture could not be had, once, so that the user is told (nothing else shows it).
    pub fn take_problem(&mut self) -> Option<String> {
        self.store.as_ref().and_then(|store| store.take_problem())
    }

    pub fn begin_frame(&mut self) {
        self.wanted.clear();
        self.suppressed = false;
    }

    /// Something is drawn over the screen (a popup): pictures would cover it, so there are none this frame.
    pub fn suppress(&mut self) {
        self.suppressed = true;
        self.wanted.clear();
    }

    pub fn lookup(&mut self, url: &str) -> Lookup {
        if !self.active() {
            return Lookup::Failed;
        }
        let dir = self.cache_dir.join("images");
        self.store.get_or_insert_with(|| ImageStore::start(dir)).get(url)
    }

    /// Wants a picture at (x, y), as large as fits in the box, keeping its shape.
    pub fn want_picture(&mut self, picture: Arc<Picture>, x: u16, y: u16, max_cols: u16, max_rows: u16) {
        if !self.active() {
            return;
        }
        let (cols, rows) = fit_cells(picture.width, picture.height, max_cols, max_rows);
        self.wanted.push((Placement { id: picture.id, x, y, cols, rows }, picture));
    }

    /// Writes what is needed to make the screen show the wanted pictures; nothing if it already does.
    pub fn present(&mut self, out: &mut impl Write) -> io::Result<()> {
        let wanted: Vec<Placement> = self.wanted.iter().map(|(placement, _)| placement.clone()).collect();
        if wanted == self.shown && self.shown_with == self.protocol {
            return Ok(());
        }

        // take away what was shown before
        match self.shown_with {
            Some(Protocol::Kitty) if !self.shown.is_empty() => out.write_all(b"\x1b_Ga=d,d=a,q=2\x1b\\")?,
            Some(Protocol::Iterm2) => {
                out.write_all(b"\x1b7")?;
                for p in &self.shown {
                    for row in 0..p.rows {
                        write!(out, "\x1b[{};{}H{}", p.y + row + 1, p.x + 1, " ".repeat(usize::from(p.cols)))?;
                    }
                }
                out.write_all(b"\x1b8")?;
            }
            _ => {}
        }

        if let Some(protocol) = self.protocol {
            out.write_all(b"\x1b7")?;
            for (index, (placement, picture)) in self.wanted.iter().enumerate() {
                match protocol {
                    Protocol::Kitty => {
                        if self.transmitted.insert(picture.id) {
                            transmit_kitty(out, picture)?;
                        }
                        write!(
                            out,
                            "\x1b[{};{}H\x1b_Ga=p,i={},p={},c={},r={},C=1,q=2\x1b\\",
                            placement.y + 1,
                            placement.x + 1,
                            picture.id,
                            index + 1,
                            placement.cols,
                            placement.rows
                        )?;
                    }
                    Protocol::Iterm2 => {
                        write!(
                            out,
                            "\x1b[{};{}H\x1b]1337;File=inline=1;size={};width={};height={};preserveAspectRatio=1:{}\x07",
                            placement.y + 1,
                            placement.x + 1,
                            picture.png.len(),
                            placement.cols,
                            placement.rows,
                            base64(&picture.png)
                        )?;
                    }
                }
            }
            out.write_all(b"\x1b8")?;
        }

        self.shown = wanted;
        self.shown_with = self.protocol;
        out.flush()
    }

    /// Removes the pictures from the screen (when the terminal UI ends).
    pub fn finish(&mut self, out: &mut impl Write) -> io::Result<()> {
        self.wanted.clear();
        self.present(out)
    }
}

/// Sends the picture to the terminal (once): the data goes in pieces of at most 4096 base64 characters.
fn transmit_kitty(out: &mut impl Write, picture: &Picture) -> io::Result<()> {
    let data = base64(&picture.png);
    let pieces: Vec<&[u8]> = data.as_bytes().chunks(4096).collect();
    for (index, piece) in pieces.iter().enumerate() {
        let more = u8::from(index + 1 < pieces.len());
        if index == 0 {
            write!(out, "\x1b_Ga=t,f=100,i={},q=2,m={more};", picture.id)?;
        } else {
            write!(out, "\x1b_Gm={more};")?;
        }
        out.write_all(piece)?;
        out.write_all(b"\x1b\\")?;
    }
    Ok(())
}

pub fn base64(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { TABLE[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[n as usize & 63] as char } else { '=' });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |name| pairs.iter().find(|(k, _)| *k == name).map(|(_, v)| v.to_string())
    }

    #[test]
    fn terminals_are_recognised() {
        assert_eq!(detect_with(&env(&[("KITTY_WINDOW_ID", "1"), ("TERM", "xterm-kitty")])), Some(Protocol::Kitty));
        assert_eq!(detect_with(&env(&[("TERM_PROGRAM", "ghostty")])), Some(Protocol::Kitty));
        assert_eq!(detect_with(&env(&[("TERM_PROGRAM", "iTerm.app")])), Some(Protocol::Iterm2));
        assert_eq!(detect_with(&env(&[("TERM_PROGRAM", "WezTerm")])), Some(Protocol::Iterm2));
        // plain terminals, and anything inside tmux or screen, get none
        assert_eq!(detect_with(&env(&[("TERM", "xterm-256color")])), None);
        assert_eq!(detect_with(&env(&[("TERM", "xterm-kitty"), ("TMUX", "/tmp/tmux-1000/default,1,0")])), None);
        assert_eq!(detect_with(&env(&[("KITTY_WINDOW_ID", "1"), ("STY", "123.pts-0")])), None);
        assert_eq!(resolve("off"), None);
        assert_eq!(resolve("kitty"), Some(Protocol::Kitty));
        assert_eq!(resolve("iterm2"), Some(Protocol::Iterm2));
    }

    #[test]
    fn pictures_keep_their_shape() {
        // a square logo in a 3x1 box: one row is 16 px, so it is 2 columns (16 px) wide
        assert_eq!(fit_cells(100, 100, 3, 1), (2, 1));
        // a wide picture fills the width
        assert_eq!(fit_cells(300, 100, 22, 8), (22, 4));
        // a tall one fills the height
        assert_eq!(fit_cells(100, 300, 22, 8), (5, 8));
        // never zero, never over the box
        assert_eq!(fit_cells(1000, 10, 4, 4), (4, 1));
        assert_eq!(fit_cells(0, 0, 4, 4), (4, 4));
    }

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

    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"M"), "TQ==");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"hello world"), "aGVsbG8gd29ybGQ=");
    }

    fn picture(id: u32) -> Arc<Picture> {
        Arc::new(Picture { id, width: 100, height: 100, png: vec![1, 2, 3, 4, 5] })
    }

    #[test]
    fn kitty_pictures_are_sent_once_and_only_redrawn_when_they_change() {
        let mut layer = ImageLayer::new();
        layer.configure("kitty", Path::new("/tmp"));
        let mut out: Vec<u8> = Vec::new();

        layer.begin_frame();
        layer.want_picture(picture(7), 3, 4, 3, 1);
        layer.present(&mut out).unwrap();
        let text = String::from_utf8_lossy(&out).to_string();
        assert!(text.contains("a=t,f=100,i=7,q=2,m=0;"), "{text}"); // the data
        assert!(text.contains("\x1b[5;4H\x1b_Ga=p,i=7,p=1,c=2,r=1,C=1,q=2"), "{text}"); // row 5, column 4

        // the same again: nothing is written
        out.clear();
        layer.begin_frame();
        layer.want_picture(picture(7), 3, 4, 3, 1);
        layer.present(&mut out).unwrap();
        assert!(out.is_empty());

        // moved: the old one is deleted, the new one placed, the data not sent again
        layer.begin_frame();
        layer.want_picture(picture(7), 3, 6, 3, 1);
        layer.present(&mut out).unwrap();
        let text = String::from_utf8_lossy(&out).to_string();
        assert!(text.contains("a=d,d=a"), "{text}");
        assert!(text.contains("a=p,i=7"), "{text}");
        assert!(!text.contains("a=t"), "{text}");

        // nothing wanted any more (for example a popup is open): everything is deleted
        out.clear();
        layer.begin_frame();
        layer.suppress();
        layer.present(&mut out).unwrap();
        assert!(String::from_utf8_lossy(&out).contains("a=d,d=a"));
    }

    #[test]
    fn iterm2_pictures_carry_their_data_and_are_blanked_when_removed() {
        let mut layer = ImageLayer::new();
        layer.configure("iterm2", Path::new("/tmp"));
        let mut out: Vec<u8> = Vec::new();
        layer.begin_frame();
        layer.want_picture(picture(9), 0, 0, 3, 1);
        layer.present(&mut out).unwrap();
        let text = String::from_utf8_lossy(&out).to_string();
        assert!(text.contains("]1337;File=inline=1;size=5;width=2;height=1;preserveAspectRatio=1:AQIDBAU="), "{text}");

        out.clear();
        layer.begin_frame();
        layer.present(&mut out).unwrap();
        assert!(String::from_utf8_lossy(&out).contains("\x1b[1;1H  "), "blank the 2 cells of the old picture");
    }

    #[test]
    fn no_protocol_no_pictures() {
        let mut layer = ImageLayer::new();
        layer.configure("off", Path::new("/tmp"));
        let mut out: Vec<u8> = Vec::new();
        layer.begin_frame();
        assert!(!layer.active());
        layer.want_picture(picture(1), 0, 0, 3, 1);
        layer.present(&mut out).unwrap();
        assert!(out.is_empty());
    }
}
