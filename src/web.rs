//! The web UI: a responsive guide browser (channels, days, programmes, details, now/next, favorites, search) served by
//! the built-in HTTP server (serve.rs), next to the XMLTV file. It reads the same XMLTV file the terminal UI does and the
//! same favorites file. A user name and password (HTTP Basic) protect everything the server serves; without a password
//! the web UI is read-only. The page is plain HTML, CSS and JavaScript, built into the program (src/web/).
//!
//! The pictures are fetched through the server (`/img?u=`), so that old TLS servers work and nothing in the browser
//! depends on the picture hosts; only addresses that are in the guide can be asked for.
#![cfg_attr(not(feature = "tui"), allow(dead_code))]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use chrono::{NaiveDate, Utc};
use tokio::sync::Mutex;

use crate::guide::{self, Guide, GuideChannel};
use crate::{config, progress, stats, upload, web_settings};
use crate::imagecache::{self, Kind};
use crate::notify::{self, Fired, Repeat, Rule, Rules, Scope};
use crate::serve::{encode_component, percent_decode, Request};
use crate::store::{read_lines, title_key, Favorites};
use crate::Options;

const INDEX_HTML: &str = include_str!("web/index.html");
const APP_JS: &str = include_str!("web/app.js");
const STYLE_CSS: &str = include_str!("web/style.css");
/// The service worker only shows notifications (system notifications need one on phones) and opens the page when one is clicked.
const SERVICE_WORKER: &str = include_str!("web/sw.js");

pub struct Response {
    pub status: u16,
    pub reason: &'static str,
    pub content_type: String,
    pub body: Vec<u8>,
    pub headers: Vec<(&'static str, String)>,
}

impl Response {
    fn new(status: u16, reason: &'static str, content_type: &str, body: Vec<u8>) -> Response {
        Response {
            status,
            reason,
            content_type: content_type.to_string(),
            body,
            headers: vec![
                ("X-Content-Type-Options", "nosniff".to_string()),
                ("Referrer-Policy", "no-referrer".to_string()),
            ],
        }
    }

    fn json(body: String) -> Response {
        let mut r = Response::new(200, "OK", "application/json; charset=utf-8", body.into_bytes());
        r.headers.push(("Cache-Control", "no-store".to_string()));
        r
    }

    fn error(status: u16, reason: &'static str, message: &str) -> Response {
        let mut body = String::from("{\"error\":");
        json_str(&mut body, message);
        body.push('}');
        let mut r = Response::new(status, reason, "application/json; charset=utf-8", body.into_bytes());
        r.headers.push(("Cache-Control", "no-store".to_string()));
        r
    }

