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

use crate::imagecache::{self, Kind};

#[derive(Clone)]
pub struct ImageStore {
    shared: Arc<Mutex<Shared>>,
    /// (address, logo or programme picture, keep it on disk)
    sender: mpsc::Sender<(String, Kind, bool)>,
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
    /// Starts the worker threads; `cache_dir` is the cache folder, the pictures are kept in `images/` in it.
    pub fn start(cache_dir: PathBuf) -> ImageStore {
        let (sender, receiver) = mpsc::channel::<(String, Kind, bool)>();
        let receiver = Arc::new(Mutex::new(receiver));
        let shared = Arc::new(Mutex::new(Shared { next_id: 100, ..Shared::default() }));

        for _ in 0..3 {
            let receiver = receiver.clone();
            let shared = shared.clone();
            let cache_dir = cache_dir.clone();
            std::thread::spawn(move || loop {
                let request = match receiver.lock() {
                    Ok(receiver) => receiver.recv(),
                    Err(_) => return,
                };
                let Ok((url, kind, keep)) = request else { return };

                let folder = imagecache::folder(&cache_dir, kind);
                let result = imagecache::download(&folder, &url, keep).and_then(|bytes| prepare(&bytes));
                if let Err(why) = &result {
                    imagecache::log_failure(&cache_dir, &url, why);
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

    /// The picture if it is ready; otherwise it is fetched in the background (and kept on disk if `keep`).
    pub fn get(&self, url: &str, kind: Kind, keep: bool) -> Lookup {
        let Ok(mut state) = self.shared.lock() else { return Lookup::Failed };
        if let Some(picture) = state.ready.get(url) {
            return Lookup::Ready(picture.clone());
        }
        if state.failed.contains(url) {
            return Lookup::Failed;
        }
        if state.queued.insert(url.to_string()) && self.sender.send((url.to_string(), kind, keep)).is_err() {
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
    /// Keep programme pictures on disk (logos always are).
    cache_pictures: bool,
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
            cache_pictures: true,
            store: None,
            wanted: Vec::new(),
            shown: Vec::new(),
            shown_with: None,
            transmitted: HashSet::new(),
            suppressed: false,
        }
    }

    /// Applies the setting ("auto", "kitty", "iterm2", "off") and where pictures are cached.
    pub fn configure(&mut self, setting: &str, cache_dir: &Path, cache_pictures: bool) {
        self.cache_pictures = cache_pictures;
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

    pub fn lookup(&mut self, url: &str, kind: Kind) -> Lookup {
        if !self.active() {
            return Lookup::Failed;
        }
        let keep = kind == Kind::Logo || self.cache_pictures;
        let dir = self.cache_dir.clone();
        self.store.get_or_insert_with(|| ImageStore::start(dir)).get(url, kind, keep)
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
        layer.configure("kitty", Path::new("/tmp"), true);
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
        layer.configure("iterm2", Path::new("/tmp"), true);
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
        layer.configure("off", Path::new("/tmp"), true);
        let mut out: Vec<u8> = Vec::new();
        layer.begin_frame();
        assert!(!layer.active());
        layer.want_picture(picture(1), 0, 0, 3, 1);
        layer.present(&mut out).unwrap();
        assert!(out.is_empty());
    }
}
