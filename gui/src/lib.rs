//! The rxmltv GUI: a client of the JSON API of an rxmltv server (`rxmltv --serve`, `--service`), the same one the
//! built-in web page uses. It has the tabs of the terminal UI: Now, Guide, Favorites, Notifications, Search, Settings, Update
//! and Upload. The same code is the desktop app, the web app (served by the server itself, then it needs no login of its
//! own: the browser asks for it) and the Android app.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

use eframe::egui::{self, Color32, RichText};
use serde::{Deserialize, Serialize};
use serde_json::Value;

// ---------- small helpers ----------

fn enc(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn base64(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let n = (u32::from(chunk[0]) << 16) | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8) | u32::from(*chunk.get(2).unwrap_or(&0));
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { TABLE[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[n as usize & 63] as char } else { '=' });
    }
    out
}

/// A colour by name (red, lightblue ...) or `#rrggbb`.
fn color(name: &str) -> Option<Color32> {
    if let Some(hex) = name.strip_prefix('#') {
        let value = u32::from_str_radix(hex, 16).ok().filter(|_| hex.len() == 6)?;
        return Some(Color32::from_rgb((value >> 16) as u8, (value >> 8) as u8, value as u8));
    }
    Some(match name.to_ascii_lowercase().as_str() {
        "red" => Color32::from_rgb(230, 60, 60),
        "green" => Color32::from_rgb(60, 180, 90),
        "blue" => Color32::from_rgb(70, 110, 230),
        "yellow" => Color32::from_rgb(230, 200, 50),
        "orange" => Color32::from_rgb(240, 140, 40),
        "cyan" | "lightcyan" => Color32::from_rgb(80, 200, 220),
        "magenta" | "pink" => Color32::from_rgb(220, 80, 190),
        "purple" => Color32::from_rgb(150, 90, 220),
        "lightblue" => Color32::from_rgb(120, 170, 240),
        "lightgreen" => Color32::from_rgb(130, 220, 140),
        "gray" | "grey" | "darkgray" => Color32::GRAY,
        "white" => Color32::WHITE,
        _ => return None,
    })
}

// ---------- the server ----------

enum Msg {
    Json(String, Value),
    Bytes(String, Vec<u8>),
    Failed(String, String),
}

#[derive(Clone)]
struct Api {
    base: String,
    auth: Option<String>,
    tx: Sender<Msg>,
    ctx: egui::Context,
}

impl Api {
    fn prepare(&self, mut request: ehttp::Request) -> ehttp::Request {
        if let Some(auth) = &self.auth {
            request.headers.insert("Authorization", auth.clone());
        }
        request
    }

    fn send(&self, request: ehttp::Request, tag: String, bytes: bool) {
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        ehttp::fetch(self.prepare(request), move |result| {
            let msg = match result {
                Ok(response) if response.ok && bytes => Msg::Bytes(tag, response.bytes),
                Ok(response) => {
                    let json = serde_json::from_slice::<Value>(&response.bytes).ok();
                    if response.ok {
                        Msg::Json(tag, json.unwrap_or(Value::Null))
                    } else {
                        let why = json.and_then(|j| j.get("error").and_then(Value::as_str).map(str::to_string));
                        Msg::Failed(tag, why.unwrap_or_else(|| format!("{} {}", response.status, response.status_text)))
                    }
                }
                Err(e) => Msg::Failed(tag, e),
            };
            let _ = tx.send(msg);
            ctx.request_repaint();
        });
    }

    fn get(&self, tag: &str, path: &str) {
        self.send(ehttp::Request::get(format!("{}{path}", self.base)), tag.to_string(), false);
    }

    fn bytes(&self, key: &str, path: &str) {
        self.send(ehttp::Request::get(format!("{}{path}", self.base)), key.to_string(), true);
    }

    fn post(&self, tag: &str, path: &str, fields: &[(&str, String)]) {
        let body = fields.iter().map(|(k, v)| format!("{}={}", enc(k), enc(v))).collect::<Vec<_>>().join("&");
        let mut request = ehttp::Request::post(format!("{}{path}", self.base), body.into_bytes());
        request.headers.insert("Content-Type", "application/x-www-form-urlencoded");
        request.headers.insert("X-Rxmltv", "1"); // what the server wants from a page that changes something
        self.send(request, tag.to_string(), false);
    }
}