    fn asset(content_type: &str, body: &str) -> Response {
        let mut r = Response::new(200, "OK", content_type, body.as_bytes().to_vec());
        r.headers.push(("Cache-Control", "no-cache".to_string()));
        if content_type.starts_with("text/html") {
            r.headers.push((
                "Content-Security-Policy",
                "default-src 'self'; img-src 'self' data:; style-src 'self'; frame-ancestors 'none'".to_string(),
            ));
        }
        r
    }
}

// ---------- JSON ----------

fn json_str(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

fn json_opt(out: &mut String, text: Option<&str>) {
    match text {
        Some(t) => json_str(out, t),
        None => out.push_str("null"),
    }
}

// ---------- the guide, loaded and kept ----------

struct Data {
    guide: Guide,
    /// Channels (positions in guide.channels) in the order the user saved in the terminal UI, then the rest.
    order: Vec<usize>,
    /// Every picture address in the guide: what `/img` may fetch.
    images: HashMap<String, Kind>,
    modified: i64,
    size: u64,
}

struct Loaded {
    modified: Option<SystemTime>,
    data: Arc<Data>,
}

fn build_order(guide: &Guide, saved: &[String]) -> Vec<usize> {
    let mut order = Vec::with_capacity(guide.channels.len());
    let mut used = vec![false; guide.channels.len()];
    for id in saved {
        if let Some(i) = guide.channels.iter().position(|c| &c.id == id) {
            if !used[i] {
                used[i] = true;
                order.push(i);
            }
        }
    }
    for (i, taken) in used.iter().enumerate() {
        if !taken {
            order.push(i);
        }
    }
    order
}

pub struct Web {
    ui: bool,
    user: String,
    password: String,
    output: PathBuf,
    cache_dir: PathBuf,
    cache_pictures: bool,
    favorites_path: PathBuf,
    order_path: PathBuf,
    /// Where the notification list (`rxmltv.notifications`) and what was announced (`rxmltv.notified`) are.
    data_dir: PathBuf,
    /// A folder with the web app of the GUI (rxmltv-gui built for the web): served at `/` instead of the built-in page.
    web_dir: Option<PathBuf>,
    public_file: bool,
    /// The settings file: the settings, the update and the upload work on it.
    config_path: PathBuf,
    serve_bind: String,
    serve_port: u16,
    update_job: SharedJob,
    upload_job: SharedJob,
    notify_minutes: u32,
    notify_repeat: Repeat,
    notify_scope: Scope,
    lang: &'static str,
    loaded: Mutex<Option<Loaded>>,
}

impl Web {
    /// `config_path`: the settings file; the favorites and the channel order are beside it.
    pub fn new(o: &Options, config_path: &Path) -> Arc<Web> {
        Web::new_in(o, config_path, crate::config::app_dir())
    }

    /// Like `new`, with the folder of the notification files given (tests use their own).
    pub fn new_in(o: &Options, config_path: &Path, data_dir: PathBuf) -> Arc<Web> {
        let web_dir = if o.web_dir.trim().is_empty() {
            [data_dir.join("web"), PathBuf::from("/usr/share/rxmltv/web")].into_iter().find(|d| d.join("index.html").is_file())
        } else {
            Some(crate::util::expand_home(o.web_dir.trim()))
        };
        let password = if o.web_password.is_empty() {
            std::env::var("RXMLTV_WEB_PASSWORD").unwrap_or_default()
        } else {
            o.web_password.clone()
        };
        Arc::new(Web {
            ui: o.web_ui,
            user: o.web_user.clone(),
            password,
            output: std::path::absolute(&o.output).unwrap_or_else(|_| PathBuf::from(&o.output)),
            cache_dir: crate::util::expand_home(&o.cache_dir),
            cache_pictures: o.cache_pictures,
            favorites_path: config_path.with_extension("favorites"),
            order_path: config_path.with_extension("order"),
            data_dir,
            web_dir,
            public_file: o.public_file,
            config_path: config_path.to_path_buf(),
            serve_bind: o.serve_bind.clone(),
            serve_port: o.serve_port,
            update_job: Arc::default(),
            upload_job: Arc::default(),
            notify_minutes: o.notify_minutes,
            notify_repeat: o.notify_repeat,
            notify_scope: o.notify_scope,
            lang: crate::i18n::get().code(),
            loaded: Mutex::new(None),
        })
    }

    /// Is the XMLTV file served without the login?
    pub fn public_file(&self) -> bool {
        self.public_file
    }

    pub fn ui_enabled(&self) -> bool {
        self.ui
    }

    pub fn auth_required(&self) -> bool {
        !self.password.is_empty()
    }

    /// Does the `Authorization` header carry the right user name and password?
    pub fn authorized(&self, header: Option<&str>) -> bool {
        if !self.auth_required() {
            return true;
        }
        let Some(encoded) = header.and_then(|h| h.strip_prefix("Basic ").or_else(|| h.strip_prefix("basic "))) else {
            return false;
        };
        let Some(decoded) = base64_decode(encoded.trim()) else { return false };
        let Ok(text) = String::from_utf8(decoded) else { return false };
        let Some((user, password)) = text.split_once(':') else { return false };
        // both are compared in full, whatever the first one gives
        let user_ok = same(user.as_bytes(), self.user.as_bytes());
        let password_ok = same(password.as_bytes(), self.password.as_bytes());
        user_ok & password_ok
    }

    async fn data(&self) -> Result<Arc<Data>, String> {
        let meta = tokio::fs::metadata(&self.output).await.map_err(|_| "The guide has not been generated yet".to_string())?;
        let modified = meta.modified().ok();
        let mut loaded = self.loaded.lock().await;
        if let Some(l) = loaded.as_ref() {
            if l.modified == modified {
                return Ok(l.data.clone());
            }
        }

        let path = self.output.clone();
        let order_path = self.order_path.clone();
        let size = meta.len();
        let secs = modified.and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0);
        let data = tokio::task::spawn_blocking(move || -> Result<Data, String> {
            let guide = guide::load(&path)?;
            let order = build_order(&guide, &read_lines(&order_path));
            let mut images = HashMap::new();
            for channel in &guide.channels {
                if let Some(url) = &channel.logo {
                    images.insert(url.clone(), Kind::Logo);
                }
                for programme in &channel.programmes {
                    if let Some(url) = &programme.picture {
                        images.entry(url.clone()).or_insert(Kind::Picture);
                    }
                }
            }
            Ok(Data { guide, order, images, modified: secs, size })
        })
        .await
        .map_err(|e| e.to_string())??;

        let data = Arc::new(data);
        *loaded = Some(Loaded { modified, data: data.clone() });
        Ok(data)
    }

    fn rules(&self) -> Rules {
        Rules::load(self.data_dir.join("rxmltv.notifications"))
    }

    fn fired(&self) -> Fired {
        Fired::load(self.data_dir.join("rxmltv.notified"))
    }

    fn favorites(&self) -> Favorites {
        Favorites::load(self.favorites_path.clone())
    }

    /// Answers the requests that belong to the web UI; None: not ours (the file, or an error).
    pub async fn handle(&self, request: &Request, body: &[u8]) -> Option<Response> {
        if !self.ui {
            return None;
        }
        let get = request.method == "GET" || request.method == "HEAD";
        let path = request.path.as_str();
        if get {
            if let Some(dir) = &self.web_dir {
                if let Some(file) = static_file(dir, path).await {
                    return Some(file);
                }
            }
        }
        if request.method == "POST" {
            if let Some(refused) = self.check_post(request) {
                return Some(refused);
            }
        }
        match (get, path) {
            (true, "/classic" | "/classic/") => Some(Response::asset("text/html; charset=utf-8", INDEX_HTML)),
            (true, "/" | "/index.html") => Some(Response::asset("text/html; charset=utf-8", INDEX_HTML)),
            (true, "/app.js") => Some(Response::asset("text/javascript; charset=utf-8", APP_JS)),
            (true, "/style.css") => Some(Response::asset("text/css; charset=utf-8", STYLE_CSS)),
            (true, "/sw.js") => {
                let mut r = Response::asset("text/javascript; charset=utf-8", SERVICE_WORKER);
                r.headers.push(("Service-Worker-Allowed", "/".to_string()));
                Some(r)
            }
            (true, "/img") => Some(self.image(request).await),
            (true, "/api/settings") => Some(self.settings_get()),
            (true, "/api/update/status") => Some(self.update_status()),
            (true, "/api/upload/status") => Some(self.upload_status()),
            (true, "/api/share") => Some(self.share_info().await),
            (true, p) if p.starts_with("/api/") => Some(self.api(request).await),
            (false, "/api/favorite") if request.method == "POST" => Some(self.toggle_favorite(body)),
            (false, p) if request.method == "POST" && p.starts_with("/api/notification/") => Some(self.notification_post(p, body).await),
            (false, p) if request.method == "POST" && p.starts_with("/api/") && p != "/api/favorite" => Some(self.admin_post(p, body).await),
            _ => None,
        }
    }

    // ---------- the API ----------

    async fn api(&self, request: &Request) -> Response {
        let query = parse_query(&request.query);
        if request.path == "/api/info" {
            // the page starts from this, with or without a guide (the settings and the update must stay reachable)
            let data = self.data().await.ok();
            return Response::json(self.info(data.as_deref(), Utc::now().timestamp()));
        }
        let data = match self.data().await {
            Ok(data) => data,
            Err(e) => return Response::error(503, "Service Unavailable", &e),
        };
        let guide = &data.guide;
        let now = Utc::now().timestamp();

        match request.path.as_str() {
            "/api/channels" => {
                let mut out = String::from("{\"c\":[");
                for (n, &i) in data.order.iter().enumerate() {
                    let c = &guide.channels[i];
                    if n > 0 {
                        out.push(',');
                    }
                    out.push_str(&format!("[{i},"));
                    json_str(&mut out, &c.id);
                    out.push(',');
                    json_str(&mut out, &c.name);
                    out.push(',');
                    json_str(&mut out, &c.country);
                    out.push(',');
                    json_opt(&mut out, c.logo.as_deref().map(image_path).as_deref());
                    out.push(']');
                }
                out.push_str("]}");
                Response::json(out)
            }
            "/api/day" => {
                let Some(channel) = param(&query, "ch").and_then(|v| v.parse::<usize>().ok()).and_then(|i| guide.channels.get(i)) else {
                    return Response::error(404, "Not Found", "No such channel");
                };
                let Some(day) = param(&query, "date").and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()) else {
                    return Response::error(400, "Bad Request", "Bad date");
                };
                let favorites = self.favorites();
                let ui = self.options().ui;
                let prime = if ui.highlight_primetime { prime_ts(day, ui.primetime) } else { None };
                let ch = param(&query, "ch").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
                let rules = self.rules();
                let bells = if rules.is_empty() { Default::default() } else { notify::marked_airings(&rules, guide) };
                let mut out = String::from("{\"p\":[");
                for (n, p) in channel.on(day).into_iter().enumerate() {
                    if n > 0 {
                        out.push(',');
                    }
                    out.push('{');
                    programme_core(&mut out, channel, p);
                    let programme = &channel.programmes[p];
                    out.push_str(",\"st\":");
                    json_opt(&mut out, programme.sub_title.as_deref());
                    out.push_str(",\"gc\":");
                    json_list(&mut out, &ui.genre_colors_for(&programme.genres).iter().map(|c| c.to_string()).collect::<Vec<_>>());
                    let on_at_prime = prime.is_some_and(|ts| programme.start.timestamp() <= ts && ts < end_ts(channel, p));
                    out.push_str(&format!(",\"pt\":{}", u8::from(on_at_prime)));
                    out.push_str(",\"g\":");
                    json_str(&mut out, &programme.categories.join(", "));
                    out.push_str(",\"q\":");
                    json_opt(&mut out, programme.quality.as_deref());
                    out.push_str(&format!(
                        ",\"n\":{},\"r\":{},\"f\":{},\"b\":{}}}",
                        u8::from(programme.premiere),
                        u8::from(programme.rerun),
                        u8::from(favorites.contains(&programme.title)),
                        u8::from(bells.contains(&(ch, programme.start.timestamp())))
                    ));
                }
                out.push_str("]}");
                Response::json(out)
            }
            "/api/programme" => {
                let ch = param(&query, "ch").and_then(|v| v.parse::<usize>().ok());
                let p = param(&query, "p").and_then(|v| v.parse::<usize>().ok());
                let (Some(ch), Some(p)) = (ch, p) else { return Response::error(400, "Bad Request", "Bad request") };
                let Some(channel) = guide.channels.get(ch) else { return Response::error(404, "Not Found", "No such channel") };
                let Some(programme) = channel.programmes.get(p) else { return Response::error(404, "Not Found", "No such programme") };

                let mut out = String::from("{");
                programme_core(&mut out, channel, p);
                out.push_str(",\"cn\":");
                json_str(&mut out, &channel.name);
                out.push_str(",\"cl\":");
                json_opt(&mut out, channel.logo.as_deref().map(image_path).as_deref());
                out.push_str(",\"st\":");
                json_opt(&mut out, programme.sub_title.as_deref());
                out.push_str(",\"desc\":");
                json_opt(&mut out, programme.description.as_deref());
                out.push_str(",\"cats\":[");
                out.push_str(&programme.categories.iter().map(|c| quoted(c)).collect::<Vec<_>>().join(","));
                out.push_str("],\"credits\":[");
                out.push_str(
                    &programme.credits.iter().map(|(kind, name)| format!("[{},{}]", quoted(kind), quoted(name))).collect::<Vec<_>>().join(","),
                );
                out.push(']');
                for (key, value) in [
                    ("year", &programme.year),
                    ("length", &programme.length),
                    ("country", &programme.country),
                    ("episode", &programme.episode),
                    ("rating", &programme.rating),
                    ("quality", &programme.quality),
                ] {
                    out.push_str(&format!(",\"{key}\":"));
                    json_opt(&mut out, value.as_deref());
                }
                out.push_str(",\"picture\":");
                json_opt(&mut out, programme.picture.as_deref().map(image_path).as_deref());
                // the notifications that cover this airing, and the next airing of the title on this channel
                let key = title_key(&programme.title);
                let start = programme.start.timestamp();
                let covering = self.rules().covering(&key, &channel.id, start);
                let next = guide
                    .airings(&key)
                    .iter()
                    .filter(|&&(c, _)| c == ch)
                    .map(|&(_, q)| q)
                    .find(|&q| channel.programmes[q].start.timestamp() > start);
                out.push_str(&format!(
                    ",\"n\":{},\"r\":{},\"f\":{},\"rules\":[{}],\"next\":{}}}",
                    u8::from(programme.premiere),
                    u8::from(programme.rerun),
                    u8::from(self.favorites().contains(&programme.title)),
                    covering.iter().map(|id| id.to_string()).collect::<Vec<_>>().join(","),
                    next.map(|q| q.to_string()).unwrap_or_else(|| "null".to_string())
                ));
                Response::json(out)
            }
            "/api/notifications" => Response::json(self.notifications_json(guide, now)),
            "/api/notifications/due" => Response::json(self.due_json(guide, now)),
            "/api/now" => {
                let mut out = String::from("{\"n\":[");
                let mut first = true;
                for i in param(&query, "ch").unwrap_or("").split(',').filter_map(|v| v.parse::<usize>().ok()).take(300) {
                    let Some(channel) = guide.channels.get(i) else { continue };
                    let at = channel.programmes.partition_point(|p| p.start.timestamp() <= now);
                    let current = at.checked_sub(1).filter(|&p| end_ts(channel, p) > now);
                    let next = at; // the first programme that starts after now
                    if !first {
                        out.push(',');
                    }
                    first = false;
                    out.push_str(&format!("{{\"ch\":{i},\"cn\":"));
                    json_str(&mut out, &channel.name);
                    out.push_str(",\"l\":");
                    json_opt(&mut out, channel.logo.as_deref().map(image_path).as_deref());
                    out.push_str(",\"now\":");
                    match current {
                        Some(p) => {
                            out.push('{');
                            programme_core(&mut out, channel, p);
                            out.push('}');
                        }
                        None => out.push_str("null"),
                    }
                    out.push_str(",\"next\":");
                    if next < channel.programmes.len() {
                        out.push('{');
                        programme_core(&mut out, channel, next);
                        out.push('}');
                    } else {
                        out.push_str("null");
                    }
                    out.push('}');
                }
                out.push_str("]}");
                Response::json(out)
            }
            "/api/search" => {
                let hits = guide.search(param(&query, "q").unwrap_or(""), 80);
                let mut out = String::from("{\"r\":[");
                for (n, (c, p)) in hits.into_iter().enumerate() {
                    if n > 0 {
                        out.push(',');
                    }
                    airing_json(&mut out, guide, c, p);
                }
                out.push_str("]}");
                Response::json(out)
            }
            "/api/favorites" => {
                let favorites = self.favorites();
                let mut out = String::from("{\"f\":[");
                for (n, title) in favorites.titles().iter().enumerate() {
                    if n > 0 {
                        out.push(',');
                    }
                    out.push_str("{\"t\":");
                    json_str(&mut out, title);
                    out.push_str(",\"a\":[");
                    let upcoming = guide
                        .airings(&title_key(title))
                        .iter()
                        .filter(|&&(c, p)| end_ts(&guide.channels[c], p) > now)
                        .take(6);
                    for (k, &(c, p)) in upcoming.enumerate() {
                        if k > 0 {
                            out.push(',');
                        }
                        airing_json(&mut out, guide, c, p);
                    }
                    out.push_str("]}");
                }
                out.push_str("]}");
                Response::json(out)
            }
            _ => Response::error(404, "Not Found", "Not found"),
        }
    }

