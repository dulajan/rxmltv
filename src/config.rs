//! The updater's settings as a file (`rxmltv.conf`), as a command line, and the helpers the terminal UI uses
//! to change the group and channel selection.
#![cfg_attr(not(feature = "tui"), allow(dead_code))]

use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::groups::normalize;
use crate::i18n::Lang;
use crate::t;
use crate::upload::Protocol;
use crate::util::with_suffix;
use crate::{ChannelRequest, Options};

/// The hidden folder where rxmltv keeps what it creates: ~/.rxmltv (the settings file, the favorites, the
/// channel order and the cache).
pub fn app_dir() -> PathBuf {
    crate::util::home_dir().map(|home| home.join(".rxmltv")).unwrap_or_else(|| PathBuf::from(".rxmltv"))
}

/// Where the terminal UI keeps the settings unless told otherwise.
pub fn default_path() -> PathBuf {
    app_dir().join("rxmltv.conf")
}

pub fn default_cache_dir() -> String {
    app_dir().join("cache").to_string_lossy().to_string()
}

// ---------- colours (for the terminal UI's dots) ----------

pub const COLOR_NAMES: [&str; 21] = [
    "black", "red", "green", "yellow", "blue", "magenta", "cyan", "gray", "darkgray", "lightred", "lightgreen",
    "lightyellow", "lightblue", "lightmagenta", "lightcyan", "white", "orange", "pink", "purple", "brown", "teal",
];

/// "20:00", "8:30" or "20" as minutes since midnight.
pub fn parse_clock(text: &str) -> Option<u32> {
    let text = text.trim();
    let (hours, minutes) = text.split_once(':').unwrap_or((text, "0"));
    let hours: u32 = hours.trim().parse().ok()?;
    let minutes: u32 = minutes.trim().parse().ok()?;
    if hours < 24 && minutes < 60 {
        Some(hours * 60 + minutes)
    } else {
        None
    }
}

pub fn format_clock(minutes: u32) -> String {
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

/// A colour name from COLOR_NAMES, or #rrggbb.
pub fn valid_color(text: &str) -> bool {
    let t = text.trim().to_ascii_lowercase();
    if COLOR_NAMES.contains(&t.as_str()) {
        return true;
    }
    t.len() == 7 && t.starts_with('#') && t[1..].chars().all(|c| c.is_ascii_hexdigit())
}

/// A genre keyword and the colour of its dot. The keyword is matched (without diacritics, any case) against
/// the programme's categories.
#[derive(Clone, Debug, PartialEq)]
pub struct GenreColor {
    pub keyword: String,
    pub color: String,
}

/// How the terminal UI looks.
#[derive(Clone, Debug)]
pub struct UiOptions {
    pub show_quality: bool,
    pub show_new: bool,
    pub show_rerun: bool,
    pub favorite_color: String,
    /// Show the country code before channel names.
    pub show_country: bool,
    /// The colour of the dot before the time of a programme that has a notification.
    pub notify_color: String,
    /// Terminal graphics for pictures: "auto", "kitty", "iterm2" or "off".
    pub graphics: String,
    /// Show channel logos before the channel names, and pictures with the programme details (when the terminal can).
    pub show_logos: bool,
    pub show_pictures: bool,
    /// When prime time starts, in minutes since midnight (20:00 = 1200).
    pub primetime: u32,
    /// Highlight the programme that is on at prime time in the Guide.
    pub highlight_primetime: bool,
    /// Show the guide as columns, one per channel, instead of a channel list and one programme list.
    pub grid_layout: bool,
    /// Channels as rows, time across (when set `grid_layout` is not).
    pub timeline_layout: bool,
    /// The first rule that matches wins.
    pub genre_colors: Vec<GenreColor>,
}

impl Default for UiOptions {
    fn default() -> Self {
        let rule = |keyword: &str, color: &str| GenreColor { keyword: keyword.to_string(), color: color.to_string() };
        UiOptions {
            show_quality: true,
            show_new: true,
            show_rerun: true,
            favorite_color: "orange".to_string(),
            show_country: true,
            notify_color: "lightcyan".to_string(),
            graphics: "auto".to_string(),
            show_logos: true,
            show_pictures: true,
            primetime: 20 * 60,
            highlight_primetime: true,
            grid_layout: false,
            timeline_layout: false,
            genre_colors: vec![
                rule("serial", "blue"),
                rule("series", "blue"),
                rule("film", "red"),
                rule("movie", "red"),
                rule("zpravy", "yellow"),
                rule("news", "yellow"),
                rule("sport", "green"),
                rule("dokument", "cyan"),
                rule("documentar", "cyan"),
                rule("deti", "magenta"),
                rule("children", "magenta"),
                rule("kids", "magenta"),
                rule("hudba", "lightblue"),
                rule("music", "lightblue"),
                rule("zabav", "gray"),
                rule("entertain", "gray"),
            ],
        }
    }
}

impl UiOptions {
    /// The guide layout: "list", "grid" or "timeline".
    pub fn layout(&self) -> &'static str {
        if self.timeline_layout {
            "timeline"
        } else if self.grid_layout {
            "grid"
        } else {
            "list"
        }
    }

    /// list, then grid, then timeline, then list again.
    pub fn cycle_layout(&mut self) {
        let next = match self.layout() {
            "list" => "grid",
            "grid" => "timeline",
            _ => "list",
        };
        self.set_layout(next);
    }

    pub fn set_layout(&mut self, name: &str) {
        self.grid_layout = name == "grid";
        self.timeline_layout = name == "timeline";
    }

    /// The dot colours for a programme whose categories, normalized and joined, are `genres`: one for each rule
    /// that matches, in the order of the rules (the same colour is not repeated).
    pub fn genre_colors_for(&self, genres: &str) -> Vec<&str> {
        let mut colors: Vec<&str> = Vec::new();
        for rule in &self.genre_colors {
            let keyword = normalize(&rule.keyword);
            if !keyword.is_empty() && genres.contains(&keyword) && !colors.contains(&rule.color.as_str()) {
                colors.push(rule.color.as_str());
            }
        }
        colors
    }

    /// The dot colour for a programme whose categories, normalized and joined, are `genres`.
    pub fn genre_color(&self, genres: &str) -> Option<&str> {
        self.genre_colors
            .iter()
            .find(|g| {
                let keyword = normalize(&g.keyword);
                !keyword.is_empty() && genres.contains(&keyword)
            })
            .map(|g| g.color.as_str())
    }
}