// ---------- what the API gives ----------

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct UiInfo {
    country: bool,
    quality: bool,
    new: bool,
    rerun: bool,
    prime: String,
    highlight: bool,
    favorite: String,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct NotifyDef {
    minutes: u32,
    repeat: String,
    scope: String,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct Info {
    lang: String,
    readonly: bool,
    guide: bool,
    days: Vec<String>,
    today: String,
    now: i64,
    channels: usize,
    programmes: usize,
    ui: UiInfo,
    notify: NotifyDef,
}

type Chan = (usize, String, String, String, Option<String>); // position, id, name, country, logo

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct Prog {
    i: usize,
    s: i64,
    z: i64,
    h: String,
    e: String,
    d: String,
    t: String,
    st: Option<String>,
    g: String,
    gc: Vec<String>,
    pt: u8,
    q: Option<String>,
    n: u8,
    r: u8,
    f: u8,
    b: u8,
    ch: usize,
    cn: String,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct Details {
    t: String,
    st: Option<String>,
    s: i64,
    h: String,
    e: String,
    d: String,
    cn: String,
    desc: Option<String>,
    cats: Vec<String>,
    credits: Vec<(String, String)>,
    year: Option<String>,
    length: Option<String>,
    country: Option<String>,
    episode: Option<String>,
    rating: Option<String>,
    quality: Option<String>,
    picture: Option<String>,
    n: u8,
    r: u8,
    f: u8,
    rules: Vec<u64>,
    next: Option<usize>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct NowEntry {
    ch: usize,
    cn: String,
    l: Option<String>,
    now: Option<Prog>,
    next: Option<Prog>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct FavEntry {
    t: String,
    a: Vec<Prog>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct NoteEntry {
    id: u64,
    t: String,
    repeat: String,
    scope: String,
    minutes: Option<u32>,
    state: String,
    cn: String,
    next: Option<Prog>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct Job {
    running: bool,
    code: Option<i32>,
    error: Option<String>,
    done: usize,
    total: usize,
    current: String,
    percent: Option<f64>,
    log: Vec<String>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct SettingItem {
    k: String,
    g: String,
    label: String,
    help: String,
    #[serde(rename = "type")]
    kind: String,
    v: Value,
    min: i64,
    max: i64,
    choices: Vec<String>,
    set: bool,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct SettingsData {
    file: String,
    restart: Vec<String>,
    items: Vec<SettingItem>,
}

/// What is typed into a setting.
#[derive(Clone, PartialEq)]
enum Edit {
    Flag(bool),
    Text(String),
    Secret(String, bool), // typed, cleared
}

fn edit_of(item: &SettingItem) -> Edit {
    match item.kind.as_str() {
        "flag" => Edit::Flag(item.v.as_bool().unwrap_or(false)),
        "secret" => Edit::Secret(String::new(), false),
        "list" => Edit::Text(item.v.as_array().map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n")).unwrap_or_default()),
        _ => Edit::Text(item.v.as_str().unwrap_or_default().to_string()),
    }
}

// ---------- the app ----------

#[derive(Serialize, Deserialize, Default, Clone)]
struct Saved {
    server: String,
    user: String,
    password: String,
    stars: Vec<String>,
}

/// A picture (a logo, a poster) that was asked for.
enum ImgState {
    Asked,
    Ready(Arc<[u8]>),
    Failed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Now,
    Guide,
    Favorites,
    Notifications,
    Search,
    Settings,
    Update,
    Upload,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pane {
    Channels,
    Programmes,
    Details,
}

pub struct App {
    saved: Saved,
    api: Option<Api>,
    rx: Receiver<Msg>,
    tx: Sender<Msg>,
    status: String,
    tab: Tab,
    pane: Pane,

    info: Option<Info>,
    info_at: f64,
    channels: Vec<Chan>,
    filter: String,
    filtered: Vec<usize>,
    filter_applied: Option<String>,

    channel: Option<usize>,
    date: String,
    day: Vec<Prog>,
    day_key: Option<String>,
    programme: Option<usize>,
    details: Option<Details>,

    now: Vec<NowEntry>,
    favorites: Vec<FavEntry>,
    notes: Vec<NoteEntry>,
    search: String,
    results: Vec<Prog>,
    searched: String,

    settings: Option<SettingsData>,
    edits: HashMap<String, Edit>,
    errors: HashMap<String, String>,
    update: Job,
    upload: Job,
    last_poll: f64,
    images: HashMap<String, ImgState>,
    loaded_tabs: Vec<Tab>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        egui_extras::install_image_loaders(&cc.egui_ctx);
        let saved = cc.storage.and_then(|s| eframe::get_value::<Saved>(s, eframe::APP_KEY)).unwrap_or_default();
        let (tx, rx) = channel();
        let mut app = App {
            saved,
            api: None,
            rx,
            tx,
            status: String::new(),
            tab: Tab::Now,
            pane: Pane::Channels,
            info: None,
            info_at: 0.0,
            channels: Vec::new(),
            filter: String::new(),
            filtered: Vec::new(),
            filter_applied: None,
            channel: None,
            date: String::new(),
            day: Vec::new(),
            day_key: None,
            programme: None,
            details: None,
            now: Vec::new(),
            favorites: Vec::new(),
            notes: Vec::new(),
            search: String::new(),
            results: Vec::new(),
            searched: String::new(),
            settings: None,
            edits: HashMap::new(),
            errors: HashMap::new(),
            update: Job::default(),
            upload: Job::default(),
            last_poll: 0.0,
            images: HashMap::new(),
            loaded_tabs: Vec::new(),
        };
        // the web app is served by the server itself: the same address, and the browser does the login
        if cfg!(target_arch = "wasm32") || !app.saved.server.is_empty() {
            app.connect(&cc.egui_ctx);
        }
        app
    }

    fn connect(&mut self, ctx: &egui::Context) {
        let base = if cfg!(target_arch = "wasm32") {
            String::new()
        } else {
            let mut s = self.saved.server.trim().trim_end_matches('/').to_string();
            if !s.is_empty() && !s.contains("://") {
                s = format!("http://{s}");
            }
            s
        };
        let auth = (!cfg!(target_arch = "wasm32") && !self.saved.password.is_empty())
            .then(|| format!("Basic {}", base64(format!("{}:{}", self.saved.user, self.saved.password).as_bytes())));
        self.api = Some(Api { base, auth, tx: self.tx.clone(), ctx: ctx.clone() });
        self.info = None;
        self.channels.clear();
        self.images.clear();
        self.loaded_tabs.clear();
        self.status = "Connecting…".to_string();
        if let Some(api) = &self.api {
            api.get("info", "/api/info");
        }
    }

    fn server_now(&self, ctx: &egui::Context) -> i64 {
        self.info.as_ref().map(|i| i.now).unwrap_or(0) + (ctx.input(|i| i.time) - self.info_at) as i64
    }

    fn readonly(&self) -> bool {
        self.info.as_ref().map(|i| i.readonly).unwrap_or(true)
    }

    // ----- messages from the server -----

    fn handle(&mut self, ctx: &egui::Context, msg: Msg) {
        match msg {
            Msg::Failed(tag, error) => {
                if tag.starts_with("img:") {
                    self.images.insert(tag, ImgState::Failed);
                } else {
                    self.status = format!("{tag}: {error}");
                }
            }
            Msg::Bytes(key, bytes) => {
                self.images.insert(key, ImgState::Ready(Arc::from(bytes)));
            }
            Msg::Json(tag, value) => self.handle_json(ctx, &tag, value),
        }
    }

    fn handle_json(&mut self, ctx: &egui::Context, tag: &str, value: Value) {
        let field = |name: &str| value.get(name).cloned().unwrap_or(Value::Null);
        match tag {
            "info" => {
                if let Ok(info) = serde_json::from_value::<Info>(value.clone()) {
                    self.info_at = ctx.input(|i| i.time);
                    if self.date.is_empty() {
                        self.date = if info.days.contains(&info.today) { info.today.clone() } else { info.days.first().cloned().unwrap_or_default() };
                    }
                    let guide = info.guide;
                    self.info = Some(info);
                    self.status.clear();
                    if guide {
                        if let Some(api) = &self.api {
                            api.get("channels", "/api/channels");
                        }
                    } else {
                        self.tab = Tab::Update;
                        self.status = "There is no guide yet: run an update.".to_string();
                    }
                }
            }
            "channels" => {
                self.channels = serde_json::from_value(field("c")).unwrap_or_default();
                self.filter_applied = None;
            }
            "now" => self.now = serde_json::from_value(field("n")).unwrap_or_default(),
            "favorites" => self.favorites = serde_json::from_value(field("f")).unwrap_or_default(),
            "notifications" => self.notes = serde_json::from_value(field("n")).unwrap_or_default(),
            "search" => self.results = serde_json::from_value(field("r")).unwrap_or_default(),
            "settings" => {
                if let Ok(data) = serde_json::from_value::<SettingsData>(value.clone()) {
                    self.edits = data.items.iter().map(|i| (i.k.clone(), edit_of(i))).collect();
                    self.settings = Some(data);
                }
            }
            "saved" => {
                if value.get("ok").and_then(Value::as_bool) == Some(true) {
                    self.errors.clear();
                    self.status = "Saved.".to_string();
                    if let Some(api) = &self.api {
                        api.get("settings", "/api/settings");
                        api.get("info", "/api/info");
                    }
                } else {
                    self.errors = value
                        .get("errors")
                        .and_then(Value::as_array)
                        .map(|list| list.iter().filter_map(|e| Some((e.get(0)?.as_str()?.to_string(), e.get(1)?.as_str()?.to_string()))).collect())
                        .unwrap_or_default();
                    self.status = "Not saved: fix the marked settings.".to_string();
                }
            }
            "job:update" => self.update = serde_json::from_value(value).unwrap_or_default(),
            "job:upload" => self.upload = serde_json::from_value(value).unwrap_or_default(),
            "changed" => self.reload_programme(),
            "notes_changed" => self.reload_tab(Tab::Notifications),
            _ => {
                if let Some(kind) = tag.strip_prefix("job_post:") {
                    // a job was started or cancelled: ask how it is doing
                    if let Some(api) = &self.api {
                        api.get(&format!("job:{kind}"), &format!("/api/{kind}/status"));
                    }
                } else if let Some(key) = tag.strip_prefix("day:") {
                    if self.day_key.as_deref() == Some(key) {
                        self.day = serde_json::from_value(field("p")).unwrap_or_default();
                    }
                } else if tag.starts_with("prog:") {
                    self.details = serde_json::from_value(value).ok();
                }
            }
        }
    }

    // ----- asking the server -----

    fn request_day(&mut self) {
        let (Some(api), Some(ch)) = (&self.api, self.channel) else { return };
        let key = format!("{ch}|{}", self.date);
        if self.day_key.as_deref() != Some(&key) {
            self.day_key = Some(key.clone());
            self.day.clear();
            api.get(&format!("day:{key}"), &format!("/api/day?ch={ch}&date={}", enc(&self.date)));
        }
    }

    fn reload_programme(&mut self) {
        // after a favorite or a notification was changed: the list and the details again
        self.day_key = None;
        self.request_day();
        self.request_details();
    }

    fn request_details(&mut self) {
        if let (Some(api), Some(ch), Some(p)) = (&self.api, self.channel, self.programme) {
            api.get(&format!("prog:{ch}:{p}"), &format!("/api/programme?ch={ch}&p={p}"));
        }
    }

    fn select_programme(&mut self, ch: usize, date: &str, p: usize) {
        self.channel = Some(ch);
        self.date = date.to_string();
        self.programme = Some(p);
        self.details = None;
        self.pane = Pane::Details;
        self.tab = Tab::Guide;
        self.request_day();
        self.request_details();
    }

    /// A picture from the server, asked for the first time it is drawn.
    fn picture(&mut self, ui: &mut egui::Ui, path: &str, size: egui::Vec2) {
        let key = format!("img:{path}");
        match self.images.get(&key) {
            Some(ImgState::Ready(bytes)) => {
                ui.add(egui::Image::from_bytes(format!("bytes://{key}"), bytes.clone()).max_size(size));
            }
            Some(ImgState::Asked) | Some(ImgState::Failed) => {}
            None => {
                self.images.insert(key.clone(), ImgState::Asked);
                if let Some(api) = &self.api {
                    api.bytes(&key, path);
                }
            }
        }
    }

    fn load_tab(&mut self, tab: Tab) {
        if self.loaded_tabs.contains(&tab) {
            return;
        }
        self.loaded_tabs.push(tab);
        let Some(api) = self.api.clone() else { return };
        match tab {
            Tab::Now => {
                let indexes: Vec<String> =
                    self.channels.iter().filter(|c| self.saved.stars.contains(&c.1)).map(|c| c.0.to_string()).collect();
                if !indexes.is_empty() {
                    api.get("now", &format!("/api/now?ch={}", indexes.join(",")));
                }
            }
            Tab::Favorites => api.get("favorites", "/api/favorites"),
            Tab::Notifications => api.get("notifications", "/api/notifications"),
            Tab::Settings => api.get("settings", "/api/settings"),
            Tab::Update => api.get("job:update", "/api/update/status"),
            Tab::Upload => api.get("job:upload", "/api/upload/status"),
            Tab::Guide | Tab::Search => {}
        }
    }

    fn reload_tab(&mut self, tab: Tab) {
        self.loaded_tabs.retain(|t| *t != tab);
        self.load_tab(tab);
    }
}

// ---------- drawing ----------

fn programme_row(ui: &mut egui::Ui, p: &Prog, now: i64, ui_info: &UiInfo, selected: bool) -> bool {
    let live = p.s <= now && now < p.z;
    let mut clicked = false;
    ui.horizontal(|ui| {
        ui.label(RichText::new(&p.h).monospace().weak());
        let mut title = RichText::new(&p.t);
        if live {
            title = title.color(Color32::from_rgb(70, 190, 100)).strong();
        } else if p.pt == 1 && ui_info.highlight {
            title = title.color(Color32::from_rgb(217, 164, 0)).strong();
        } else if p.z <= now {
            title = title.weak();
        }
        clicked = ui.selectable_label(selected, title).clicked();
        if ui_info.quality {
            if let Some(q) = &p.q {
                ui.label(RichText::new(q).small().weak());
            }
        }
        if ui_info.new && p.n == 1 {
            ui.label(RichText::new("NEW").small().weak());
        }
        if ui_info.rerun && p.r == 1 {
            ui.label(RichText::new("RERUN").small().weak());
        }
        if p.f == 1 {
            ui.label(RichText::new("●").color(color(&ui_info.favorite).unwrap_or(Color32::from_rgb(240, 140, 40))));
        }
        if p.b == 1 {
            ui.label("🔔");
        }
        for dot in &p.gc {
            ui.label(RichText::new("●").color(color(dot).unwrap_or(Color32::GRAY)));
        }
    });
    clicked
}

impl App {
    fn tabs_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("rxmltv").strong());
            let mut tabs = vec![(Tab::Now, "Now"), (Tab::Guide, "Guide"), (Tab::Favorites, "Favorites"), (Tab::Notifications, "Notifications"), (Tab::Search, "Search")];
            if !self.readonly() {
                tabs.extend([(Tab::Update, "Update"), (Tab::Upload, "Upload"), (Tab::Settings, "Settings")]);
            }
            for (tab, name) in tabs {
                if ui.selectable_label(self.tab == tab, name).clicked() {
                    self.tab = tab;
                    self.reload_tab(tab);
                }
            }
        });
    }

    fn connection_ui(&mut self, ui: &mut egui::Ui) {
        ui.heading("Connect to an rxmltv server");
        ui.label("Run `rxmltv --serve` (or `--service`) on the computer that has the guide, and give its address.");
        ui.horizontal(|ui| {
            ui.label("Server");
            ui.add(egui::TextEdit::singleline(&mut self.saved.server).hint_text("http://192.168.1.10:8080").desired_width(260.0));
        });
        ui.horizontal(|ui| {
            ui.label("User");
            ui.add(egui::TextEdit::singleline(&mut self.saved.user).desired_width(120.0));
            ui.label("Password");
            ui.add(egui::TextEdit::singleline(&mut self.saved.password).password(true).desired_width(140.0));
        });
        if ui.button("Connect").clicked() {
            let ctx = ui.ctx().clone();
            self.connect(&ctx);
        }
    }

    fn channels_ui(&mut self, ui: &mut egui::Ui) {
        ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("Filter channels").desired_width(f32::INFINITY));
        if self.filter_applied.as_deref() != Some(&self.filter) {
            let q = self.filter.to_lowercase();
            self.filtered = (0..self.channels.len())
                .filter(|&i| q.is_empty() || self.channels[i].2.to_lowercase().contains(&q) || self.channels[i].1.to_lowercase().contains(&q))
                .collect();
            self.filter_applied = Some(self.filter.clone());
        }
        let rows = self.filtered.len();
        let mut picked: Option<usize> = None;
        let mut starred: Option<String> = None;
        let height = ui.text_style_height(&egui::TextStyle::Body) + ui.spacing().item_spacing.y;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, height, rows, |ui, range| {
            for row in range {
                let channel = &self.channels[self.filtered[row]];
                ui.horizontal(|ui| {
                    let star = self.saved.stars.contains(&channel.1);
                    if ui.small_button(if star { "★" } else { "☆" }).clicked() {
                        starred = Some(channel.1.clone());
                    }
                    if ui.selectable_label(self.channel == Some(channel.0), &channel.2).clicked() {
                        picked = Some(channel.0);
                    }
                });
            }
        });
        if let Some(id) = starred {
            if let Some(at) = self.saved.stars.iter().position(|s| *s == id) {
                self.saved.stars.remove(at);
            } else {
                self.saved.stars.push(id);
            }
            self.loaded_tabs.retain(|t| *t != Tab::Now);
        }
        if let Some(ch) = picked {
            self.channel = Some(ch);
            self.programme = None;
            self.details = None;
            self.pane = Pane::Programmes;
            self.request_day();
        }
    }

    fn programmes_ui(&mut self, ui: &mut egui::Ui, now: i64) {
        let Some(ch) = self.channel else {
            ui.label("Choose a channel.");
            return;
        };
        let name = self.channels.iter().find(|c| c.0 == ch).map(|c| c.2.clone()).unwrap_or_default();
        ui.heading(name);
        let days = self.info.as_ref().map(|i| i.days.clone()).unwrap_or_default();
        ui.horizontal_wrapped(|ui| {
            for day in &days {
                if ui.selectable_label(self.date == *day, day.get(5..).unwrap_or(day)).clicked() {
                    self.date = day.clone();
                    self.request_day();
                }
            }
        });
        ui.separator();
        let info = self.info.as_ref().map(|i| i.ui.clone()).unwrap_or_default();
        let mut picked: Option<usize> = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("programmes").show(ui, |ui| {
            for p in &self.day {
                if programme_row(ui, p, now, &info, self.programme == Some(p.i)) {
                    picked = Some(p.i);
                }
            }
            if self.day.is_empty() {
                ui.label(RichText::new("Nothing is on.").weak());
            }
        });
        if let Some(p) = picked {
            self.programme = Some(p);
            self.details = None;
            self.pane = Pane::Details;
            self.request_details();
        }
    }

    fn details_ui(&mut self, ui: &mut egui::Ui, now: i64) {
        let Some(d) = self.details.clone() else {
            ui.label(if self.programme.is_some() { "Loading…" } else { "Choose a programme." });
            return;
        };
        let (Some(ch), Some(p)) = (self.channel, self.programme) else { return };
        egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("details").show(ui, |ui| {
            if let Some(path) = &d.picture {
                self.picture(ui, path, egui::vec2(180.0, 260.0));
            }
            ui.heading(&d.t);
            if let Some(sub) = &d.st {
                ui.label(RichText::new(sub).weak());
            }
            ui.label(RichText::new(format!("{} {}–{}  ·  {}", d.d, d.h, d.e, d.cn)).strong());
            let info = [d.cats.join(", "), d.year.clone().unwrap_or_default(), d.country.clone().unwrap_or_default(), d.length.clone().unwrap_or_default(), d.rating.clone().unwrap_or_default(), d.quality.clone().unwrap_or_default()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            if !info.is_empty() {
                ui.label(RichText::new(info).weak());
            }
            if let Some(desc) = &d.desc {
                ui.add_space(6.0);
                ui.label(desc);
            }
            if !d.credits.is_empty() {
                ui.add_space(6.0);
                egui::Grid::new("credits").num_columns(2).show(ui, |ui| {
                    for (kind, name) in &d.credits {
                        ui.label(RichText::new(kind).weak());
                        ui.label(name);
                        ui.end_row();
                    }
                });
            }
            ui.add_space(8.0);
            let Some(api) = self.api.clone() else { return };
            ui.add_enabled_ui(!self.readonly(), |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui.button(if d.f == 1 { "♥ Remove from favorites" } else { "♡ Add to favorites" }).clicked() {
                        api.post("changed", "/api/favorite", &[("title", d.t.clone())]);
                    }
                    if !d.rules.is_empty() {
                        if ui.button("🔔 Remove notification").clicked() {
                            for id in &d.rules {
                                api.post("changed", "/api/notification/delete", &[("id", id.to_string())]);
                            }
                        }
                    } else if d.s <= now {
                        // it has started: the next airing only, or all the upcoming ones
                        if ui.add_enabled(d.next.is_some(), egui::Button::new("🔔 Next airing only")).clicked() {
                            api.post("changed", "/api/notification/create", &[("ch", ch.to_string()), ("p", d.next.unwrap_or(0).to_string()), ("repeat", "once".into()), ("scope", "channel".into())]);
                        }
                        if ui.button("🔔 All upcoming airings").clicked() {
                            api.post("changed", "/api/notification/create", &[("ch", ch.to_string()), ("p", p.to_string()), ("repeat", "always".into()), ("scope", "channel".into()), ("from", now.to_string())]);
                        }
                    } else {
                        if ui.button("🔔 Notify me (once)").clicked() {
                            api.post("changed", "/api/notification/create", &[("ch", ch.to_string()), ("p", p.to_string()), ("repeat", "once".into()), ("scope", "channel".into())]);
                        }
                        if ui.button("🔔 Every time").clicked() {
                            api.post("changed", "/api/notification/create", &[("ch", ch.to_string()), ("p", p.to_string()), ("repeat", "always".into()), ("scope", "channel".into())]);
                        }
                    }
                });
            });
        });
    }

    fn now_ui(&mut self, ui: &mut egui::Ui, now: i64) {
        if self.saved.stars.is_empty() {
            ui.label("Star channels (☆ in the Guide) to see here what is on now.");
            return;
        }
        let mut open: Option<(usize, String, usize)> = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for entry in &self.now {
                ui.group(|ui| {
                    ui.label(RichText::new(&entry.cn).strong());
                    match &entry.now {
                        Some(p) => {
                            let fraction = ((now - p.s) as f32 / (p.z - p.s).max(1) as f32).clamp(0.0, 1.0);
                            if ui.selectable_label(false, format!("{}–{}  {}", p.h, p.e, p.t)).clicked() {
                                open = Some((entry.ch, p.d.clone(), p.i));
                            }
                            ui.add(egui::ProgressBar::new(fraction).desired_height(6.0));
                        }
                        None => {
                            ui.label(RichText::new("Nothing is on.").weak());
                        }
                    }
                    if let Some(next) = &entry.next {
                        ui.label(RichText::new(format!("Next: {} {}", next.h, next.t)).weak());
                    }
                });
            }
        });
        if let Some((ch, date, p)) = open {
            self.select_programme(ch, &date, p);
        }
    }

    fn airings_ui(&mut self, ui: &mut egui::Ui, list: &[Prog]) {
        let mut open: Option<(usize, String, usize)> = None;
        for p in list {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{} {}", p.d.get(5..).unwrap_or(&p.d), p.h)).monospace().weak());
                if ui.selectable_label(false, &p.t).clicked() {
                    open = Some((p.ch, p.d.clone(), p.i));
                }
                ui.label(RichText::new(&p.cn).weak());
            });
        }
        if let Some((ch, date, p)) = open {
            self.select_programme(ch, &date, p);
        }
    }

    fn favorites_ui(&mut self, ui: &mut egui::Ui) {
        let list = self.favorites.clone();
        if list.is_empty() {
            ui.label("No favorites yet. Open a programme and tap the heart.");
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for fav in &list {
                ui.group(|ui| {
                    ui.label(RichText::new(format!("♥ {}", fav.t)).strong());
                    self.airings_ui(ui, &fav.a);
                });
            }
        });
    }

    fn notifications_ui(&mut self, ui: &mut egui::Ui) {
        let list = self.notes.clone();
        let api = self.api.clone();
        let readonly = self.readonly();
        if list.is_empty() {
            ui.label("No notifications yet. Open a programme and tap Notify me.");
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for note in &list {
                ui.group(|ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("🔔 {}", note.t)).strong());
                        if !readonly && ui.small_button("✕").clicked() {
                            if let Some(api) = &api {
                                api.post("notes_changed", "/api/notification/delete", &[("id", note.id.to_string())]);
                            }
                        }
                    });
                    ui.label(RichText::new(format!("{} · {} · {}", note.repeat, if note.repeat == "once" { note.cn.clone() } else { note.scope.clone() }, note.state)).weak());
                    if let Some(next) = &note.next {
                        ui.label(format!("Next: {} {} {}", next.d, next.h, next.cn));
                    }
                });
            }
        });
    }

    fn search_ui(&mut self, ui: &mut egui::Ui) {
        let response = ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Search programme titles").desired_width(f32::INFINITY));
        if response.changed() && self.search != self.searched {
            self.searched = self.search.clone();
            if let Some(api) = &self.api {
                if self.search.trim().is_empty() {
                    self.results.clear();
                } else {
                    api.get("search", &format!("/api/search?q={}", enc(self.search.trim())));
                }
            }
        }
        let list = self.results.clone();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| self.airings_ui(ui, &list));
    }

    fn settings_ui(&mut self, ui: &mut egui::Ui) {
        let Some(data) = self.settings.clone() else {
            ui.label("Loading…");
            return;
        };
        let mut save = false;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let mut group = String::new();
            for item in &data.items {
                if item.g != group {
                    group = item.g.clone();
                    ui.add_space(8.0);
                    ui.heading(&group);
                }
                let Some(edit) = self.edits.get_mut(&item.k) else { continue };
                ui.horizontal_wrapped(|ui| {
                    match edit {
                        Edit::Flag(on) => {
                            ui.checkbox(on, &item.label);
                        }
                        Edit::Text(text) if item.kind == "list" => {
                            ui.vertical(|ui| {
                                ui.label(&item.label);
                                ui.add(egui::TextEdit::multiline(text).desired_rows(3).desired_width(f32::INFINITY).code_editor());
                            });
                        }
                        Edit::Text(text) if item.kind == "choice" => {
                            ui.label(&item.label);
                            egui::ComboBox::from_id_salt(&item.k).selected_text(text.clone()).show_ui(ui, |ui| {
                                for choice in &item.choices {
                                    ui.selectable_value(text, choice.clone(), choice);
                                }
                            });
                        }
                        Edit::Text(text) => {
                            ui.label(&item.label);
                            ui.add(egui::TextEdit::singleline(text).desired_width(if item.kind == "number" { 90.0 } else { 260.0 }));
                        }
                        Edit::Secret(text, cleared) => {
                            ui.label(&item.label);
                            ui.add(egui::TextEdit::singleline(text).password(true).hint_text(if item.set { "(set) type to change" } else { "" }).desired_width(200.0));
                            if item.set && ui.small_button("Clear").clicked() {
                                text.clear();
                                *cleared = true;
                            }
                        }
                    }
                });
                if let Some(error) = self.errors.get(&item.k) {
                    ui.label(RichText::new(error).color(Color32::from_rgb(217, 45, 32)));
                }
                ui.label(RichText::new(&item.help).small().weak());
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button("Save settings").clicked() {
                    save = true;
                }
                ui.label(RichText::new(format!("File: {}", data.file)).small().weak());
            });
        });
        if save {
            let mut fields: Vec<(String, String)> = Vec::new();
            for item in &data.items {
                let original = edit_of(item);
                match self.edits.get(&item.k) {
                    Some(Edit::Secret(text, cleared)) if !text.is_empty() || *cleared => fields.push((format!("s.{}", item.k), text.clone())),
                    Some(Edit::Flag(on)) if Edit::Flag(*on) != original => fields.push((format!("s.{}", item.k), on.to_string())),
                    Some(Edit::Text(text)) if Edit::Text(text.clone()) != original => fields.push((format!("s.{}", item.k), text.clone())),
                    _ => {}
                }
            }
            if let Some(api) = &self.api {
                let borrowed: Vec<(&str, String)> = fields.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
                api.post("saved", "/api/settings", &borrowed);
            }
        }
    }

    fn job_ui(&mut self, ui: &mut egui::Ui, kind: &str) {
        let job = if kind == "update" { self.update.clone() } else { self.upload.clone() };
        let api = self.api.clone();
        ui.horizontal(|ui| {
            if ui.add_enabled(!job.running, egui::Button::new(if kind == "update" { "Start update" } else { "Upload now" })).clicked() {
                if let Some(api) = &api {
                    api.post(&format!("job_post:{kind}"), &format!("/api/{kind}/start"), &[]);
                }
            }
            if job.running && ui.button("Cancel").clicked() {
                if let Some(api) = &api {
                    api.post(&format!("job_post:{kind}"), &format!("/api/{kind}/cancel"), &[]);
                }
            }
        });
        let fraction = if kind == "update" { job.done as f32 / job.total.max(1) as f32 } else { job.percent.unwrap_or(0.0) as f32 / 100.0 };
        ui.add(egui::ProgressBar::new(fraction.clamp(0.0, 1.0)).show_percentage());
        ui.label(if job.running {
            format!("Running… {}", job.current)
        } else if let Some(e) = &job.error {
            format!("Failed: {e}")
        } else if job.code == Some(3) {
            "Finished, but something could not be done (exit code 3).".to_string()
        } else if job.code == Some(0) {
            "Finished.".to_string()
        } else {
            "Nothing has run yet.".to_string()
        });
        egui::ScrollArea::vertical().auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
            ui.label(RichText::new(job.log.join("\n")).monospace().small());
        });
    }
}