    /// What the page needs to start: the language, the login state, the display settings and, when there is a guide, what it holds.
    fn info(&self, data: Option<&Data>, now: i64) -> String {
        let today = Utc::now().with_timezone(&chrono_tz::Europe::Prague).date_naive();
        let o = self.options();
        let ui = &o.ui;
        let mut out = String::from("{\"lang\":");
        json_str(&mut out, self.lang);
        out.push_str(&format!(",\"readonly\":{},\"auth\":{},\"guide\":{}", !self.auth_required(), self.auth_required(), data.is_some()));
        out.push_str(&format!(
            ",\"notify\":{{\"minutes\":{},\"repeat\":\"{}\",\"scope\":\"{}\"}}",
            self.notify_minutes,
            self.notify_repeat.code(),
            self.notify_scope.code()
        ));
        out.push_str(&format!(
            ",\"ui\":{{\"layout\":\"{}\",\"grid\":{},\"country\":{},\"quality\":{},\"new\":{},\"rerun\":{},\"prime\":\"{}\",\"highlight\":{},\"favorite\":",
            ui.layout(),
            ui.grid_layout,
            ui.show_country,
            ui.show_quality,
            ui.show_new,
            ui.show_rerun,
            config::format_clock(ui.primetime),
            ui.highlight_primetime
        ));
        json_str(&mut out, &ui.favorite_color);
        out.push_str(",\"notifyColor\":");
        json_str(&mut out, &ui.notify_color);
        out.push('}');
        out.push_str(",\"file\":");
        json_str(&mut out, &self.output.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
        let (size, modified, channels, programmes) =
            data.map(|d| (d.size, d.modified, d.guide.channels.len(), d.guide.programme_count)).unwrap_or_default();
        out.push_str(&format!(
            ",\"size\":{size},\"updated\":{modified},\"now\":{now},\"channels\":{channels},\"programmes\":{programmes},\"today\":\"{}\",\"days\":[",
            today.format("%Y-%m-%d")
        ));
        if let Some(data) = data {
            out.push_str(&data.guide.dates.iter().map(|d| format!("\"{}\"", d.format("%Y-%m-%d"))).collect::<Vec<_>>().join(","));
        }
        out.push_str("]}");
        out
    }

    /// The notification list, each with its state and its next airing.
    fn notifications_json(&self, guide: &Guide, now: i64) -> String {
        let (rules, fired) = (self.rules(), self.fired());
        let mut out = String::from("{\"n\":[");
        for (n, rule) in rules.rules().iter().enumerate() {
            if n > 0 {
                out.push(',');
            }
            let next = guide.airings(&rule.key).iter().copied().find(|&(c, p)| {
                let channel = &guide.channels[c];
                let start = channel.programmes[p].start.timestamp();
                rule.covers(&channel.id, start) && start >= now - 60
            });
            let announced = !fired.for_rule(rule.id).is_empty();
            let state = match rule.repeat {
                Repeat::Once if announced => {
                    if rule.from < now { "done" } else { "announced" }
                }
                Repeat::Once if rule.from < now - 60 => "missed",
                _ if next.is_some() => "waiting",
                _ => "none",
            };
            out.push_str(&format!("{{\"id\":{},\"t\":", rule.id));
            json_str(&mut out, &rule.title);
            out.push_str(&format!(
                ",\"repeat\":\"{}\",\"scope\":\"{}\",\"minutes\":{},\"from\":{},\"state\":\"{state}\",\"cn\":",
                rule.repeat.code(),
                rule.scope.code(),
                rule.minutes.map(|m| m.to_string()).unwrap_or_else(|| "null".to_string()),
                rule.from
            ));
            json_str(&mut out, &rule.channel_name);
            out.push_str(",\"next\":");
            match next {
                Some((c, p)) => airing_json(&mut out, guide, c, p),
                None => out.push_str("null"),
            }
            out.push('}');
        }
        out.push_str("]}");
        out
    }

    /// What is due for a notification now: the same check the terminal UI and the service make. The browser keeps
    /// track of what it has shown, so this does not claim anything.
    fn due_json(&self, guide: &Guide, now: i64) -> String {
        let rules = self.rules();
        let mut out = String::from("{\"d\":[");
        if !rules.is_empty() {
            let due = notify::due(&rules, &self.fired(), guide, now, self.notify_minutes);
            let mut first = true;
            for d in &due {
                let Some(c) = guide.channels.iter().position(|channel| channel.id == d.channel_id) else { continue };
                let channel = &guide.channels[c];
                let p = channel.programmes.partition_point(|p| p.start.timestamp() < d.start);
                if channel.programmes.get(p).map(|x| x.start.timestamp()) != Some(d.start) {
                    continue;
                }
                if !first {
                    out.push(',');
                }
                first = false;
                out.push_str("{\"key\":");
                json_str(&mut out, &d.key());
                out.push_str(&format!(",\"left\":{},", d.minutes_left));
                airing_fields(&mut out, guide, c, p);
                out.push('}');
            }
        }
        out.push_str("]}");
        out
    }

    /// `POST /api/notification/create|delete|update|rearm` with a form body (only with a password).
    async fn notification_post(&self, path: &str, body: &[u8]) -> Response {
        if !self.auth_required() {
            return Response::error(403, "Forbidden", "Set a web password to change notifications");
        }
        let form = parse_query(&String::from_utf8_lossy(body));
        let number = |name: &str| param(&form, name).and_then(|v| v.trim().parse::<i64>().ok());
        let rules = &mut self.rules();
        let ok = || Response::json("{\"ok\":true}".to_string());
        let failed = |e: String| Response::error(500, "Internal Server Error", &e);

        match path {
            "/api/notification/create" => {
                let data = match self.data().await {
                    Ok(data) => data,
                    Err(e) => return Response::error(503, "Service Unavailable", &e),
                };
                let (Some(ch), Some(p)) = (number("ch"), number("p")) else { return Response::error(400, "Bad Request", "Bad request") };
                let Some(channel) = usize::try_from(ch).ok().and_then(|c| data.guide.channels.get(c)) else {
                    return Response::error(404, "Not Found", "No such channel");
                };
                let Some(programme) = usize::try_from(p).ok().and_then(|p| channel.programmes.get(p)) else {
                    return Response::error(404, "Not Found", "No such programme");
                };
                let repeat = param(&form, "repeat").and_then(Repeat::parse).unwrap_or(Repeat::Once);
                let scope = param(&form, "scope").and_then(Scope::parse).unwrap_or(Scope::ThisChannel);
                let from = number("from").unwrap_or_else(|| programme.start.timestamp());
                let minutes = number("minutes").filter(|m| (1..=1440).contains(m)).map(|m| m as u32);
                match rules.add(&programme.title, repeat, scope, &channel.id, &channel.name, minutes, from) {
                    Ok(id) => Response::json(format!("{{\"ok\":true,\"id\":{id}}}")),
                    Err(e) => failed(e),
                }
            }
            "/api/notification/delete" => {
                let Some(id) = number("id").and_then(|i| u64::try_from(i).ok()) else { return Response::error(400, "Bad Request", "Bad request") };
                match rules.remove(id) {
                    Ok(()) => {
                        let _ = self.fired().clear_rule(id);
                        ok()
                    }
                    Err(e) => failed(e),
                }
            }
            "/api/notification/update" => {
                let Some(id) = number("id").and_then(|i| u64::try_from(i).ok()) else { return Response::error(400, "Bad Request", "Bad request") };
                // minutes: empty means the default; scope: only meaningful for "every time"
                let minutes = param(&form, "minutes").map(|m| m.trim().parse::<u32>().ok().filter(|m| (1..=1440).contains(m)));
                let scope = param(&form, "scope").and_then(Scope::parse);
                let changed = rules.update(id, |rule: &mut Rule| {
                    if let Some(minutes) = minutes {
                        rule.minutes = minutes;
                    }
                    if let (Some(scope), Repeat::Always) = (scope, rule.repeat) {
                        rule.scope = scope;
                    }
                });
                match changed {
                    Ok(()) => ok(),
                    Err(e) => failed(e),
                }
            }
            "/api/notification/rearm" => {
                let Some(id) = number("id").and_then(|i| u64::try_from(i).ok()) else { return Response::error(400, "Bad Request", "Bad request") };
                match self.fired().clear_rule(id) {
                    Ok(()) => ok(),
                    Err(e) => failed(e),
                }
            }
            _ => Response::error(404, "Not Found", "Not found"),
        }
    }

    /// `POST /api/favorite` with `title=...`: adds or removes a favorite (only with a password).
    fn toggle_favorite(&self, body: &[u8]) -> Response {
        if !self.auth_required() {
            return Response::error(403, "Forbidden", "Set a web password to change favorites");
        }
        let form = parse_query(&String::from_utf8_lossy(body));
        let Some(title) = param(&form, "title").map(str::trim).filter(|t| !t.is_empty() && t.len() < 300) else {
            return Response::error(400, "Bad Request", "Bad request");
        };
        match self.favorites().toggle(title) {
            Ok(now) => Response::json(format!("{{\"favorite\":{now}}}")),
            Err(e) => Response::error(500, "Internal Server Error", &e),
        }
    }

    /// `GET /img?u=<address>`: a logo or a programme picture from the guide, fetched (and cached) by the server.
    async fn image(&self, request: &Request) -> Response {
        let query = parse_query(&request.query);
        let Some(url) = param(&query, "u").map(str::to_string) else { return Response::error(400, "Bad Request", "Bad request") };
        let data = match self.data().await {
            Ok(data) => data,
            Err(e) => return Response::error(503, "Service Unavailable", &e),
        };
        let Some(&kind) = data.images.get(&url) else { return Response::error(404, "Not Found", "Unknown picture") };

        let cache_dir = self.cache_dir.clone();
        let keep = kind == Kind::Logo || self.cache_pictures;
        let fetched = tokio::task::spawn_blocking(move || imagecache::download(&imagecache::folder(&cache_dir, kind), &url, keep)).await;
        match fetched {
            Ok(Ok(bytes)) => {
                let mut r = Response::new(200, "OK", sniff(&bytes), bytes);
                r.headers.push(("Cache-Control", "private, max-age=86400".to_string()));
                // an SVG shown on its own must not run anything
                r.headers.push(("Content-Security-Policy", "default-src 'none'; style-src 'unsafe-inline'; sandbox".to_string()));
                r
            }
            _ => Response::error(502, "Bad Gateway", "The picture could not be fetched"),
        }
    }
}

// ---------- settings, update, upload and the other things the terminal UI does (all need the password) ----------

/// An update or an upload that was started from the web UI.
#[derive(Default)]
struct Job {
    running: bool,
    code: Option<i32>,
    error: Option<String>,
    started: i64,
    finished: i64,
    percent: Option<f64>,
    log: Vec<String>,
    cancel: Option<tokio::sync::oneshot::Sender<()>>,
}

type SharedJob = Arc<std::sync::Mutex<Job>>;

fn locked(job: &SharedJob) -> std::sync::MutexGuard<'_, Job> {
    job.lock().unwrap_or_else(|e| e.into_inner())
}