fn at(line: usize, message: String) -> String {
    format!("line {line}: {message}")
}

fn parse_bool(value: &str) -> Option<bool> {
    match value.to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" | "1" => Some(true),
        "false" | "no" | "off" | "0" => Some(false),
        _ => None,
    }
}

pub fn load(path: &Path) -> Result<Options, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    parse(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// One `key = value` per line; `#` starts a comment line. `channel` may repeat.
pub fn parse(text: &str) -> Result<Options, String> {
    let mut o = Options::default();
    let mut genres_replaced = false; // the first genre_color line replaces the built-in rules

    for (index, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let number = index + 1;
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            return Err(at(number, "expected \"key = value\".".to_string()));
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim();
        let flag = |name: &str| parse_bool(value).ok_or_else(|| at(number, format!("{name} must be true or false.")));
        let text_value = |name: &str| {
            if value.is_empty() {
                Err(at(number, format!("{name} must not be empty.")))
            } else {
                Ok(value.to_string())
            }
        };

        match key.as_str() {
            "days" => o.days = crate::parse_positive("days", value).map_err(|m| at(number, m))?,
            "concurrency" => {
                o.concurrency = crate::parse_concurrency("concurrency", value).map_err(|m| at(number, m))?
            }
            "output" => o.output = crate::util::expand_home(&text_value("output")?).to_string_lossy().to_string(),
            "cache_dir" => o.cache_dir = text_value("cache_dir")?,
            "groups" => {
                let list: Vec<String> = value
                    .split(',')
                    .map(str::trim)
                    .filter(|g| !g.is_empty())
                    .map(String::from)
                    .collect();
                o.groups = if list.is_empty() { None } else { Some(list) };
            }
            "channel" => o.channels.push(ChannelRequest::parse(value).map_err(|m| at(number, m))?),
            "clean_cache" => o.clean_cache = flag("clean_cache")?,
            "strip_hd_tv" => o.strip_hd_tv = flag("strip_hd_tv")?,
            "keep_title_numbers" => o.keep_title_numbers = flag("keep_title_numbers")?,
            "keep_empty_channels" => o.keep_empty_channels = flag("keep_empty_channels")?,
            "no_images" => o.no_images = flag("no_images")?,
            "retry_missing" => o.retry_missing = flag("retry_missing")?,
            "language" => {
                o.language = Lang::parse(value)
                    .ok_or_else(|| at(number, "language must be en, cs or sk.".to_string()))?;
            }
            "refresh_channels" => o.refresh_channels = flag("refresh_channels")?,
            "compress_cache" => o.compress_cache = flag("compress_cache")?,
            "show_quality" => o.ui.show_quality = flag("show_quality")?,
            "show_new" => o.ui.show_new = flag("show_new")?,
            "show_country" => o.ui.show_country = flag("show_country")?,
            "show_logos" => o.ui.show_logos = flag("show_logos")?,
            "show_pictures" => o.ui.show_pictures = flag("show_pictures")?,
            "graphics" => {
                let value = value.to_ascii_lowercase();
                if !["auto", "kitty", "iterm2", "off"].contains(&value.as_str()) {
                    return Err(at(number, "graphics must be auto, kitty, iterm2 or off.".to_string()));
                }
                o.ui.graphics = value;
            }
            "highlight_primetime" => o.ui.highlight_primetime = flag("highlight_primetime")?,
            "primetime" => {
                o.ui.primetime = parse_clock(value)
                    .ok_or_else(|| at(number, "primetime must be a time like 20:00.".to_string()))?;
            }
            "english_genres" => o.english_genres = flag("english_genres")?,
            "tui_serve" => o.tui_serve = flag("tui_serve")?,
            "service_serve" => o.service_serve = flag("service_serve")?,
            "update_times" => {
                let mut times = Vec::new();
                for part in value.split(',').map(str::trim).filter(|p| !p.is_empty()) {
                    times.push(parse_clock(part).ok_or_else(|| {
                        at(number, format!("update_times: \"{part}\" is not a time like 04:30."))
                    })?);
                }
                o.update_times = times;
            }
            "notify_popup" => o.notify_popup = flag("notify_popup")?,
            "notify_sound" => o.notify_sound = flag("notify_sound")?,
            "notify_apprise" => o.notify_apprise = flag("notify_apprise")?,
            "apprise_command" => o.apprise_command = text_value("apprise_command")?,
            "apprise_urls" => o.apprise_urls = value.to_string(),
            "notify_minutes" => {
                o.notify_minutes = value
                    .parse::<u32>()
                    .ok()
                    .filter(|m| (1..=1440).contains(m))
                    .ok_or_else(|| at(number, "notify_minutes must be a number from 1 to 1440.".to_string()))?;
            }
            "notify_repeat" => {
                o.notify_repeat = crate::notify::Repeat::parse(value)
                    .ok_or_else(|| at(number, "notify_repeat must be once or always.".to_string()))?;
            }
            "notify_scope" => {
                o.notify_scope = crate::notify::Scope::parse(value)
                    .ok_or_else(|| at(number, "notify_scope must be channel or all.".to_string()))?;
            }
            "notify_color" => {
                if !valid_color(value) {
                    return Err(at(number, format!("\"{value}\" is not a colour (a name like red, or #rrggbb).")));
                }
                o.ui.notify_color = value.to_string();
            }
            "serve_port" => {
                o.serve_port = value
                    .parse::<u16>()
                    .ok()
                    .filter(|p| *p > 0)
                    .ok_or_else(|| at(number, "serve_port must be a number from 1 to 65535.".to_string()))?;
            }
            "serve_bind" => o.serve_bind = text_value("serve_bind")?,
            "slovak_genres" => o.slovak_genres = flag("slovak_genres")?,
            "show_rerun" => o.ui.show_rerun = flag("show_rerun")?,
            "favorite_color" => {
                if !valid_color(value) {
                    return Err(at(number, format!("\"{value}\" is not a colour (a name like red, or #rrggbb).")));
                }
                o.ui.favorite_color = value.to_string();
            }
            "guide_layout" => {
                match value.to_ascii_lowercase().as_str() {
                    name @ ("list" | "grid" | "timeline") => o.ui.set_layout(name),
                    _ => return Err(at(number, "guide_layout must be list, grid or timeline.".to_string())),
                }
            }
            "genre_colors" => {
                // "none" means no rules at all
                o.ui.genre_colors.clear();
                genres_replaced = true;
            }
            "genre_color" => {
                let Some((keyword, color)) = value.split_once('=') else {
                    return Err(at(number, "expected \"genre_color = keyword = colour\".".to_string()));
                };
                let (keyword, color) = (keyword.trim(), color.trim());
                if keyword.is_empty() || !valid_color(color) {
                    return Err(at(number, format!("\"{value}\": needs a keyword and a colour (red, #rrggbb ...).")));
                }
                if !genres_replaced {
                    o.ui.genre_colors.clear();
                    genres_replaced = true;
                }
                o.ui.genre_colors.push(GenreColor { keyword: keyword.to_string(), color: color.to_string() });
            }
            "combine" => o.combines.push(crate::combine::Combine::parse(value).map_err(|m| at(number, m))?),
            "import" => o.imports.push(crate::import::ImportSource::parse(value).map_err(|m| at(number, m))?),
            "web_ui" => o.web_ui = flag("web_ui")?,
            "web_user" => o.web_user = text_value("web_user")?,
            "web_password" => o.web_password = value.to_string(),
            "web_dir" => o.web_dir = value.to_string(),
            "public_file" => o.public_file = flag("public_file")?,
            "use_server" => o.use_server = flag("use_server")?,
            "cache_pictures" => o.cache_pictures = flag("cache_pictures")?,
            "keep_days" => o.keep_days = crate::parse_range("keep_days", value, 0, 60).map_err(|m| at(number, m))?,
            "picture_cache_days" => {
                o.picture_cache_days =
                    crate::parse_range("picture_cache_days", value, 1, 365).map_err(|m| at(number, m))?
            }
            "download_images" => {
                let value = value.to_ascii_lowercase();
                if !["off", "logos", "all"].contains(&value.as_str()) {
                    return Err(at(number, "download_images must be off, logos or all.".to_string()));
                }
                o.download_images = value;
            }
            "post_command" => o.post_command = value.to_string(),
            "upload_after_update" => o.upload.enabled = flag("upload_after_update")?,
            "upload_protocol" => {
                o.upload.protocol = Protocol::parse(value)
                    .ok_or_else(|| at(number, "upload_protocol must be ftp, ftps, sftp, webdav, webdavs, smb or nfs.".to_string()))?;
            }
            "upload_host" => o.upload.host = value.to_string(),
            "upload_port" => {
                o.upload.port = if value.is_empty() {
                    None
                } else {
                    Some(value.parse::<u16>().ok().filter(|p| *p > 0).ok_or_else(|| {
                        at(number, "upload_port must be a number from 1 to 65535.".to_string())
                    })?)
                };
            }
            "upload_user" => o.upload.username = value.to_string(),
            "upload_password" => o.upload.password = value.to_string(),
            "upload_folder" => o.upload.folder = value.to_string(),
            "upload_name" => o.upload.remote_name = value.to_string(),
            "upload_key" => o.upload.key_file = value.to_string(),
            "upload_key_passphrase" => o.upload.key_passphrase = value.to_string(),
            "upload_insecure" => o.upload.insecure = flag("upload_insecure")?,
            other => return Err(at(number, format!("unknown setting \"{other}\"."))),
        }
    }

    Ok(o)
}

fn request_text(r: &ChannelRequest) -> String {
    match &r.new_id {
        Some(new_id) => format!("{} = {}", r.id, new_id),
        None => r.id.clone(),
    }
}

pub fn to_text(o: &Options) -> String {
    let mut s = String::new();
    s.push_str("# rxmltv settings. Written by `rxmltv --tui`, used with `rxmltv --config <this file>`.\n");
    s.push_str("# One \"key = value\" per line; lines starting with # are comments; \"channel\" may repeat.\n\n");
    let _ = writeln!(s, "days = {}", o.days);
    let _ = writeln!(s, "output = {}", o.output);
    let _ = writeln!(s, "cache_dir = {}", o.cache_dir);
    let _ = writeln!(s, "concurrency = {}", o.concurrency);
    let _ = writeln!(s, "groups = {}", o.groups.as_ref().map(|g| g.join(", ")).unwrap_or_default());
    for c in &o.channels {
        let _ = writeln!(s, "channel = {}", request_text(c));
    }
    let _ = writeln!(s, "clean_cache = {}", o.clean_cache);
    let _ = writeln!(s, "strip_hd_tv = {}", o.strip_hd_tv);
    let _ = writeln!(s, "keep_title_numbers = {}", o.keep_title_numbers);
    let _ = writeln!(s, "keep_empty_channels = {}", o.keep_empty_channels);
    let _ = writeln!(s, "no_images = {}", o.no_images);
    let _ = writeln!(s, "retry_missing = {}", o.retry_missing);
    let _ = writeln!(s, "refresh_channels = {}", o.refresh_channels);
    let _ = writeln!(s, "language = {}", o.language.code());
    let _ = writeln!(s, "compress_cache = {}", o.compress_cache);
    let _ = writeln!(s, "english_genres = {}", o.english_genres);
    let _ = writeln!(s, "\n# Sharing the output file over HTTP (rxmltv --serve, or while the terminal UI is open)");
    let _ = writeln!(s, "tui_serve = {}", o.tui_serve);
    let _ = writeln!(s, "web_ui = {}", o.web_ui);
    let _ = writeln!(s, "web_user = {}", o.web_user);
    let _ = writeln!(s, "web_password = {}", o.web_password);
    let _ = writeln!(s, "web_dir = {}", o.web_dir);
    let _ = writeln!(s, "public_file = {}", o.public_file);
    let _ = writeln!(s, "\n# Running as a service (rxmltv --service): update at these times of day, also share over HTTP");
    let times: Vec<String> = o.update_times.iter().map(|m| format_clock(*m)).collect();
    let _ = writeln!(s, "update_times = {}", times.join(", "));
    let _ = writeln!(s, "service_serve = {}", o.service_serve);
    let _ = writeln!(s, "\n# Notifications about programmes (Apprise: https://appriseit.com/)");
    let _ = writeln!(s, "notify_popup = {}", o.notify_popup);
    let _ = writeln!(s, "notify_sound = {}", o.notify_sound);
    let _ = writeln!(s, "notify_apprise = {}", o.notify_apprise);
    let _ = writeln!(s, "apprise_command = {}", o.apprise_command);
    let _ = writeln!(s, "apprise_urls = {}", o.apprise_urls);
    let _ = writeln!(s, "notify_minutes = {}", o.notify_minutes);
    let _ = writeln!(s, "notify_repeat = {}", o.notify_repeat.code());
    let _ = writeln!(s, "notify_scope = {}", o.notify_scope.code());
    let _ = writeln!(s, "notify_color = {}", o.ui.notify_color);
    let _ = writeln!(s, "serve_port = {}", o.serve_port);
    let _ = writeln!(s, "serve_bind = {}", o.serve_bind);
    let _ = writeln!(s, "slovak_genres = {}", o.slovak_genres);

    let _ = writeln!(s, "\n# Terminal UI");
    let _ = writeln!(s, "show_quality = {}", o.ui.show_quality);
    let _ = writeln!(s, "show_new = {}", o.ui.show_new);
    let _ = writeln!(s, "show_country = {}", o.ui.show_country);
    let _ = writeln!(s, "graphics = {}", o.ui.graphics);
    let _ = writeln!(s, "show_logos = {}", o.ui.show_logos);
    let _ = writeln!(s, "show_pictures = {}", o.ui.show_pictures);
    let _ = writeln!(s, "primetime = {}", format_clock(o.ui.primetime));
    let _ = writeln!(s, "highlight_primetime = {}", o.ui.highlight_primetime);
    let _ = writeln!(s, "show_rerun = {}", o.ui.show_rerun);
    let _ = writeln!(s, "favorite_color = {}", o.ui.favorite_color);
    let _ = writeln!(s, "guide_layout = {}", o.ui.layout());
    if o.ui.genre_colors.is_empty() {
        let _ = writeln!(s, "genre_colors = none");
    }
    for g in &o.ui.genre_colors {
        let _ = writeln!(s, "genre_color = {} = {}", g.keyword, g.color);
    }

    let _ = writeln!(s, "\n# After an update. {{file}} in the command is the output file.");
    let _ = writeln!(s, "use_server = {}", o.use_server);
    for combine in &o.combines {
        let _ = writeln!(s, "combine = {}", combine.to_line());
    }
    for source in &o.imports {
        let _ = writeln!(s, "import = {}", source.to_line());
    }
    let _ = writeln!(s, "keep_days = {}", o.keep_days);
    let _ = writeln!(s, "cache_pictures = {}", o.cache_pictures);
    let _ = writeln!(s, "picture_cache_days = {}", o.picture_cache_days);
    let _ = writeln!(s, "download_images = {}", o.download_images);
    let _ = writeln!(s, "post_command = {}", o.post_command);
    let _ = writeln!(s, "\n# Upload (needs curl). Leave upload_password empty to use $RXMLTV_UPLOAD_PASSWORD.");
    let _ = writeln!(s, "upload_after_update = {}", o.upload.enabled);
    let _ = writeln!(s, "upload_protocol = {}", o.upload.protocol.name());
    let _ = writeln!(s, "upload_host = {}", o.upload.host);
    let _ = writeln!(s, "upload_port = {}", o.upload.port.map(|p| p.to_string()).unwrap_or_default());
    let _ = writeln!(s, "upload_user = {}", o.upload.username);
    let _ = writeln!(s, "upload_password = {}", o.upload.password);
    let _ = writeln!(s, "upload_folder = {}", o.upload.folder);
    let _ = writeln!(s, "upload_name = {}", o.upload.remote_name);
    let _ = writeln!(s, "upload_key = {}", o.upload.key_file);
    let _ = writeln!(s, "upload_key_passphrase = {}", o.upload.key_passphrase);
    let _ = writeln!(s, "upload_insecure = {}", o.upload.insecure);
    s
}

/// Written under a temporary name first, so a crash never leaves a half-written settings file.
// ---------- editing single settings (the web UI) ----------

/// The value lines of a setting as the settings file has them (`genre_color` gives the rules; the list settings
/// give one entry per line).
pub fn setting_values(o: &Options, key: &str) -> Vec<String> {
    to_text(o)
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .filter(|(k, _)| k.trim().eq_ignore_ascii_case(key))
        .map(|(_, v)| v.trim().to_string())
        .collect()
}

/// The settings file text with the lines of `key` replaced by `key = value` for each of `values` (at the place of the
/// first old line, or at the end). For `genre_color` the "no rules" marker is handled too.
pub fn with_setting(text: &str, key: &str, values: &[String]) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut at: Option<usize> = None;
    let is_ours = |line: &str| {
        let name = line.split_once('=').map(|(k, _)| k.trim().to_ascii_lowercase()).unwrap_or_default();
        !line.trim_start().starts_with('#') && (name == key || (key == "genre_color" && name == "genre_colors"))
    };
    for line in text.lines() {
        if is_ours(line) {
            at.get_or_insert(lines.len());
        } else {
            lines.push(line.to_string());
        }
    }
    let mut new: Vec<String> = values.iter().map(|v| format!("{key} = {v}")).collect();
    if key == "genre_color" && values.is_empty() {
        new.push("genre_colors = none".to_string());
    }
    let at = at.unwrap_or(lines.len());
    lines.splice(at..at, new);
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// Applies changes one at a time. Returns the options with every change that is valid, and the errors (key, message) of
/// the ones that are not.
pub fn apply_settings(o: &Options, changes: &[(String, Vec<String>)]) -> (Options, Vec<(String, String)>) {
    let mut text = to_text(o);
    let mut errors = Vec::new();
    for (key, values) in changes {
        let candidate = with_setting(&text, key, values);
        match parse(&candidate) {
            Ok(_) => text = candidate,
            Err(e) => errors.push((key.clone(), e)),
        }
    }
    let mut new = parse(&text).unwrap_or_else(|_| o.clone());
    new.config_path = o.config_path.clone();
    (new, errors)
}

pub fn save(path: &Path, o: &Options) -> io::Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        crate::util::create_folder(parent).map_err(io::Error::other)?;
    }
    let tmp = with_suffix(path, ".tmp");
    fs::write(&tmp, to_text(o))?;
    #[cfg(unix)]
    if !o.upload.password.is_empty()
        || !o.upload.key_passphrase.is_empty()
        || !o.apprise_urls.is_empty()
        || !o.web_password.is_empty()
        || o.imports.iter().any(|s| s.has_credentials())
    {
        // the file holds a password: only its owner may read it
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(&tmp, path)
}