impl eframe::App for App {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, eframe::APP_KEY, &self.saved);
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while let Ok(msg) = self.rx.try_recv() {
            self.handle(ctx, msg);
        }

        // jobs: watch them while they run
        let time = ctx.input(|i| i.time);
        if (self.update.running || self.upload.running) && time - self.last_poll > 1.0 {
            self.last_poll = time;
            if let Some(api) = &self.api {
                if self.update.running {
                    api.get("job:update", "/api/update/status");
                }
                if self.upload.running {
                    api.get("job:upload", "/api/upload/status");
                }
            }
        }
        if self.update.running || self.upload.running {
            ctx.request_repaint_after(Duration::from_secs(1));
        }

        if self.api.is_none() {
            egui::CentralPanel::default().show(ctx, |ui| self.connection_ui(ui));
            return;
        }
        if self.info.is_none() {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.label(&self.status);
                if !cfg!(target_arch = "wasm32") && ui.button("Change the server").clicked() {
                    self.api = None;
                }
            });
            return;
        }

        let now = self.server_now(ctx);
        let wide = ctx.screen_rect().width() >= 900.0;
        self.load_tab(self.tab);

        egui::TopBottomPanel::top("tabs").show(ctx, |ui| {
            self.tabs_ui(ui);
        });
        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(&self.status).small().weak());
                if let Some(info) = &self.info {
                    ui.label(RichText::new(format!("{} channels, {} programmes", info.channels, info.programmes)).small().weak());
                }
                if !cfg!(target_arch = "wasm32") && ui.small_button("Server…").clicked() {
                    self.api = None;
                }
            });
        });

        if self.tab == Tab::Guide && wide {
            egui::SidePanel::left("channels").default_width(280.0).show(ctx, |ui| self.channels_ui(ui));
        }
        egui::CentralPanel::default().show(ctx, |ui| match self.tab {
            Tab::Guide => {
                if wide {
                    ui.columns(2, |columns| {
                        self.programmes_ui(&mut columns[0], now);
                        self.details_ui(&mut columns[1], now);
                    });
                } else {
                    if self.pane != Pane::Channels && ui.button("‹ Back").clicked() {
                        self.pane = if self.pane == Pane::Details { Pane::Programmes } else { Pane::Channels };
                    }
                    match self.pane {
                        Pane::Channels => self.channels_ui(ui),
                        Pane::Programmes => self.programmes_ui(ui, now),
                        Pane::Details => self.details_ui(ui, now),
                    }
                }
            }
            Tab::Now => self.now_ui(ui, now),
            Tab::Favorites => self.favorites_ui(ui),
            Tab::Notifications => self.notifications_ui(ui),
            Tab::Search => self.search_ui(ui),
            Tab::Settings => self.settings_ui(ui),
            Tab::Update => self.job_ui(ui, "update"),
            Tab::Upload => self.job_ui(ui, "upload"),
        });
    }
}

/// The entry point of the Android app (`cargo apk`, `xbuild`): not tested.
#[cfg(target_os = "android")]
#[no_mangle]
fn android_main(app: winit::platform::android::activity::AndroidApp) {
    android_logger::init_once(android_logger::Config::default().with_max_level(log::LevelFilter::Info));
    let options = eframe::NativeOptions { android_app: Some(app), ..Default::default() };
    let _ = eframe::run_native("rxmltv", options, Box::new(|cc| Ok(Box::new(App::new(cc)))));
}