fn json_list(out: &mut String, items: &[String]) {
    out.push('[');
    for (n, item) in items.iter().enumerate() {
        if n > 0 {
            out.push(',');
        }
        json_str(out, item);
    }
    out.push(']');
}

/// Settings whose change only takes effect when the program is started again (the server itself, and what it started with).
const NEEDS_RESTART: &[&str] =
    &["public_file", "web_dir", "serve_port", "serve_bind", "web_ui", "web_user", "web_password", "tui_serve", "service_serve", "output", "cache_dir", "update_times"];

fn prime_ts(day: NaiveDate, minutes: u32) -> Option<i64> {
    use chrono::TimeZone;
    let time = day.and_hms_opt(minutes / 60, minutes % 60, 0)?;
    chrono_tz::Europe::Prague.from_local_datetime(&time).earliest().map(|d| d.timestamp())
}

impl Web {
    /// The settings as the settings file has them now (what the update and the upload use).
    fn options(&self) -> Options {
        if self.config_path.exists() {
            config::load(&self.config_path).unwrap_or_default()
        } else {
            Options::default()
        }
    }

    /// Changing settings, running an update and the like need the password: without one everybody who can reach the
    /// server could run commands on this computer.
    fn admin(&self) -> Result<(), Response> {
        if self.auth_required() {
            Ok(())
        } else {
            Err(Response::error(403, "Forbidden", "Set a web password to use this"))
        }
    }

    /// A POST must come from this page: a custom header (which another site cannot add) and, when the browser says where
    /// the request comes from, the same host.
    fn check_post(&self, request: &Request) -> Option<Response> {
        if request.header("x-rxmltv").is_none() {
            return Some(Response::error(403, "Forbidden", "Missing X-Rxmltv header"));
        }
        if let (Some(origin), Some(host)) = (request.header("origin"), request.header("host")) {
            let origin_host = origin.split_once("://").map(|(_, rest)| rest).unwrap_or(origin);
            if !origin_host.eq_ignore_ascii_case(host) {
                return Some(Response::error(403, "Forbidden", "Wrong origin"));
            }
        }
        None
    }

    fn settings_get(&self) -> Response {
        if let Err(refused) = self.admin() {
            return refused;
        }
        let o = self.options();
        let mut out = String::from("{\"file\":");
        json_str(&mut out, &self.config_path.to_string_lossy());
        out.push_str(",\"restart\":");
        json_list(&mut out, &NEEDS_RESTART.iter().map(|k| k.to_string()).collect::<Vec<_>>());
        out.push_str(",\"items\":[");
        for (n, spec) in web_settings::schema().iter().enumerate() {
            if n > 0 {
                out.push(',');
            }
            let values = config::setting_values(&o, spec.key);
            let first = values.first().cloned().unwrap_or_default();
            out.push_str(&format!("{{\"k\":\"{}\",\"g\":", spec.key));
            json_str(&mut out, spec.group);
            out.push_str(",\"label\":");
            json_str(&mut out, spec.label);
            out.push_str(",\"help\":");
            json_str(&mut out, spec.help);
            match &spec.kind {
                web_settings::Kind::Flag => out.push_str(&format!(",\"type\":\"flag\",\"v\":{}", first == "true")),
                web_settings::Kind::Number(min, max) => {
                    out.push_str(&format!(",\"type\":\"number\",\"min\":{min},\"max\":{max},\"v\":"));
                    json_str(&mut out, &first);
                }
                web_settings::Kind::Text => {
                    out.push_str(",\"type\":\"text\",\"v\":");
                    json_str(&mut out, &first);
                }
                web_settings::Kind::Secret => out.push_str(&format!(",\"type\":\"secret\",\"set\":{}", !first.is_empty())),
                web_settings::Kind::Choice(choices) => {
                    out.push_str(",\"type\":\"choice\",\"choices\":");
                    json_list(&mut out, &choices.iter().map(|c| c.to_string()).collect::<Vec<_>>());
                    out.push_str(",\"v\":");
                    json_str(&mut out, &first);
                }
                web_settings::Kind::List => {
                    out.push_str(",\"type\":\"list\",\"v\":");
                    json_list(&mut out, &values);
                }
            }
            out.push('}');
        }
        out.push_str("]}");
        Response::json(out)
    }

    /// `POST /api/settings` with `s.<key>=<value>` fields (a list: one entry per line): checks every change the way the
    /// settings file is checked, and saves them all, or none if one is wrong.
    fn settings_post(&self, body: &[u8]) -> Response {
        let schema = web_settings::schema();
        let mut changes: Vec<(String, Vec<String>)> = Vec::new();
        for (name, value) in parse_query(&String::from_utf8_lossy(body)) {
            let Some(key) = name.strip_prefix("s.") else { continue };
            let Some(spec) = schema.iter().find(|s| s.key == key) else {
                return Response::error(400, "Bad Request", "Unknown setting");
            };
            let values = match spec.kind {
                web_settings::Kind::List => value.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect(),
                _ => vec![value.trim().to_string()],
            };
            changes.push((key.to_string(), values));
        }

        let (new, errors) = config::apply_settings(&self.options(), &changes);
        if !errors.is_empty() {
            let mut out = String::from("{\"ok\":false,\"errors\":[");
            for (n, (key, message)) in errors.iter().enumerate() {
                if n > 0 {
                    out.push(',');
                }
                out.push_str(&format!("[\"{key}\","));
                json_str(&mut out, message);
                out.push(']');
            }
            out.push_str("]}");
            return Response::json(out);
        }
        match config::save(&self.config_path, &new) {
            Ok(()) => Response::json("{\"ok\":true}".to_string()),
            Err(e) => Response::error(500, "Internal Server Error", &e.to_string()),
        }
    }

    fn job_json(job: &Job, out: &mut String) {
        out.push_str(&format!(
            "\"running\":{},\"code\":{},\"started\":{},\"finished\":{},\"error\":",
            job.running,
            job.code.map(|c| c.to_string()).unwrap_or_else(|| "null".to_string()),
            job.started,
            job.finished
        ));
        json_opt(out, job.error.as_deref());
    }