pub(crate) fn quote(s: &str) -> String {
    let safe = !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "_-./:=,+@%".contains(c));
    if safe {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// The settings as a command line (only what differs from the defaults), e.g. for a cron job.
pub fn command_line(o: &Options) -> String {
    let d = Options::default();
    let mut parts: Vec<String> = vec!["rxmltv".to_string()];

    if o.days != d.days {
        parts.push(format!("--days {}", o.days));
    }
    if o.output != d.output {
        parts.push(format!("--output {}", quote(&o.output)));
    }
    if o.cache_dir != d.cache_dir {
        parts.push(format!("--cache-dir {}", quote(&o.cache_dir)));
    }
    if o.concurrency != d.concurrency {
        parts.push(format!("--concurrency {}", o.concurrency));
    }
    if let Some(groups) = &o.groups {
        parts.push(format!("--groups {}", quote(&groups.join(","))));
    }
    if !o.channels.is_empty() {
        let list: Vec<String> = o
            .channels
            .iter()
            .map(|c| match &c.new_id {
                Some(new_id) => format!("{}={}", c.id, new_id),
                None => c.id.clone(),
            })
            .collect();
        parts.push(format!("--channels {}", quote(&list.join(","))));
    }
    if o.serve_port != d.serve_port {
        parts.push(format!("--port {}", o.serve_port));
    }
    if o.serve_bind != d.serve_bind {
        parts.push(format!("--bind {}", quote(&o.serve_bind)));
    }
    if !o.english_genres {
        parts.push("--no-english-genres".to_string());
    }
    if !o.slovak_genres {
        parts.push("--no-slovak-genres".to_string());
    }
    if o.language != Options::default().language {
        parts.push(format!("--lang {}", o.language.code()));
    }
    if o.upload.enabled {
        parts.push("--upload".to_string());
    }
    if !o.use_server {
        parts.push("--no-server".to_string());
    }
    if !o.web_ui {
        parts.push("--no-web-ui".to_string());
    }
    if o.public_file {
        parts.push("--public-file".to_string());
    }
    if o.web_dir != d.web_dir {
        parts.push(format!("--web-dir {}", quote(&o.web_dir)));
    }
    if o.web_user != d.web_user {
        parts.push(format!("--web-user {}", quote(&o.web_user)));
    }
    for combine in &o.combines {
        parts.push(format!("--combine {}", quote(&combine.to_line())));
    }
    for source in &o.imports {
        parts.push(format!("--import {}", quote(&source.to_line())));
    }
    if o.keep_days != d.keep_days {
        parts.push(format!("--keep-days {}", o.keep_days));
    }
    if o.download_images != d.download_images {
        parts.push(format!("--download-images {}", o.download_images));
    }
    if !o.cache_pictures {
        parts.push("--no-picture-cache".to_string());
    }
    if o.picture_cache_days != d.picture_cache_days {
        parts.push(format!("--picture-cache-days {}", o.picture_cache_days));
    }
    if !o.post_command.trim().is_empty() {
        parts.push(format!("--post-command {}", quote(o.post_command.trim())));
    }
    for (on, flag) in [
        (o.clean_cache, "--clean-cache"),
        (o.strip_hd_tv, "--strip-hd-tv"),
        (o.keep_title_numbers, "--keep-title-numbers"),
        (o.keep_empty_channels, "--keep-empty-channels"),
        (o.no_images, "--no-images"),
        (o.retry_missing, "--retry-missing"),
        (o.refresh_channels, "--refresh-channels"),
        (o.compress_cache, "--compress-cache"),
    ] {
        if on {
            parts.push(flag.to_string());
        }
    }

    parts.join(" ")
}

/// "all channels", "groups cz, sk", "groups cz + 3 channels", "3 channels".
pub fn selection_summary(o: &Options) -> String {
    match (&o.groups, o.channels.len()) {
        (None, 0) => t!("all channels").to_string(),
        (None, n) => t!("{count} channel(s)", count = n),
        (Some(g), 0) => t!("groups {list}", list = g.join(", ")),
        (Some(g), n) => t!("groups {list} + {count} channel(s)", list = g.join(", "), count = n),
    }
}

// ---------- selection helpers (used by the terminal UI's channel picker) ----------

/// Does the entry the user typed or saved ("cz", "České", "ceske") mean this group?
pub fn group_matches(selected: &str, code: &str, name: &str) -> bool {
    let n = normalize(selected);
    n == code || n == normalize(name)
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn group_selected(o: &Options, code: &str, name: &str) -> bool {
    o.groups.as_ref().is_some_and(|g| g.iter().any(|x| group_matches(x, code, name)))
}

pub fn toggle_group(o: &mut Options, code: &str, name: &str) {
    let mut list = o.groups.take().unwrap_or_default();
    if list.iter().any(|x| group_matches(x, code, name)) {
        list.retain(|x| !group_matches(x, code, name));
    } else {
        list.push(code.to_string());
    }
    o.groups = if list.is_empty() { None } else { Some(list) };
}

pub fn channel_request<'a>(o: &'a Options, xml_id: &str) -> Option<&'a ChannelRequest> {
    o.channels.iter().find(|r| r.id.eq_ignore_ascii_case(xml_id))
}

