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
            notify_minutes: o.notify_minutes,
            notify_repeat: o.notify_repeat,
            notify_scope: o.notify_scope,
            lang: crate::i18n::get().code(),
            loaded: Mutex::new(None),
        })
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
        match (get, path) {
            (true, "/" | "/index.html") => Some(Response::asset("text/html; charset=utf-8", INDEX_HTML)),
            (true, "/app.js") => Some(Response::asset("text/javascript; charset=utf-8", APP_JS)),
            (true, "/style.css") => Some(Response::asset("text/css; charset=utf-8", STYLE_CSS)),
            (true, "/sw.js") => {
                let mut r = Response::asset("text/javascript; charset=utf-8", SERVICE_WORKER);
                r.headers.push(("Service-Worker-Allowed", "/".to_string()));
                Some(r)
            }
            (true, "/img") => Some(self.image(request).await),
            (true, p) if p.starts_with("/api/") => Some(self.api(request).await),
            (false, "/api/favorite") if request.method == "POST" => Some(self.toggle_favorite(body)),
            (false, p) if request.method == "POST" && p.starts_with("/api/notification/") => Some(self.notification_post(p, body).await),
            _ => None,
        }
    }

    // ---------- the API ----------

    async fn api(&self, request: &Request) -> Response {
        let query = parse_query(&request.query);
        let data = match self.data().await {
            Ok(data) => data,
            Err(e) => return Response::error(503, "Service Unavailable", &e),
        };
        let guide = &data.guide;
        let now = Utc::now().timestamp();

        match request.path.as_str() {
            "/api/info" => Response::json(self.info(&data, now)),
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

    fn info(&self, data: &Data, now: i64) -> String {
        let guide = &data.guide;
        let today = Utc::now().with_timezone(&chrono_tz::Europe::Prague).date_naive();
        let mut out = String::from("{\"lang\":");
        json_str(&mut out, self.lang);
        out.push_str(&format!(",\"readonly\":{},\"auth\":{}", !self.auth_required(), self.auth_required()));
        out.push_str(&format!(
            ",\"notify\":{{\"minutes\":{},\"repeat\":\"{}\",\"scope\":\"{}\"}}",
            self.notify_minutes,
            self.notify_repeat.code(),
            self.notify_scope.code()
        ));
        out.push_str(",\"file\":");
        json_str(&mut out, &self.output.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
        out.push_str(&format!(
            ",\"size\":{},\"updated\":{},\"now\":{now},\"channels\":{},\"programmes\":{},\"today\":\"{}\",\"days\":[",
            data.size,
            data.modified,
            guide.channels.len(),
            guide.programme_count,
            today.format("%Y-%m-%d")
        ));
        out.push_str(&guide.dates.iter().map(|d| format!("\"{}\"", d.format("%Y-%m-%d"))).collect::<Vec<_>>().join(","));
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
        let mut post = get("/api/favorite", "");
        post.method = "POST".into();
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