    fn update_status(&self) -> Response {
        if let Err(refused) = self.admin() {
            return refused;
        }
        let snapshot = progress::snapshot();
        let mut out = String::from("{");
        Web::job_json(&locked(&self.update_job), &mut out);
        out.push_str(&format!(",\"done\":{},\"total\":{},\"current\":", snapshot.done, snapshot.total));
        json_str(&mut out, &snapshot.current);
        out.push_str(",\"log\":");
        json_list(&mut out, &progress::log_lines(300));
        out.push('}');
        Response::json(out)
    }

    fn upload_status(&self) -> Response {
        if let Err(refused) = self.admin() {
            return refused;
        }
        let job = locked(&self.upload_job);
        let mut out = String::from("{");
        Web::job_json(&job, &mut out);
        out.push_str(&format!(",\"percent\":{},\"log\":", job.percent.map(|p| format!("{p:.1}")).unwrap_or_else(|| "null".to_string())));
        json_list(&mut out, &job.log);
        out.push('}');
        Response::json(out)
    }

    fn update_start(&self) -> Response {
        let mut opts = self.options();
        opts.serve = false;
        opts.service = false;
        let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel::<()>();
        {
            let mut job = locked(&self.update_job);
            if job.running {
                return Response::error(409, "Conflict", "An update is running");
            }
            *job = Job { running: true, started: Utc::now().timestamp(), cancel: Some(cancel_tx), ..Job::default() };
        }
        progress::reset();
        stats::reset();
        let was_quiet = progress::is_quiet();
        progress::set_quiet(true); // the progress is read from here, not printed
        let (state, handle) = (self.update_job.clone(), tokio::runtime::Handle::current());
        std::thread::spawn(move || {
            let result: Result<u8, String> = handle.block_on(async move {
                tokio::select! {
                    r = crate::run_all(opts) => r.map_err(|e| e.to_string()),
                    _ = cancel_rx => Err("Cancelled.".to_string()),
                }
            });
            progress::set_quiet(was_quiet);
            let mut job = locked(&state);
            job.running = false;
            job.cancel = None;
            job.finished = Utc::now().timestamp();
            match result {
                Ok(code) => job.code = Some(i32::from(code)),
                Err(e) => job.error = Some(e),
            }
        });
        Response::json("{\"ok\":true}".to_string())
    }

    fn upload_start(&self) -> Response {
        let opts = self.options();
        let file = match std::path::absolute(&opts.output) {
            Ok(file) => file,
            Err(e) => return Response::error(400, "Bad Request", &e.to_string()),
        };
        let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel::<()>();
        {
            let mut job = locked(&self.upload_job);
            if job.running {
                return Response::error(409, "Conflict", "An upload is running");
            }
            *job = Job { running: true, started: Utc::now().timestamp(), cancel: Some(cancel_tx), ..Job::default() };
        }
        let (state, handle, settings) = (self.upload_job.clone(), tokio::runtime::Handle::current(), opts.upload.clone());
        std::thread::spawn(move || {
            let events = state.clone();
            let result: Result<(), String> = handle.block_on(async move {
                tokio::select! {
                    r = upload::upload(&settings, &file, move |event| {
                        let mut job = locked(&events);
                        match event {
                            upload::Event::Progress(percent) => job.percent = Some(percent),
                            upload::Event::Log(line) => job.log.push(line),
                        }
                    }) => r,
                    _ = cancel_rx => Err("Cancelled.".to_string()),
                }
            });
            let mut job = locked(&state);
            job.running = false;
            job.cancel = None;
            job.finished = Utc::now().timestamp();
            match result {
                Ok(()) => job.code = Some(0),
                Err(e) => job.error = Some(e),
            }
        });
        Response::json("{\"ok\":true}".to_string())
    }

    fn job_cancel(job: &SharedJob) -> Response {
        if let Some(cancel) = locked(job).cancel.take() {
            let _ = cancel.send(());
        }
        Response::json("{\"ok\":true}".to_string())
    }

    async fn share_info(&self) -> Response {
        if let Err(refused) = self.admin() {
            return refused;
        }
        let name = self.output.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let addr = format!("{}:{}", self.serve_bind, self.serve_port).parse::<std::net::SocketAddr>().ok();
        let urls = addr.map(|a| crate::serve::urls(a, &name)).unwrap_or_default();
        let ui_urls = if self.ui { addr.map(|a| crate::serve::urls(a, "")).unwrap_or_default() } else { Vec::new() };
        let mut out = String::from("{\"bind\":");
        json_str(&mut out, &self.serve_bind);
        out.push_str(&format!(",\"port\":{},\"ui\":{},\"public_file\":{},\"user\":", self.serve_port, self.ui, self.public_file));
        json_str(&mut out, &self.user);
        out.push_str(",\"file\":");
        json_str(&mut out, &name);
        out.push_str(",\"urls\":");
        json_list(&mut out, &urls);
        out.push_str(",\"ui_urls\":");
        json_list(&mut out, &ui_urls);
        out.push('}');
        Response::json(out)
    }

    /// `POST /api/channel/move` (`ch`, `dir=up|down`): moves a channel in the saved order, as K/J do in the terminal UI.
    async fn channel_move(&self, form: &[(String, String)]) -> Response {
        let data = match self.data().await {
            Ok(data) => data,
            Err(e) => return Response::error(503, "Service Unavailable", &e),
        };
        let Some(ch) = param(form, "ch").and_then(|v| v.parse::<usize>().ok()).filter(|&c| c < data.guide.channels.len()) else {
            return Response::error(400, "Bad Request", "Bad request");
        };
        let mut order = data.order.clone();
        let Some(at) = order.iter().position(|&c| c == ch) else { return Response::error(400, "Bad Request", "Bad request") };
        let to = match param(form, "dir") {
            Some("up") if at > 0 => at - 1,
            Some("down") if at + 1 < order.len() => at + 1,
            _ => return Response::json("{\"ok\":true}".to_string()),
        };
        order.swap(at, to);
        let ids: Vec<String> = order.iter().map(|&c| data.guide.channels[c].id.clone()).collect();
        if let Err(e) = crate::store::write_lines(&self.order_path, &ids) {
            return Response::error(500, "Internal Server Error", &e.to_string());
        }
        *self.loaded.lock().await = None; // read the guide and the order again
        Response::json("{\"ok\":true}".to_string())
    }

    async fn admin_post(&self, path: &str, body: &[u8]) -> Response {
        if let Err(refused) = self.admin() {
            return refused;
        }
        let form = parse_query(&String::from_utf8_lossy(body));
        match path {
            "/api/settings" => self.settings_post(body),
            "/api/update/start" => self.update_start(),
            "/api/update/cancel" => Web::job_cancel(&self.update_job),
            "/api/upload/start" => self.upload_start(),
            "/api/upload/cancel" => Web::job_cancel(&self.upload_job),
            "/api/cache/purge" => {
                let cache_dir = crate::util::expand_home(&self.options().cache_dir);
                let pictures = imagecache::purge(&cache_dir);
                match crate::fetcher::purge_cache(&cache_dir) {
                    Ok(report) => Response::json(format!(
                        "{{\"ok\":true,\"files\":{},\"bytes\":{}}}",
                        report.files + pictures.files,
                        report.bytes + pictures.bytes
                    )),
                    Err(e) => Response::error(500, "Internal Server Error", &e.to_string()),
                }
            }
            "/api/channel/move" => self.channel_move(&form).await,
            "/api/import/channels" | "/api/import/test" => {
                let test = path.ends_with("/test");
                let source = match param(&form, "line").map(crate::import::ImportSource::parse) {
                    Some(Ok(source)) => source,
                    Some(Err(e)) => return Response::error(400, "Bad Request", &e),
                    None => return Response::error(400, "Bad Request", "Bad request"),
                };
                let parsed = match crate::import::fetch(&source).await.and_then(crate::import::into_text) {
                    Ok(text) => crate::import::parse_xmltv_with(&text, &move |_, _| test),
                    Err(e) => Err(e),
                };
                match parsed {
                    Ok(imported) if test => Response::json(format!(
                        "{{\"channels\":{},\"programmes\":{}}}",
                        imported.channels.len(),
                        imported.programmes.len()
                    )),
                    Ok(imported) => {
                        let mut out = String::from("{\"c\":[");
                        for (n, c) in imported.channels.iter().enumerate() {
                            if n > 0 {
                                out.push(',');
                            }
                            out.push('[');
                            json_str(&mut out, &c.id);
                            out.push(',');
                            json_str(&mut out, &c.name);
                            out.push(']');
                        }
                        out.push_str("]}");
                        Response::json(out)
                    }
                    Err(e) => Response::error(502, "Bad Gateway", &e),
                }
            }
            _ => Response::error(404, "Not Found", "Not found"),
        }
    }
}

/// A file of the web app of the GUI. Only plain file names (the build puts everything in one folder) and `/` for the page.
async fn static_file(dir: &Path, path: &str) -> Option<Response> {
    let name = match path.trim_start_matches('/') {
        "" => "index.html",
        name => name,
    };
    let plain = !name.starts_with('.') && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'));
    if !plain {
        return None;
    }
    let body = tokio::fs::read(dir.join(name)).await.ok()?;
    let content_type = match name.rsplit_once('.').map(|(_, ext)| ext.to_ascii_lowercase()).as_deref() {
        Some("html") => "text/html; charset=utf-8",
        Some("js") | Some("mjs") => "text/javascript; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("css") => "text/css; charset=utf-8",
        Some("json") | Some("webmanifest") => "application/json",
        Some("png") => "image/png",
        Some("svg") => "image/svg+xml",
        Some("ico") => "image/x-icon",
        _ => "application/octet-stream",
    };
    let mut r = Response::new(200, "OK", content_type, body);
    r.headers.push(("Cache-Control", "no-cache".to_string()));
    if name.ends_with(".html") {
        // the page of an egui web app starts its WebAssembly from a small inline script
        r.headers.push((
            "Content-Security-Policy",
            "default-src 'self'; script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; connect-src 'self'; frame-ancestors 'none'"
                .to_string(),
        ));
    }
    Some(r)
}