pub fn toggle_channel(o: &mut Options, xml_id: &str) {
    match o.channels.iter().position(|r| r.id.eq_ignore_ascii_case(xml_id)) {
        Some(pos) => {
            o.channels.remove(pos);
        }
        None => o.channels.push(ChannelRequest { id: xml_id.to_string(), new_id: None }),
    }
}

/// Sets (or, with None, removes) the id a channel is written under. Picks the channel if it wasn't picked yet.
pub fn set_new_id(o: &mut Options, xml_id: &str, new_id: Option<String>) {
    match o.channels.iter_mut().find(|r| r.id.eq_ignore_ascii_case(xml_id)) {
        Some(r) => r.new_id = new_id,
        None => o.channels.push(ChannelRequest { id: xml_id.to_string(), new_id }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_a_round_trip() {
        let mut o = Options::default();
        o.days = 3;
        o.output = "/var/www/epg/guide.xml.gz".to_string();
        o.concurrency = 8;
        o.groups = Some(vec!["cz".to_string(), "sk".to_string()]);
        o.channels = vec![
            ChannelRequest { id: "cz-nova-2".into(), new_id: Some("nova.cz".into()) },
            ChannelRequest { id: "en-bbc-9".into(), new_id: None },
        ];
        o.clean_cache = true;
        o.no_images = true;

        let back = parse(&to_text(&o)).unwrap();
        assert_eq!(back.days, 3);
        assert_eq!(back.output, o.output);
        assert_eq!(back.concurrency, 8);
        assert_eq!(back.groups, o.groups);
        assert_eq!(back.channels, o.channels);
        assert!(back.clean_cache && back.no_images && !back.strip_hd_tv);
    }

    #[test]
    fn empty_groups_mean_all_groups() {
        let o = parse("groups =\n").unwrap();
        assert_eq!(o.groups, None);
    }

    #[test]
    fn mistakes_name_the_line() {
        assert!(parse("days = 0").unwrap_err().contains("line 1"));
        assert!(parse("\nnonsense").unwrap_err().contains("line 2"));
        assert!(parse("colour = red").unwrap_err().contains("unknown setting"));
        assert!(parse("no_images = maybe").unwrap_err().contains("true or false"));
        assert!(parse("output =").unwrap_err().contains("must not be empty"));
    }

    #[test]
    fn comments_and_bom_are_ignored() {
        let o = parse("\u{feff}# hello\n\ndays = 2\n").unwrap();
        assert_eq!(o.days, 2);
    }

    #[test]
    fn command_line_shows_only_changes() {
        assert_eq!(command_line(&Options::default()), "rxmltv");
        let mut o = Options::default();
        o.days = 2;
        o.groups = Some(vec!["cz".into(), "sk".into()]);
        o.output = "my guide.xml".into();
        o.clean_cache = true;
        o.channels = vec![ChannelRequest { id: "en-bbc-9".into(), new_id: Some("bbc.uk".into()) }];
        assert_eq!(
            command_line(&o),
            "rxmltv --days 2 --output 'my guide.xml' --groups cz,sk --channels en-bbc-9=bbc.uk --clean-cache"
        );
    }

    #[test]
    fn groups_toggle_by_code_or_name() {
        let mut o = Options::default();
        toggle_group(&mut o, "cz", "České");
        assert_eq!(o.groups, Some(vec!["cz".to_string()]));
        assert!(group_selected(&o, "cz", "České"));
        toggle_group(&mut o, "sk", "Slovenské");
        assert_eq!(o.groups, Some(vec!["cz".to_string(), "sk".to_string()]));

        // a group given by name on the command line is recognised and removed again
        o.groups = Some(vec!["České".to_string()]);
        assert!(group_selected(&o, "cz", "České"));
        toggle_group(&mut o, "cz", "České");
        assert_eq!(o.groups, None);
    }

    #[test]
    fn channels_toggle_and_get_new_ids() {
        let mut o = Options::default();
        toggle_channel(&mut o, "cz-nova-2");
        assert_eq!(o.channels.len(), 1);
        set_new_id(&mut o, "CZ-NOVA-2", Some("nova.cz".into()));
        assert_eq!(channel_request(&o, "cz-nova-2").unwrap().new_id.as_deref(), Some("nova.cz"));
        set_new_id(&mut o, "sk-markiza-3", Some("m.sk".into())); // not picked yet: gets picked
        assert_eq!(o.channels.len(), 2);
        set_new_id(&mut o, "sk-markiza-3", None);
        assert_eq!(channel_request(&o, "sk-markiza-3").unwrap().new_id, None);
        toggle_channel(&mut o, "cz-nova-2");
        assert_eq!(o.channels.len(), 1);
    }

    #[test]
    fn the_example_service_settings_are_valid() {
        let o = parse(include_str!("../packaging/service/rxmltv.conf.example")).unwrap();
        assert_eq!(o.update_times, vec![270]);
        assert!(o.service_serve && o.notify_apprise);
        assert_eq!(o.groups, Some(vec!["cz".to_string(), "sk".to_string()]));
        assert_eq!(o.serve_port, 8080);
    }

    #[test]
    fn the_web_ui_and_its_login_are_saved() {
        let mut o = Options::default();
        assert_eq!((o.web_ui, o.web_user.as_str(), o.web_password.as_str()), (true, "rxmltv", ""));
        assert!(!o.public_file && parse("public_file = true").unwrap().public_file);
        o.web_ui = false;
        o.web_user = "jan".to_string();
        o.web_password = "p ass:w0rd".to_string(); // spaces and colons are fine
        let back = parse(&to_text(&o)).unwrap();
        assert_eq!((back.web_ui, back.web_user.as_str(), back.web_password.as_str()), (false, "jan", "p ass:w0rd"));
        let line = command_line(&o);
        assert!(line.contains("--no-web-ui") && line.contains("--web-user jan"), "{line}");
        assert!(!line.contains("p ass"), "the password never goes on the command line preview: {line}");
    }

    #[test]
    fn single_settings_are_read_and_changed() {
        let o = Options::default();
        assert_eq!(setting_values(&o, "primetime"), vec!["20:00".to_string()]);

        let changes = vec![
            ("days".to_string(), vec!["12".to_string()]),
            ("web_user".to_string(), vec!["jan".to_string()]),
            ("import".to_string(), vec!["https://example.com/a.xml".to_string(), "/srv/b.xml only=x,y".to_string()]),
            ("concurrency".to_string(), vec!["99".to_string()]), // too many: refused
            ("primetime".to_string(), vec!["soon".to_string()]), // not a time: refused
        ];
        let (new, errors) = apply_settings(&o, &changes);
        assert_eq!(new.days, 12);
        assert_eq!(new.web_user, "jan");
        assert_eq!(new.imports.len(), 2);
        assert_eq!(new.imports[1].only, vec!["x".to_string(), "y".to_string()]);
        assert_eq!(new.concurrency, o.concurrency);
        assert_eq!(new.ui.primetime, o.ui.primetime);
        let failed: Vec<&str> = errors.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(failed, vec!["concurrency", "primetime"]);

        // a list setting can be emptied again
        let (back, errors) = apply_settings(&new, &[("import".to_string(), Vec::new())]);
        assert!(errors.is_empty() && back.imports.is_empty());
        assert_eq!(setting_values(&back, "web_user"), vec!["jan".to_string()]);
    }

    #[test]
    fn the_genre_colour_rules_can_be_replaced_and_removed() {
        let o = Options::default();
        let (new, errors) = apply_settings(&o, &[("genre_color".to_string(), vec!["sport = red".to_string(), "film = #00ffaa".to_string()])]);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(new.ui.genre_colors.len(), 2);
        let (none, errors) = apply_settings(&new, &[("genre_color".to_string(), Vec::new())]);
        assert!(errors.is_empty() && none.ui.genre_colors.is_empty());
        assert!(with_setting("a = 1\nb = 2\n", "a", &["3".to_string()]).starts_with("a = 3\nb = 2"));
        assert_eq!(with_setting("a = 1\n", "z", &["9".to_string()]), "a = 1\nz = 9\n");
    }

    #[test]
    fn combined_channels_are_saved() {
        let mut o = Options::default();
        o.combines = vec![
            crate::combine::Combine::parse("ČT :D, ČT art | ČT :D / ČT art").unwrap(),
            crate::combine::Combine::parse("cs film, cs horror").unwrap(),
        ];
        let back = parse(&to_text(&o)).unwrap();
        assert_eq!(back.combines, o.combines);
        assert!(command_line(&o).contains("--combine"), "{}", command_line(&o));
        assert!(parse("combine = just one").unwrap_err().contains("line 1"));
        // the web UI edits them as a list setting
        let (new, errors) = apply_settings(&Options::default(), &[("combine".to_string(), vec!["a, b".to_string()])]);
        assert!(errors.is_empty() && new.combines.len() == 1);
    }

    #[test]
    fn keep_days_and_picture_cache_settings_are_saved() {
        let mut o = Options::default();
        assert_eq!((o.use_server, o.keep_days, o.cache_pictures, o.picture_cache_days), (true, 0, true, 7));
        assert_eq!(o.download_images, "off");
        o.use_server = false;
        o.keep_days = 3;
        o.cache_pictures = false;
        o.picture_cache_days = 30;
        o.download_images = "all".to_string();
        let back = parse(&to_text(&o)).unwrap();
        assert_eq!((back.use_server, back.keep_days, back.cache_pictures, back.picture_cache_days), (false, 3, false, 30));
        assert_eq!(back.download_images, "all");
        let line = command_line(&o);
        for part in ["--no-server", "--keep-days 3", "--download-images all", "--no-picture-cache", "--picture-cache-days 30"] {
            assert!(line.contains(part), "{line}");
        }
        assert!(parse("keep_days = 61").is_err());
        assert!(parse("download_images = some").is_err());
    }

    #[test]
    fn picture_settings_are_saved() {
        let mut o = Options::default();
        assert_eq!((o.ui.graphics.as_str(), o.ui.show_logos, o.ui.show_pictures), ("auto", true, true));
        o.ui.graphics = "kitty".to_string();
        o.ui.show_logos = false;
        let back = parse(&to_text(&o)).unwrap();
        assert_eq!((back.ui.graphics.as_str(), back.ui.show_logos, back.ui.show_pictures), ("kitty", false, true));
        assert!(parse("graphics = sixel").is_err());
    }

    #[test]
    fn import_sources_are_saved() {
        let mut o = Options::default();
        o.imports = vec![
            crate::import::ImportSource::parse("https://example.com/epg.xml.gz").unwrap(),
            crate::import::ImportSource::parse("sftp://me@host/epg.xml key=/home/me/.ssh/id_ed25519 insecure").unwrap(),
        ];
        let back = parse(&to_text(&o)).unwrap();
        assert_eq!(back.imports, o.imports);
        assert!(command_line(&o).contains("--import https://example.com/epg.xml.gz"));
        assert!(parse("import = gopher://x/y").unwrap_err().contains("line 1"));

        // the channels chosen from a source are saved with it
        o.imports[0].only = vec!["a".to_string(), "b".to_string()];
        let back = parse(&to_text(&o)).unwrap();
        assert_eq!(back.imports[0].only, vec!["a".to_string(), "b".to_string()]);
    }

    #[test]
    fn concurrency_has_a_ceiling() {
        assert_eq!(parse("concurrency = 64").unwrap().concurrency, 64);
        assert!(parse("concurrency = 65").unwrap_err().contains("at most 64"));
        assert!(parse("concurrency = 0").is_err());
    }

    #[test]
    fn service_and_notification_settings_are_saved() {
        let mut o = Options::default();
        assert_eq!(o.update_times, vec![240]);
        assert_eq!((o.notify_minutes, o.notify_popup, o.notify_apprise), (5, true, false));

        o.update_times = vec![4 * 60 + 30, 16 * 60];
        o.service_serve = true;
        o.notify_sound = true;
        o.notify_apprise = true;
        o.apprise_command = "apprise --tag family".to_string();
        o.apprise_urls = "tgram://token/chat, mailto://me@example.com".to_string();
        o.notify_minutes = 10;
        o.notify_repeat = crate::notify::Repeat::Always;
        o.notify_scope = crate::notify::Scope::AllChannels;
        o.ui.notify_color = "#00ffaa".to_string();

        let back = parse(&to_text(&o)).unwrap();
        assert_eq!(back.update_times, vec![270, 960]);
        assert!(back.service_serve && back.notify_sound && back.notify_apprise);
        assert_eq!(back.apprise_command, "apprise --tag family");
        assert_eq!(back.apprise_urls, o.apprise_urls);
        assert_eq!(back.notify_minutes, 10);
        assert_eq!(back.notify_repeat, crate::notify::Repeat::Always);
        assert_eq!(back.notify_scope, crate::notify::Scope::AllChannels);
        assert_eq!(back.ui.notify_color, "#00ffaa");

        // no scheduled update at all is allowed
        o.update_times.clear();
        assert!(parse(&to_text(&o)).unwrap().update_times.is_empty());

        assert!(parse("update_times = 04:30, soon").is_err());
        assert!(parse("notify_minutes = 0").is_err());
        assert!(parse("notify_repeat = sometimes").is_err());
        assert!(parse("notify_scope = nowhere").is_err());
    }

    #[test]
    fn primetime_is_a_time_of_day() {
        assert_eq!(parse_clock("20:00"), Some(1200));
        assert_eq!(parse_clock(" 8:30 "), Some(510));
        assert_eq!(parse_clock("20"), Some(1200));
        assert_eq!(parse_clock("24:00"), None);
        assert_eq!(parse_clock("20:60"), None);
        assert_eq!(parse_clock("evening"), None);
        assert_eq!(parse_clock(""), None);
        assert_eq!(format_clock(510), "08:30");

        let mut o = Options::default();
        assert_eq!((o.ui.primetime, o.ui.highlight_primetime), (1200, true));
        o.ui.primetime = 19 * 60 + 30;
        o.ui.highlight_primetime = false;
        let back = parse(&to_text(&o)).unwrap();
        assert_eq!((back.ui.primetime, back.ui.highlight_primetime), (1170, false));
        assert!(parse("primetime = soon").is_err());
    }

    #[test]
    fn the_http_server_settings_are_saved() {
        let mut o = Options::default();
        assert_eq!((o.serve_port, o.serve_bind.as_str(), o.tui_serve), (8080, "0.0.0.0", false));
        o.tui_serve = true;
        o.serve_port = 9090;
        o.serve_bind = "127.0.0.1".to_string();
        let back = parse(&to_text(&o)).unwrap();
        assert!(back.tui_serve);
        assert_eq!((back.serve_port, back.serve_bind.as_str()), (9090, "127.0.0.1"));
        assert!(command_line(&o).contains("--port 9090 --bind 127.0.0.1"));
        // --serve itself is never stored: a settings file must not turn a cron job into a server
        assert!(!to_text(&o).lines().any(|l| l.trim_start().starts_with("serve =")));
        assert!(parse("serve_port = 0").is_err());
        assert!(parse("serve_bind =").is_err());
    }

    #[test]
    fn the_language_is_saved() {
        let mut o = Options::default();
        o.language = Lang::Sk;
        assert_eq!(parse(&to_text(&o)).unwrap().language, Lang::Sk);
        assert!(parse("language = de").is_err());
    }

    #[test]
    fn selection_is_summarised() {
        let mut o = Options::default();
        assert_eq!(selection_summary(&o), "all channels");
        o.groups = Some(vec!["cz".into()]);
        assert_eq!(selection_summary(&o), "groups cz");
        o.channels = vec![ChannelRequest { id: "en-bbc-9".into(), new_id: None }];
        assert_eq!(selection_summary(&o), "groups cz + 1 channel(s)");
    }

    #[test]
    fn ui_and_upload_settings_survive_a_round_trip() {
        let mut o = Options::default();
        o.ui.show_rerun = false;
        o.ui.favorite_color = "#ff8800".to_string();
        o.ui.genre_colors = vec![GenreColor { keyword: "sport".into(), color: "green".into() }];
        o.post_command = "cp {file} /srv/epg.xml".to_string();
        o.upload.enabled = true;
        o.upload.protocol = Protocol::Sftp;
        o.upload.host = "example.com".to_string();
        o.upload.port = Some(2222);
        o.upload.username = "jan".to_string();
        o.upload.folder = "/var/www/epg".to_string();
        o.upload.key_file = "/home/jan/.ssh/id_ed25519".to_string();
        o.upload.insecure = true;

        let back = parse(&to_text(&o)).unwrap();
        assert!(!back.ui.show_rerun && back.ui.show_new);
        assert_eq!(back.ui.favorite_color, "#ff8800");
        assert_eq!(back.ui.genre_colors, o.ui.genre_colors);
        assert_eq!(back.post_command, o.post_command);
        assert!(back.upload.enabled && back.upload.insecure);
        assert_eq!(back.upload.protocol, Protocol::Sftp);
        assert_eq!(back.upload.port, Some(2222));
        assert_eq!(back.upload.key_file, o.upload.key_file);
    }

    #[test]
    fn the_guide_layout_is_saved() {
        let mut o = Options::default();
        assert!(!parse(&to_text(&o)).unwrap().ui.grid_layout);
        o.ui.grid_layout = true;
        assert!(parse(&to_text(&o)).unwrap().ui.grid_layout);
        // the three layouts go round, and are saved
        let mut ui = UiOptions::default();
        assert_eq!(ui.layout(), "list");
        ui.cycle_layout();
        assert_eq!(ui.layout(), "grid");
        ui.cycle_layout();
        assert_eq!((ui.layout(), ui.grid_layout, ui.timeline_layout), ("timeline", false, true));
        ui.cycle_layout();
        assert_eq!(ui.layout(), "list");
        assert!(parse("guide_layout = Timeline").unwrap().ui.timeline_layout);
        assert!(parse("guide_layout = tiles").is_err());
        assert!(parse("guide_layout = tiles").is_err());
    }

    #[test]
    fn genre_rules_can_be_emptied_and_default_otherwise() {
        assert!(!parse("days = 1").unwrap().ui.genre_colors.is_empty());
        let mut o = Options::default();
        o.ui.genre_colors.clear();
        assert!(parse(&to_text(&o)).unwrap().ui.genre_colors.is_empty());
    }

    #[test]
    fn bad_ui_and_upload_values_are_reported() {
        assert!(parse("favorite_color = chartreuse").is_err());
        assert!(parse("genre_color = sport").is_err());
        assert!(parse("genre_color = sport = nope").is_err());
        assert!(parse("upload_protocol = scp").is_err());
        assert!(parse("upload_port = 70000").is_err());
        assert_eq!(parse("upload_port =").unwrap().upload.port, None);
    }

    #[test]
    fn colours_are_checked() {
        assert!(valid_color("Red"));
        assert!(valid_color("#00FFaa"));
        assert!(!valid_color("#00ffa"));
        assert!(!valid_color("reddish"));
    }

    #[test]
    fn several_rules_can_match_one_programme() {
        let ui = UiOptions::default();
        // series (blue) + sports (green); "serial" and "series" are both blue, which counts once
        assert_eq!(ui.genre_colors_for("series serial sportovni sport"), vec!["blue", "green"]);
        assert!(ui.genre_colors_for("nothing").is_empty());
    }

    #[test]
    fn new_options_are_saved() {
        let mut o = Options::default();
        assert!(o.english_genres && o.ui.show_country);
        o.english_genres = false;
        o.slovak_genres = false;
        o.ui.show_country = false;
        let back = parse(&to_text(&o)).unwrap();
        assert!(!back.english_genres && !back.slovak_genres && !back.ui.show_country);
        assert!(command_line(&o).contains("--no-english-genres"));
        assert!(command_line(&o).contains("--no-slovak-genres"));
    }

    #[test]
    fn genres_pick_the_first_matching_rule() {
        let ui = UiOptions::default();
        assert_eq!(ui.genre_color("series akcni drama"), Some("blue"));
        assert_eq!(ui.genre_color("zabava"), Some("gray"));
        assert_eq!(ui.genre_color("something else"), None);
    }

    #[test]
    fn upload_and_command_show_in_the_command_line() {
        let mut o = Options::default();
        o.upload.enabled = true;
        o.post_command = "cp {file} /srv/epg.xml".to_string();
        assert_eq!(command_line(&o), "rxmltv --upload --post-command 'cp {file} /srv/epg.xml'");
    }
}