/// The path that serves a picture through the server.
fn image_path(url: &str) -> String {
    format!("/img?u={}", encode_component(url))
}

fn quoted(text: &str) -> String {
    let mut out = String::new();
    json_str(&mut out, text);
    out
}

fn end_ts(channel: &GuideChannel, p: usize) -> i64 {
    channel.end(p).map(|e| e.timestamp()).unwrap_or_else(|| channel.programmes[p].start.timestamp())
}

/// `"i":3,"s":..,"z":..,"h":"20:00","e":"21:00","d":"2026-11-29","t":"Title"` (no braces).
fn programme_core(out: &mut String, channel: &GuideChannel, p: usize) {
    let programme = &channel.programmes[p];
    let end = channel.end(p);
    out.push_str(&format!(
        "\"i\":{p},\"s\":{},\"z\":{},\"h\":\"{}\",\"e\":\"{}\",\"d\":\"{}\",\"t\":",
        programme.start.timestamp(),
        end_ts(channel, p),
        programme.start.format("%H:%M"),
        end.map(|e| e.format("%H:%M").to_string()).unwrap_or_default(),
        programme.start.format("%Y-%m-%d")
    ));
    json_str(out, &programme.title);
}

/// A programme together with its channel, for the lists of search results and favorites.
fn airing_json(out: &mut String, guide: &Guide, c: usize, p: usize) {
    out.push('{');
    airing_fields(out, guide, c, p);
    out.push('}');
}

/// The fields of `airing_json`, without the braces.
fn airing_fields(out: &mut String, guide: &Guide, c: usize, p: usize) {
    let channel = &guide.channels[c];
    out.push_str(&format!("\"ch\":{c},\"cn\":"));
    json_str(out, &channel.name);
    out.push(',');
    programme_core(out, channel, p);
}

// ---------- requests ----------

pub fn parse_query(text: &str) -> Vec<(String, String)> {
    text.split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            (percent_decode(&name.replace('+', " ")), percent_decode(&value.replace('+', " ")))
        })
        .collect()
}

fn param<'a>(query: &'a [(String, String)], name: &str) -> Option<&'a str> {
    query.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
}

/// The content type of picture data, judged by its first bytes.
fn sniff(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"\x89PNG") {
        "image/png"
    } else if bytes.starts_with(&[0xff, 0xd8]) {
        "image/jpeg"
    } else if bytes.starts_with(b"GIF8") {
        "image/gif"
    } else if bytes.len() > 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "image/webp"
    } else if bytes.windows(4).take(200).any(|w| w == b"<svg") {
        "image/svg+xml"
    } else {
        "application/octet-stream"
    }
}

/// Equal, in time that does not depend on where they differ.
fn same(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    for i in 0..a.len().max(b.len()) {
        diff |= usize::from(a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0));
    }
    diff == 0
}

pub fn base64_decode(text: &str) -> Option<Vec<u8>> {
    fn value(c: u8) -> Option<u32> {
        match c {
            b'A'..=b'Z' => Some(u32::from(c - b'A')),
            b'a'..=b'z' => Some(u32::from(c - b'a') + 26),
            b'0'..=b'9' => Some(u32::from(c - b'0') + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let bytes: Vec<u8> = text.bytes().filter(|b| *b != b'=').collect();
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    for chunk in bytes.chunks(4) {
        if chunk.len() == 1 {
            return None;
        }
        let mut n = 0u32;
        for (i, &c) in chunk.iter().enumerate() {
            n |= value(c)? << (18 - 6 * i);
        }
        out.push((n >> 16) as u8);
        if chunk.len() > 2 {
            out.push((n >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(n as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<tv>
  <channel id="cz-ct1-2"><display-name>ČT1</display-name><icon src="https://example.invalid/ct1.png" /></channel>
  <channel id="cz-nova-5"><display-name>Nova</display-name></channel>
  <programme start="20991029200000 +0100" stop="20991029210000 +0100" channel="cz-ct1-2"><title>Nautilus</title><desc>Popis "s uvozovkami"</desc><category>Dokument</category><icon src="https://example.invalid/p.jpg" /></programme>
  <programme start="20991029210000 +0100" stop="20991029220000 +0100" channel="cz-ct1-2"><title>Zprávy</title></programme>
  <programme start="20991029200000 +0100" stop="20991029210000 +0100" channel="cz-nova-5"><title>Nautilus</title></programme>
</tv>"#;

    fn setup(name: &str, password: &str) -> (Arc<Web>, PathBuf) {
        let dir = std::env::temp_dir().join(format!("rxmltv-test-{}-web-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("xmltv.xml"), XML).unwrap();
        let mut o = Options::default();
        o.output = dir.join("xmltv.xml").to_string_lossy().to_string();
        o.cache_dir = dir.join("cache").to_string_lossy().to_string();
        o.web_user = "jan".to_string();
        o.web_password = password.to_string();
        (Web::new_in(&o, &dir.join("rxmltv.conf"), dir.clone()), dir)
    }

    /// A guide with one programme that starts in two minutes, and a web server on it (with a password).
    fn setup_soon(name: &str) -> (Arc<Web>, PathBuf) {
        let dir = std::env::temp_dir().join(format!("rxmltv-test-{}-web-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let start = Utc::now() + chrono::Duration::minutes(2);
        let stop = start + chrono::Duration::minutes(30);
        let xml = format!(
            r#"<tv><channel id="cz-ct1-2"><display-name>ČT1</display-name></channel>
<programme start="{} +0000" stop="{} +0000" channel="cz-ct1-2"><title>Soon</title></programme></tv>"#,
            start.format("%Y%m%d%H%M%S"),
            stop.format("%Y%m%d%H%M%S")
        );
        std::fs::write(dir.join("xmltv.xml"), xml).unwrap();
        let mut o = Options::default();
        o.output = dir.join("xmltv.xml").to_string_lossy().to_string();
        o.cache_dir = dir.join("cache").to_string_lossy().to_string();
        o.web_password = "secret".to_string();
        (Web::new_in(&o, &dir.join("rxmltv.conf"), dir.clone()), dir)
    }

    fn get(path: &str, query: &str) -> Request {
        Request { method: "GET".into(), path: path.into(), query: query.into(), headers: Vec::new() }
    }

    fn text(r: &Response) -> String {
        String::from_utf8(r.body.clone()).unwrap()
    }

    #[test]
    fn json_strings_are_escaped() {
        let mut out = String::new();
        json_str(&mut out, "a\"b\\c\nd\u{1}é");
        assert_eq!(out, "\"a\\\"b\\\\c\\nd\\u0001é\"");
    }

    #[test]
    fn queries_are_parsed() {
        let q = parse_query("ch=3&date=2026-11-29&q=hello+world%20%C4%8D");
        assert_eq!(param(&q, "ch"), Some("3"));
        assert_eq!(param(&q, "q"), Some("hello world č"));
        assert_eq!(param(&q, "missing"), None);
    }

    #[test]
    fn base64_is_decoded() {
        assert_eq!(base64_decode("amFuOnNlY3JldA==").unwrap(), b"jan:secret");
        assert_eq!(base64_decode("TWFu").unwrap(), b"Man");
        assert_eq!(base64_decode("TQ==").unwrap(), b"M");
        assert!(base64_decode("!!!!").is_none());
    }

    #[test]
    fn the_login_is_checked() {
        let (web, dir) = setup("auth", "secret");
        assert!(web.auth_required());
        assert!(web.authorized(Some("Basic amFuOnNlY3JldA=="))); // jan:secret
        assert!(!web.authorized(Some("Basic amFuOndyb25n"))); // jan:wrong
        assert!(!web.authorized(Some("Basic cm9vdDpzZWNyZXQ="))); // root:secret
        assert!(!web.authorized(Some("Bearer abc")));
        assert!(!web.authorized(None));
        assert!(same(b"abc", b"abc") && !same(b"abc", b"abd") && !same(b"abc", b"ab"));

        let (open, dir2) = setup("open", "");
        assert!(!open.auth_required());
        assert!(open.authorized(None)); // no password: no login
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(dir2);
    }

    #[tokio::test]
    async fn the_page_and_its_files_are_served() {
        let (web, dir) = setup("assets", "");
        let page = web.handle(&get("/", ""), &[]).await.unwrap();
        assert_eq!(page.status, 200);
        assert!(text(&page).contains("<meta name=\"viewport\""));
        assert!(page.headers.iter().any(|(n, v)| *n == "Content-Security-Policy" && v.contains("default-src 'self'")));
        assert!(text(&web.handle(&get("/app.js", ""), &[]).await.unwrap()).contains("/api/info"));
        assert!(text(&web.handle(&get("/style.css", ""), &[]).await.unwrap()).contains("@media"));
        assert!(web.handle(&get("/other.txt", ""), &[]).await.is_none()); // not ours
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn the_api_answers_with_the_guide() {
        let (web, dir) = setup("api", "");

        let info = text(&web.handle(&get("/api/info", ""), &[]).await.unwrap());
        assert!(info.contains("\"channels\":2") && info.contains("\"programmes\":3") && info.contains("\"readonly\":true"));
        assert!(info.contains("\"days\":[\"2099-10-29\"]"));

        let channels = text(&web.handle(&get("/api/channels", ""), &[]).await.unwrap());
        assert!(channels.contains("[0,\"cz-ct1-2\",\"ČT1\",\"CZ\",\"/img?u=https%3A%2F%2Fexample.invalid%2Fct1.png\"]"), "{channels}");
        assert!(channels.contains("[1,\"cz-nova-5\",\"Nova\",\"CZ\",null]"));

        let day = text(&web.handle(&get("/api/day", "ch=0&date=2099-10-29"), &[]).await.unwrap());
        assert!(day.contains("\"h\":\"20:00\"") && day.contains("\"t\":\"Nautilus\"") && day.contains("\"g\":\"Dokument\""), "{day}");
        assert!(day.contains("\"t\":\"Zprávy\""));
        assert_eq!(web.handle(&get("/api/day", "ch=9&date=2099-10-29"), &[]).await.unwrap().status, 404);
        assert_eq!(web.handle(&get("/api/day", "ch=0&date=nonsense"), &[]).await.unwrap().status, 400);

        let programme = text(&web.handle(&get("/api/programme", "ch=0&p=0"), &[]).await.unwrap());
        assert!(programme.contains("Popis \\\"s uvozovkami\\\"") && programme.contains("\"cn\":\"ČT1\""), "{programme}");
        assert!(programme.contains("\"picture\":\"/img?u=https%3A%2F%2Fexample.invalid%2Fp.jpg\""));

        let search = text(&web.handle(&get("/api/search", "q=nautilus"), &[]).await.unwrap());
        assert_eq!(search.matches("\"t\":\"Nautilus\"").count(), 2); // on both channels
        assert!(text(&web.handle(&get("/api/search", "q="), &[]).await.unwrap()).contains("\"r\":[]"));

        // what is on now: the guide is far in the future, so nothing is on, and the next one is the first programme
        let now = text(&web.handle(&get("/api/now", "ch=0,1,99"), &[]).await.unwrap());
        assert!(now.contains("\"now\":null") && now.contains("\"cn\":\"Nova\"") && now.contains("\"next\":{\"i\":0"), "{now}");
        assert_eq!(now.matches("\"ch\":").count(), 2); // channel 99 does not exist
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn favorites_can_only_be_changed_with_a_password() {
        let (open, dir) = setup("fav-open", "");
        let post = post("/api/favorite");
        assert_eq!(open.handle(&post, b"title=Nautilus").await.unwrap().status, 403);

        let (web, dir2) = setup("fav", "secret");
        assert_eq!(web.handle(&post, b"title=Nautilus").await.unwrap().status, 200);
        let day = text(&web.handle(&get("/api/day", "ch=0&date=2099-10-29"), &[]).await.unwrap());
        assert!(day.contains("\"t\":\"Nautilus\"") && day.contains("\"f\":1"), "{day}");
        let list = text(&web.handle(&get("/api/favorites", ""), &[]).await.unwrap());
        assert!(list.contains("\"t\":\"Nautilus\"") && list.contains("\"cn\":\"Nova\""), "{list}");
        // again: removed
        assert!(text(&web.handle(&post, b"title=Nautilus").await.unwrap()).contains("\"favorite\":false"));
        assert_eq!(web.handle(&post, b"title=").await.unwrap().status, 400);
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(dir2);
    }

    fn post(path: &str) -> Request {
        let mut r = get(path, "");
        r.method = "POST".into();
        r.headers.push(("x-rxmltv".into(), "1".into())); // what the page sends: a form of another site cannot
        r
    }

    #[tokio::test]
    async fn notifications_can_be_made_listed_and_are_due_in_time() {
        let (web, dir) = setup_soon("notify");

        // nothing yet
        assert!(text(&web.handle(&get("/api/notifications/due", ""), &[]).await.unwrap()).contains("\"d\":[]"));
        assert!(text(&web.handle(&get("/api/notifications", ""), &[]).await.unwrap()).contains("\"n\":[]"));

        // once, for the first programme of channel 0
        let made = web.handle(&post("/api/notification/create"), b"ch=0&p=0&repeat=once&scope=channel").await.unwrap();
        assert_eq!(made.status, 200, "{}", text(&made));
        assert!(text(&made).contains("\"id\":1"));

        let list = text(&web.handle(&get("/api/notifications", ""), &[]).await.unwrap());
        assert!(list.contains("\"t\":\"Soon\"") && list.contains("\"repeat\":\"once\"") && list.contains("\"state\":\"waiting\""), "{list}");
        assert!(list.contains("\"next\":{\"ch\":0"), "{list}");

        // the dot in the day list and the notification on the programme
        let info = text(&web.handle(&get("/api/info", ""), &[]).await.unwrap());
        let today = info.split("\"days\":[\"").nth(1).unwrap().split('"').next().unwrap().to_string();
        let day = text(&web.handle(&get("/api/day", &format!("ch=0&date={today}")), &[]).await.unwrap());
        assert!(day.contains("\"b\":1"), "{day}");
        let programme = text(&web.handle(&get("/api/programme", "ch=0&p=0"), &[]).await.unwrap());
        assert!(programme.contains("\"rules\":[1]") && programme.contains("\"next\":null"), "{programme}");

        // it starts in two minutes, the default lead is 5: it is due
        let due = text(&web.handle(&get("/api/notifications/due", ""), &[]).await.unwrap());
        assert!(due.contains("\"t\":\"Soon\"") && due.contains("\"left\":2") && due.contains("\"key\":\"1|cz-ct1-2|"), "{due}");

        // a shorter lead for this one: not due yet
        assert_eq!(web.handle(&post("/api/notification/update"), b"id=1&minutes=1").await.unwrap().status, 200);
        assert!(text(&web.handle(&get("/api/notifications", ""), &[]).await.unwrap()).contains("\"minutes\":1"));
        assert!(text(&web.handle(&get("/api/notifications/due", ""), &[]).await.unwrap()).contains("\"d\":[]"));
        // empty minutes: the default again
        web.handle(&post("/api/notification/update"), b"id=1&minutes=").await.unwrap();
        assert!(text(&web.handle(&get("/api/notifications/due", ""), &[]).await.unwrap()).contains("\"left\":2"));

        // re-arming and deleting
        assert_eq!(web.handle(&post("/api/notification/rearm"), b"id=1").await.unwrap().status, 200);
        assert_eq!(web.handle(&post("/api/notification/delete"), b"id=1").await.unwrap().status, 200);
        assert!(text(&web.handle(&get("/api/notifications", ""), &[]).await.unwrap()).contains("\"n\":[]"));

        // bad requests
        assert_eq!(web.handle(&post("/api/notification/create"), b"ch=9&p=0").await.unwrap().status, 404);
        assert_eq!(web.handle(&post("/api/notification/create"), b"ch=x").await.unwrap().status, 400);
        assert_eq!(web.handle(&post("/api/notification/nothing"), b"").await.unwrap().status, 404);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn notifications_can_only_be_changed_with_a_password_but_are_always_shown() {
        let (open, dir) = setup("notify-open", "");
        assert_eq!(open.handle(&post("/api/notification/create"), b"ch=0&p=0").await.unwrap().status, 403);
        assert_eq!(open.handle(&post("/api/notification/delete"), b"id=1").await.unwrap().status, 403);
        // reading is fine
        assert_eq!(open.handle(&get("/api/notifications/due", ""), &[]).await.unwrap().status, 200);
        // the service worker is served too
        let sw = open.handle(&get("/sw.js", ""), &[]).await.unwrap();
        assert!(text(&sw).contains("notificationclick") && sw.headers.iter().any(|(n, _)| *n == "Service-Worker-Allowed"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn the_settings_can_be_read_and_saved_with_a_password() {
        let (open, dir) = setup("settings-open", "");
        assert_eq!(open.handle(&get("/api/settings", ""), &[]).await.unwrap().status, 403);
        assert_eq!(open.handle(&post("/api/settings"), b"s.days=3").await.unwrap().status, 403);

        let (web, dir2) = setup("settings", "secret");
        let shown = web.handle(&get("/api/settings", ""), &[]).await.unwrap();
        let shown = text(&shown);
        assert!(shown.contains("\"k\":\"days\"") && shown.contains("\"type\":\"flag\"") && shown.contains("\"type\":\"list\""), "{shown}");
        assert!(shown.contains("\"k\":\"web_password\",") && shown.contains("\"set\":false"), "a secret is never sent");
        assert!(shown.contains("\"restart\":[") && shown.contains("\"help\":\""));

        // two good changes are saved to the settings file
        let saved = web
            .handle(&post("/api/settings"), b"s.days=11&s.import=https%3A%2F%2Fexample.com%2Fa.xml%0A%2Fsrv%2Fb.xml&s.use_server=false")
            .await
            .unwrap();
        assert!(text(&saved).contains("\"ok\":true"), "{}", text(&saved));
        let file = std::fs::read_to_string(dir2.join("rxmltv.conf")).unwrap();
        assert!(file.contains("days = 11") && file.contains("import = https://example.com/a.xml") && file.contains("use_server = false"), "{file}");
        let again = text(&web.handle(&get("/api/settings", ""), &[]).await.unwrap());
        assert!(again.contains("\"v\":[\"https://example.com/a.xml\",\"/srv/b.xml\"]"), "{again}");

        // a secret is set by sending it, and only then
        web.handle(&post("/api/settings"), b"s.upload_password=hunter2").await.unwrap();
        let after = text(&web.handle(&get("/api/settings", ""), &[]).await.unwrap());
        assert!(after.contains("\"k\":\"upload_password\",") && !after.contains("hunter2"));
        assert!(std::fs::read_to_string(dir2.join("rxmltv.conf")).unwrap().contains("upload_password = hunter2"));

        // one wrong value: nothing is saved, and the setting is named
        let refused = text(&web.handle(&post("/api/settings"), b"s.days=2&s.concurrency=99").await.unwrap());
        assert!(refused.contains("\"ok\":false") && refused.contains("[\"concurrency\","), "{refused}");
        assert!(std::fs::read_to_string(dir2.join("rxmltv.conf")).unwrap().contains("days = 11"));

        // an unknown setting, and a request that does not come from the page
        assert_eq!(web.handle(&post("/api/settings"), b"s.nothing=1").await.unwrap().status, 400);
        let mut foreign = post("/api/settings");
        foreign.headers.clear();
        assert_eq!(web.handle(&foreign, b"s.days=3").await.unwrap().status, 403);
        let mut other_site = post("/api/settings");
        other_site.headers.push(("origin".into(), "http://evil.example".into()));
        other_site.headers.push(("host".into(), "192.168.1.5:8080".into()));
        assert_eq!(web.handle(&other_site, b"s.days=3").await.unwrap().status, 403);
        let mut same_site = post("/api/settings");
        same_site.headers.push(("origin".into(), "http://192.168.1.5:8080".into()));
        same_site.headers.push(("host".into(), "192.168.1.5:8080".into()));
        assert_eq!(web.handle(&same_site, b"s.days=3").await.unwrap().status, 200);
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(dir2);
    }

    #[tokio::test]
    async fn the_page_starts_without_a_guide_and_the_other_tabs_report_their_state() {
        let dir = std::env::temp_dir().join(format!("rxmltv-test-{}-web-noguide", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut o = Options::default();
        o.output = dir.join("missing.xml").to_string_lossy().to_string();
        o.web_password = "secret".to_string();
        let web = Web::new_in(&o, &dir.join("rxmltv.conf"), dir.clone());

        // the guide is not there: the page can still start (to run the first update), the guide calls say so
        let info = text(&web.handle(&get("/api/info", ""), &[]).await.unwrap());
        assert!(info.contains("\"guide\":false") && info.contains("\"channels\":0") && info.contains("\"ui\":{\"layout\":\"list\",\"grid\":false"), "{info}");
        assert_eq!(web.handle(&get("/api/channels", ""), &[]).await.unwrap().status, 503);

        let update = text(&web.handle(&get("/api/update/status", ""), &[]).await.unwrap());
        assert!(update.contains("\"running\":false") && update.contains("\"log\":["), "{update}");
        let upload = text(&web.handle(&get("/api/upload/status", ""), &[]).await.unwrap());
        assert!(upload.contains("\"running\":false") && upload.contains("\"percent\":null"), "{upload}");
        let share = text(&web.handle(&get("/api/share", ""), &[]).await.unwrap());
        assert!(share.contains("\"port\":8080") && share.contains("\"file\":\"missing.xml\"") && share.contains("\"user\":\"rxmltv\""), "{share}");
        // cancelling nothing is fine
        assert_eq!(web.handle(&post("/api/update/cancel"), b"").await.unwrap().status, 200);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn a_channel_can_be_moved_in_the_saved_order() {
        let (web, dir) = setup("move", "secret");
        let first = |channels: &str| channels.split("\"c\":[[").nth(1).unwrap().split(',').next().unwrap().to_string();
        assert_eq!(first(&text(&web.handle(&get("/api/channels", ""), &[]).await.unwrap())), "0");
        assert_eq!(web.handle(&post("/api/channel/move"), b"ch=0&dir=down").await.unwrap().status, 200);
        assert_eq!(std::fs::read_to_string(dir.join("rxmltv.order")).unwrap(), "cz-nova-5\ncz-ct1-2\n");
        assert_eq!(first(&text(&web.handle(&get("/api/channels", ""), &[]).await.unwrap())), "1");
        // the edge: nothing happens
        assert_eq!(web.handle(&post("/api/channel/move"), b"ch=1&dir=up").await.unwrap().status, 200);
        assert_eq!(web.handle(&post("/api/channel/move"), b"ch=9&dir=up").await.unwrap().status, 400);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn the_day_list_carries_genre_colours_and_primetime() {
        let (web, dir) = setup("dots", "secret");
        // the default rules colour documentaries; primetime 20:00 is on at 20:00-21:00 on both channels
        let day = text(&web.handle(&get("/api/day", "ch=0&date=2099-10-29"), &[]).await.unwrap());
        assert!(day.contains("\"pt\":1") && day.contains("\"gc\":["), "{day}");
        // Zprávy (21:00) is not the primetime programme
        let zpravy = day.split("\"t\":\"Zprávy\"").nth(1).unwrap();
        assert!(zpravy.contains("\"pt\":0"), "{day}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn the_web_app_of_the_gui_is_served_from_a_folder() {
        let dir = std::env::temp_dir().join(format!("rxmltv-test-{}-web-gui", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("app")).unwrap();
        std::fs::write(dir.join("app/index.html"), "<title>gui</title>").unwrap();
        std::fs::write(dir.join("app/rxmltv-gui-1a2b_bg.wasm"), [0u8, 0x61, 0x73, 0x6d]).unwrap();
        std::fs::write(dir.join("app/rxmltv-gui-1a2b.js"), "export default 1;").unwrap();
        std::fs::write(dir.join("secret.txt"), "no").unwrap();
        let mut o = Options::default();
        o.output = dir.join("xmltv.xml").to_string_lossy().to_string();
        o.web_dir = dir.join("app").to_string_lossy().to_string();
        let web = Web::new_in(&o, &dir.join("rxmltv.conf"), dir.clone());

        // the page, the script and the WebAssembly, with the right types
        let page = web.handle(&get("/", ""), &[]).await.unwrap();
        assert!(text(&page).contains("<title>gui</title>"));
        assert!(page.headers.iter().any(|(n, v)| *n == "Content-Security-Policy" && v.contains("wasm-unsafe-eval")));
        let wasm = web.handle(&get("/rxmltv-gui-1a2b_bg.wasm", ""), &[]).await.unwrap();
        assert_eq!((wasm.content_type.as_str(), wasm.body.len()), ("application/wasm", 4));
        assert!(web.handle(&get("/rxmltv-gui-1a2b.js", ""), &[]).await.unwrap().content_type.starts_with("text/javascript"));

        // nothing outside the folder, nothing in sub folders, and the API and the built-in page stay
        for bad in ["/../secret.txt", "/..", "/.hidden", "/a/b.js", "/%2e%2e/secret.txt"] {
            let answer = web.handle(&get(bad, ""), &[]).await;
            assert!(answer.map(|r| r.status == 404 || !text(&r).contains("no")).unwrap_or(true), "{bad}");
        }
        assert!(text(&web.handle(&get("/classic", ""), &[]).await.unwrap()).contains("<title>rxmltv</title>"));
        assert_eq!(web.handle(&get("/api/info", ""), &[]).await.unwrap().status, 200);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn only_pictures_of_the_guide_can_be_asked_for() {
        let (web, dir) = setup("img", "");
        assert_eq!(web.handle(&get("/img", "u=http%3A%2F%2F192.168.1.1%2Fadmin"), &[]).await.unwrap().status, 404);
        assert_eq!(web.handle(&get("/img", ""), &[]).await.unwrap().status, 400);
        // a picture that is in the cache needs no download
        let url = "https://example.invalid/ct1.png";
        let folder = imagecache::folder(&dir.join("cache"), Kind::Logo);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(imagecache::cache_name(url)), b"\x89PNG....").unwrap();
        let r = web.handle(&get("/img", "u=https%3A%2F%2Fexample.invalid%2Fct1.png"), &[]).await.unwrap();
        assert_eq!(r.status, 200);
        assert_eq!(r.content_type, "image/png");
        assert!(r.headers.iter().any(|(n, v)| *n == "Content-Security-Policy" && v.contains("sandbox")));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn picture_types_are_recognised() {
        assert_eq!(sniff(b"\x89PNG\r\n"), "image/png");
        assert_eq!(sniff(&[0xff, 0xd8, 0xff]), "image/jpeg");
        assert_eq!(sniff(b"GIF89a"), "image/gif");
        assert_eq!(sniff(b"RIFF1234WEBPVP8 "), "image/webp");
        assert_eq!(sniff(b"<?xml version=\"1.0\"?><svg xmlns=\"x\"/>"), "image/svg+xml");
        assert_eq!(sniff(b"hello"), "application/octet-stream");
    }

    #[test]
    fn the_saved_channel_order_comes_first() {
        let guide = guide::parse(XML).unwrap();
        assert_eq!(build_order(&guide, &["cz-nova-5".to_string()]), vec![1, 0]);
        assert_eq!(build_order(&guide, &[]), vec![0, 1]);
        assert_eq!(build_order(&guide, &["nobody".to_string(), "cz-ct1-2".to_string(), "cz-ct1-2".to_string()]), vec![0, 1]);
    }
}
