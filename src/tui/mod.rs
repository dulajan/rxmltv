//! Terminal UI (ratatui): a browser for the generated XMLTV guide, and a menu for the updater's settings
//! with a screen that runs the update.

mod favorites_tab;
mod files;
mod combine_editor;
mod genres;
mod guide_tab;
mod images;
mod imports;
mod input;
mod notifications_tab;
mod picker;
mod settings_tab;
mod share_tab;
mod update_tab;
mod upload_tab;

use std::collections::{HashSet, VecDeque};
use std::io::{self, IsTerminal, Write};
use std::sync::mpsc::{self, Receiver, Sender};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant, SystemTime};

use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph, Wrap};
use ratatui::{DefaultTerminal, Frame};
use tokio::runtime::Handle;

use crate::store::Favorites;
use crate::{config, progress, t, Options};
use favorites_tab::FavoritesTab;
use guide_tab::{GuideTab, NotifyTarget};
use notifications_tab::{NotificationsTab, NotifyState};
use settings_tab::SettingsTab;
use share_tab::ShareTab;
use update_tab::UpdateTab;
use upload_tab::UploadTab;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Guide,
    Favorites,
    Settings,
    Update,
    Upload,
    Share,
    Notifications,
}

impl Tab {
    fn index(self) -> usize {
        match self {
            Tab::Guide => 0,
            Tab::Favorites => 1,
            Tab::Notifications => 2,
            Tab::Update => 3,
            Tab::Upload => 4,
            Tab::Share => 5,
            Tab::Settings => 6,
        }
    }
}

/// What a tab asks the application to do.
pub enum Action {
    None,
    Status(String),
    SaveConfig,
    StartUpdate,
    StartUpload,
    /// Delete every cached file (the Settings tab asks for confirmation first).
    PurgeCache,
    /// Switch the Guide between the list and the grid layout.
    ToggleLayout,
    /// The output file was changed: if its folder is missing, ask whether to create it.
    CheckFolder,
    /// Start or stop sharing the output file over HTTP.
    ToggleShare,
    /// `b` on a programme: remove its notification, or open the dialog to set one.
    Notification(NotifyTarget),
    /// Set a notification (the dialog's answer).
    AddNotification {
        title: String,
        channel_id: String,
        channel_name: String,
        repeat: crate::notify::Repeat,
        scope: crate::notify::Scope,
        from: i64,
    },
    /// Send a test notification the way the settings say.
    TestNotification,
    ReloadGuide,
    /// Add the show to the favorites, or remove it when it is one already.
    ToggleFavorite(String),
    AddFavorite(String),
    RemoveFavorite(usize),
    /// Show the next airing of a favorite in the Guide tab.
    ShowFavorite(String),
}

// ---------- small helpers shared by the tabs ----------

fn file_mtime(path: &std::path::Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// The width of the "rxmltv" label at the left of the tab bar.
const TITLE_WIDTH: u16 = 8;

/// Which tabs go on which row when each tab is `widths[i]` wide (a space between tabs) and a row is `available` wide.
fn layout_tabs(widths: &[usize], available: usize) -> Vec<Vec<usize>> {
    let mut rows: Vec<Vec<usize>> = vec![Vec::new()];
    let mut used = 0;
    for (i, &width) in widths.iter().enumerate() {
        let needed = width + 1;
        if used > 0 && used + needed > available {
            rows.push(Vec::new());
            used = 0;
        }
        rows.last_mut().expect("there is always a row").push(i);
        used += needed;
    }
    rows
}

/// A rectangle of the given size in the middle of `area` (smaller if `area` is).
pub(super) fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    )
}

pub(super) fn border_style(focused: bool) -> Style {
    if focused {
        Style::new().fg(Color::Cyan)
    } else {
        Style::new().fg(Color::DarkGray)
    }
}

/// A colour name (see config::COLOR_NAMES) or #rrggbb. Anything else is white.
pub(super) fn parse_color(text: &str) -> Color {
    let t = text.trim().to_ascii_lowercase();
    match t.as_str() {
        "black" => Color::Black,
        "red" => Color::Red,
        "green" => Color::Green,
        "yellow" => Color::Yellow,
        "blue" => Color::Blue,
        "magenta" => Color::Magenta,
        "cyan" => Color::Cyan,
        "gray" => Color::Gray,
        "darkgray" => Color::DarkGray,
        "lightred" => Color::LightRed,
        "lightgreen" => Color::LightGreen,
        "lightyellow" => Color::LightYellow,
        "lightblue" => Color::LightBlue,
        "lightmagenta" => Color::LightMagenta,
        "lightcyan" => Color::LightCyan,
        "orange" => Color::Rgb(255, 165, 0),
        "pink" => Color::Rgb(255, 105, 180),
        "purple" => Color::Rgb(160, 32, 240),
        "brown" => Color::Rgb(165, 105, 42),
        "teal" => Color::Rgb(0, 128, 128),
        _ => {
            let hex = t.strip_prefix('#').filter(|h| h.len() == 6);
            match hex.and_then(|h| u32::from_str_radix(h, 16).ok()) {
                Some(v) => Color::Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8),
                None => Color::White,
            }
        }
    }
}

/// A progress bar as one line of text, with the label in the middle. Drawn by hand (not with a Gauge) so the
/// label is always readable: dark on the filled part, light on the rest.
pub(super) fn progress_line(width: usize, ratio: f64, label: &str) -> Line<'static> {
    let width = width.max(1);
    let mut cells: Vec<char> = vec![' '; width];
    let text: Vec<char> = label.chars().take(width).collect();
    let left = (width - text.len()) / 2;
    for (i, c) in text.iter().enumerate() {
        cells[left + i] = *c;
    }

    let filled = (ratio.clamp(0.0, 1.0) * width as f64).round() as usize;
    let done: String = cells[..filled].iter().collect();
    let rest: String = cells[filled..].iter().collect();
    Line::from(vec![
        Span::styled(done, Style::new().fg(Color::Black).bg(Color::Green)),
        Span::styled(rest, Style::new().fg(Color::White).bg(Color::DarkGray)),
    ])
}

pub(super) fn selected_style() -> Style {
    Style::new().add_modifier(Modifier::REVERSED)
}

/// Cuts the text to `width` characters, ending in an ellipsis when something was cut off.
pub(super) fn fit(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_string();
    }
    if width == 0 {
        return String::new();
    }
    let mut cut: String = text.chars().take(width - 1).collect();
    cut.push('…');
    cut
}

// ---------- the application ----------

struct App {
    opts: Options,
    config_path: PathBuf,
    /// When the settings file was last read or written by this program; another change (the web UI) is read in.
    config_mtime: Option<SystemTime>,
    last_config_check: Instant,
    handle: Handle,
    tab: Tab,
    guide: GuideTab,
    /// Channel logos and programme pictures, for terminals that can show them.
    images: images::ImageLayer,
    favorites: Favorites,
    favorites_tab: FavoritesTab,
    settings: SettingsTab,
    update: UpdateTab,
    upload: UploadTab,
    share: ShareTab,
    notifications_tab: NotificationsTab,
    notify: NotifyState,
    /// A question waiting for y or n: create the output folder?
    confirm: Option<Confirm>,
    /// Notifications waiting for the user to close them.
    popups: VecDeque<(String, String)>,
    /// Airings already shown as a popup in this session.
    popped: HashSet<String>,
    last_notify_check: Instant,
    /// Results of sending through Apprise: (claim key, result). An empty key is the test notification.
    apprise_tx: Sender<(String, Result<(), String>)>,
    apprise_rx: Receiver<(String, Result<(), String>)>,
    help: bool,
    quit: bool,
    quit_warned: bool,
    guide_reload_pending: bool,
    status: Option<(String, Instant)>,
}

/// Runs the terminal UI until the user quits.
pub fn run(opts: Options) -> ExitCode {
    if !io::stdout().is_terminal() || !io::stdin().is_terminal() {
        eprintln!("{}", t!("Error: --tui needs an interactive terminal."));
        return ExitCode::from(2);
    }

    let handle = Handle::current();
    progress::set_quiet(true); // the update's messages go to the Update tab, not to stderr

    let mut app = App::new(opts, handle);
    let mut terminal = ratatui::init();
    let result = app.event_loop(&mut terminal);
    ratatui::restore();
    progress::set_quiet(false);

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Error: {e}");
            ExitCode::from(1)
        }
    }
}

impl App {
    fn new(opts: Options, handle: Handle) -> Self {
        let config_path = match &opts.config_path {
            Some(path) => PathBuf::from(path),
            None => config::default_path(),
        };
        let images = images::ImageLayer::new();
        let mut guide = GuideTab::new(PathBuf::from(&opts.output), config_path.with_extension("order"));
        guide.set_layout(opts.ui.grid_layout, opts.ui.timeline_layout);
        let favorites = Favorites::load(config_path.with_extension("favorites"));
        let (apprise_tx, apprise_rx) = mpsc::channel();
        let share = ShareTab::new(&config_path);
        let config_mtime = file_mtime(&config_path);
        App {
            opts,
            config_path,
            config_mtime,
            last_config_check: Instant::now(),
            handle,
            tab: Tab::Guide,
            guide,
            images,
            favorites,
            favorites_tab: FavoritesTab::new(),
            settings: SettingsTab::new(),
            update: UpdateTab::new(),
            upload: UploadTab::new(),
            share,
            notifications_tab: NotificationsTab::new(),
            notify: NotifyState::new(),
            confirm: None,
            popups: VecDeque::new(),
            popped: HashSet::new(),
            last_notify_check: Instant::now(),
            apprise_tx,
            apprise_rx,
            help: false,
            quit: false,
            quit_warned: false,
            guide_reload_pending: true,
            status: None,
        }
    }

    fn event_loop(&mut self, terminal: &mut DefaultTerminal) -> io::Result<()> {
        while !self.quit {
            if self.guide_reload_pending {
                // Parsing a big guide takes a moment: show "Loading..." first.
                self.guide_reload_pending = false;
                self.guide.set_loading();
                terminal.draw(|f| self.draw(f))?;
                self.guide.reload();
            }

            if let Some(reload) = self.update.poll() {
                if reload {
                    self.guide_reload_pending = true;
                    self.set_status(t!("Update finished; the guide is reloaded."));
                }
            }
            self.upload.poll();
            self.share.sync(&self.opts, &self.handle);
            self.share.poll();
            self.check_notifications();
            self.check_config_file();
            self.poll_apprise();
            self.settings.tick();

            terminal.draw(|f| self.draw(f))?;
            self.images.present(terminal.backend_mut())?;

            if event::poll(Duration::from_millis(100))? {
                if let Event::Key(key) = event::read()? {
                    if key.kind == KeyEventKind::Press {
                        self.on_key(key);
                    }
                }
            }
        }
        self.images.finish(terminal.backend_mut())?; // take the pictures off the screen
        Ok(())
    }

    /// Is the folder of the output file there? If it is missing the user is asked whether to create it; if a file
    /// has its name that is said. True when the folder exists and nothing needs to be asked.
    fn check_output_folder(&mut self, start_update: bool) -> bool {
        let Some(folder) = crate::util::output_folder(&self.opts.output) else { return true };
        match crate::util::folder_state(&folder) {
            crate::util::FolderState::Exists => true,
            crate::util::FolderState::Missing => {
                self.confirm = Some(Confirm { folder, start_update });
                false
            }
            crate::util::FolderState::BlockedByFile(file) => {
                self.set_status(crate::util::blocked_message(&folder, &file));
                false
            }
        }
    }

    /// Starts Apprise in the background; the result comes back through `apprise_rx`.
    fn send_apprise(&self, key: String, title: String, body: String) {
        let handle = self.handle.clone();
        let tx = self.apprise_tx.clone();
        let command = self.opts.apprise_command.clone();
        let urls = self.opts.apprise_urls.clone();
        std::thread::spawn(move || {
            let result = handle.block_on(crate::notify::apprise(&command, &urls, &title, &body));
            let _ = tx.send((key, result));
        });
    }

    fn poll_apprise(&mut self) {
        while let Ok((key, result)) = self.apprise_rx.try_recv() {
            match result {
                Ok(()) if key.is_empty() => self.set_status(t!("The test notification was sent.")),
                Ok(()) => {}
                Err(e) => {
                    self.notify.fired.unclaim(&key); // the next check tries again
                    self.set_status(t!("Apprise notification failed: {error}", error = e));
                }
            }
        }
    }

    /// Every few seconds: popups, sound and Apprise for the programmes that are due.
    fn check_notifications(&mut self) {
        if self.last_notify_check.elapsed() < Duration::from_secs(10) {
            return;
        }
        self.last_notify_check = Instant::now();
        self.notify.rules.reload(); // notifications can be changed in the web UI too
        if self.notify.rules.is_empty() {
            return;
        }
        let Some(guide) = self.guide.guide() else { return };

        self.notify.fired.reload();
        let now = chrono::Utc::now().timestamp();
        let due = crate::notify::due(&self.notify.rules, &self.notify.fired, guide, now, self.opts.notify_minutes);
        if self.popped.len() > 500 {
            self.popped.clear();
        }

        for d in due {
            let key = d.key();
            let (title, body) = d.message();

            // the popup and the sound are for whoever sits at the terminal, even when the service announced it
            if self.popped.insert(key.clone()) {
                if self.opts.notify_popup {
                    self.popups.push_back((title.clone(), body.clone()));
                }
                if self.opts.notify_sound {
                    bell();
                }
            }

            let delivers = self.opts.notify_popup || self.opts.notify_sound || self.opts.notify_apprise;
            if !d.claimed && delivers && matches!(self.notify.fired.claim(&d), Ok(true)) && self.opts.notify_apprise {
                self.send_apprise(key, title, body);
            }
        }
    }

    fn set_status(&mut self, text: impl Into<String>) {
        self.status = Some((text.into(), Instant::now()));
    }

    fn quit_now(&mut self) {
        self.update.shutdown(); // stop a running update and let it remove its temporary files
        self.upload.shutdown();
        self.share.shutdown();
        self.quit = true;
    }

    fn request_quit(&mut self) {
        if self.settings.dirty() && !self.quit_warned {
            self.quit_warned = true;
            self.set_status(t!("Unsaved settings. Press s on the Settings tab to save, or q again to quit anyway."));
        } else {
            self.quit_now();
        }
    }

    fn captures_text(&self) -> bool {
        match self.tab {
            Tab::Guide => self.guide.captures_text(),
            Tab::Favorites => self.favorites_tab.captures_text(),
            Tab::Settings => self.settings.captures_text(),
            Tab::Notifications => self.notifications_tab.captures_text(),
            Tab::Update | Tab::Upload | Tab::Share => false,
        }
    }

    fn on_key(&mut self, key: KeyEvent) {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.quit_now();
            return;
        }

        if let Some(confirm) = self.confirm.take() {
            match key.code {
                KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                    match crate::util::create_folder(&confirm.folder) {
                        Ok(()) => {
                            self.set_status(t!("Created the folder {folder}.", folder = confirm.folder.display()));
                            if confirm.start_update {
                                self.apply(Action::StartUpdate);
                            }
                        }
                        Err(e) => self.set_status(e),
                    }
                }
                KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => {
                    self.set_status(if confirm.start_update {
                        t!("The folder was not created, so the update was not started.")
                    } else {
                        t!("The folder was not created.")
                    });
                }
                _ => self.confirm = Some(confirm), // any other key: the question stays
            }
            return;
        }

        if !self.popups.is_empty() {
            // a notification is showing: Enter, Space or Esc closes it, other keys are ignored
            if matches!(key.code, KeyCode::Esc | KeyCode::Enter | KeyCode::Char(' ')) {
                self.popups.pop_front();
            }
            return;
        }

        if self.help {
            if matches!(key.code, KeyCode::Esc | KeyCode::Enter | KeyCode::Char('?') | KeyCode::Char('q')) {
                self.help = false;
            }
            return;
        }

        if !self.captures_text() {
            match key.code {
                KeyCode::Char('q') => {
                    self.request_quit();
                    return;
                }
                KeyCode::Char('?') => {
                    self.help = true;
                    return;
                }
                KeyCode::Char('1') | KeyCode::F(1) => {
                    self.goto(Tab::Guide);
                    return;
                }
                KeyCode::Char('2') | KeyCode::F(2) => {
                    self.goto(Tab::Favorites);
                    return;
                }
                KeyCode::Char('3') | KeyCode::F(3) => {
                    self.goto(Tab::Notifications);
                    return;
                }
                KeyCode::Char('4') | KeyCode::F(4) => {
                    self.goto(Tab::Update);
                    return;
                }
                KeyCode::Char('5') | KeyCode::F(5) => {
                    self.goto(Tab::Upload);
                    return;
                }
                KeyCode::Char('6') | KeyCode::F(6) => {
                    self.goto(Tab::Share);
                    return;
                }
                KeyCode::Char('7') | KeyCode::F(7) => {
                    self.goto(Tab::Settings);
                    return;
                }
                _ => {}
            }
        }

        let action = match self.tab {
            Tab::Guide => self.guide.on_key(key),
            Tab::Favorites => self.favorites_tab.on_key(key, &self.favorites),
            Tab::Settings => self.settings.on_key(key, &mut self.opts, &self.handle),
            Tab::Update => self.update.on_key(key),
            Tab::Upload => self.upload.on_key(key),
            Tab::Share => self.share.on_key(key),
            Tab::Notifications => {
                self.notifications_tab.on_key(key, &mut self.notify, self.guide.guide())
            }
        };
        self.apply(action);
    }

    fn apply(&mut self, action: Action) {
        match action {
            Action::None => {}
            Action::Status(text) => self.set_status(text),
            Action::SaveConfig => self.save_config(),
            Action::StartUpdate => {
                // the update writes into the output folder: it must exist (or be made, if the user agrees)
                if self.check_output_folder(true) {
                    self.goto(Tab::Update);
                    self.update.start(&self.opts, &self.handle);
                }
            }
            Action::CheckFolder => {
                self.check_output_folder(false);
            }
            Action::StartUpload => {
                self.goto(Tab::Upload);
                self.upload.start(&self.opts, &self.handle);
            }
            Action::ToggleLayout => {
                self.opts.ui.cycle_layout();
                self.guide.set_layout(self.opts.ui.grid_layout, self.opts.ui.timeline_layout);
                self.settings.mark_dirty();
                let name = match self.opts.ui.layout() {
                    "grid" => t!("grid"),
                    "timeline" => t!("timeline"),
                    _ => t!("list"),
                };
                self.set_status(t!("Guide layout: {name} (s on the Settings tab saves it).", name = name));
            }
            Action::Notification(target) => {
                let key = crate::store::title_key(&target.title);
                let existing = self.notify.rules.covering(&key, &target.channel_id, target.start);
                if existing.is_empty() {
                    // nothing yet: ask once or every time, which channels, and what to do if it is running
                    self.guide.open_notify(target, self.opts.notify_repeat, self.opts.notify_scope);
                } else {
                    let mut text = t!("Notification off for \"{title}\".", title = target.title);
                    for id in existing {
                        if let Err(e) = self.notify.rules.remove(id) {
                            text = e;
                        }
                        let _ = self.notify.fired.clear_rule(id);
                    }
                    self.set_status(text);
                }
            }
            Action::AddNotification { title, channel_id, channel_name, repeat, scope, from } => {
                let result =
                    self.notify.rules.add(&title, repeat, scope, &channel_id, &channel_name, None, from);
                let text = match (result, repeat) {
                    (Err(e), _) => e,
                    (Ok(_), crate::notify::Repeat::Once) => t!(
                        "Notification set for \"{title}\" on {when}.",
                        title = title,
                        when = notifications_tab::when_of(from)
                    ),
                    (Ok(_), crate::notify::Repeat::Always) => {
                        t!("Notification set for \"{title}\" and the upcoming airings.", title = title)
                    }
                };
                self.set_status(text);
            }
            Action::TestNotification => {
                let body = t!("This is a test notification.").to_string();
                self.popups.push_back(("rxmltv".to_string(), body.clone()));
                if self.opts.notify_sound {
                    bell();
                }
                if self.opts.notify_apprise {
                    self.send_apprise(String::new(), "rxmltv".to_string(), body);
                }
            }
            Action::ToggleShare => {
                self.opts.tui_serve = !self.opts.tui_serve;
                self.settings.mark_dirty();
            }
            Action::PurgeCache => {
                let text = if self.update.is_running() {
                    t!("An update is running: cancel it (Update tab, x) before purging the cache.").to_string()
                } else {
                    let dir = crate::util::expand_home(&self.opts.cache_dir);
                    match crate::fetcher::purge_cache(&dir) {
                        Ok(report) => t!(
                            "Purged the cache: {files} files, {size}.",
                            files = crate::stats::n0(report.files as u64),
                            size = crate::upload::human_size(report.bytes)
                        ),
                        Err(e) => t!("Could not purge {path}: {error}", path = dir.display(), error = e),
                    }
                };
                self.set_status(text);
            }
            Action::ReloadGuide => self.guide_reload_pending = true,
            Action::ToggleFavorite(title) => {
                let text = match self.favorites.toggle(&title) {
                    Ok(true) => t!("Added \"{title}\" to the favorites.", title = title),
                    Ok(false) => t!("Removed \"{title}\" from the favorites.", title = title),
                    Err(e) => e,
                };
                self.set_status(text);
            }
            Action::AddFavorite(title) => {
                let text = match self.favorites.add(&title) {
                    Ok(()) => t!("\"{title}\" is a favorite.", title = title.trim()),
                    Err(e) => e,
                };
                self.set_status(text);
            }
            Action::RemoveFavorite(index) => {
                if let Err(e) = self.favorites.remove_at(index) {
                    self.set_status(e);
                }
            }
            Action::ShowFavorite(title) => {
                if self.guide.show_next_airing(&crate::store::title_key(&title)) {
                    self.goto(Tab::Guide);
                } else {
                    self.set_status(t!("\"{title}\" is not in the guide.", title = title));
                }
            }
        }
    }

    fn goto(&mut self, tab: Tab) {
        if tab == Tab::Guide {
            self.guide.set_layout(self.opts.ui.grid_layout, self.opts.ui.timeline_layout); // it may have been changed on the Settings tab
            // The output file may have been changed on the Settings tab.
            let path = PathBuf::from(&self.opts.output);
            if self.guide.path() != path.as_path() {
                self.guide.set_path(path);
                self.guide_reload_pending = true;
            }
        }
        self.tab = tab;
    }

    /// The settings file was changed by something else (the web UI): read it in, unless there are unsaved changes here.
    fn check_config_file(&mut self) {
        if self.last_config_check.elapsed() < Duration::from_secs(3) {
            return;
        }
        self.last_config_check = Instant::now();
        let mtime = file_mtime(&self.config_path);
        if mtime == self.config_mtime || self.settings.dirty() {
            return;
        }
        self.config_mtime = mtime;
        if let Ok(mut new) = config::load(&self.config_path) {
            new.config_path = self.opts.config_path.clone();
            self.opts = new;
            self.set_status(t!("The settings file was changed elsewhere and has been read again."));
        }
    }

    fn save_config(&mut self) {
        match config::save(&self.config_path, &self.opts) {
            Ok(()) => {
                self.config_mtime = file_mtime(&self.config_path);
                self.settings.mark_saved();
                self.quit_warned = false;
                let text = t!("Saved the settings to {path}", path = self.config_path.display());
                self.set_status(text);
            }
            Err(e) => {
                let text = t!("Could not save {path}: {error}", path = self.config_path.display(), error = e);
                self.set_status(text);
            }
        }
    }

    // ---------- drawing ----------

    fn draw(&mut self, f: &mut Frame) {
        let area = f.area();
        self.images.begin_frame();
        self.images.configure(
            &self.opts.ui.graphics,
            &crate::util::expand_home(&self.opts.cache_dir),
            self.opts.cache_pictures,
        );
        let tab_titles = [
            format!("1 {}", t!("Guide")),
            format!("2 {}", t!("Favorites")),
            format!("3 {}", t!("Notifications")),
            format!("4 {}", t!("Update")),
            format!("5 {}", t!("Upload")),
            format!("6 {}", t!("Share")),
            format!("7 {}", t!("Settings")),
        ];

        // the tabs go on as many rows as the width needs, so none of them is cut off
        let widths: Vec<usize> = tab_titles.iter().map(|t| t.chars().count() + 2).collect();
        let tab_rows = layout_tabs(&widths, (area.width as usize).saturating_sub(TITLE_WIDTH as usize));
        let header_height = (tab_rows.len() as u16).clamp(1, 4);

        let [header, body, footer] =
            Layout::vertical([Constraint::Length(header_height), Constraint::Min(3), Constraint::Length(1)])
                .areas(area);
        let [title_area, tabs_area] =
            Layout::horizontal([Constraint::Length(TITLE_WIDTH), Constraint::Min(10)]).areas(header);

        f.render_widget(
            Paragraph::new(Span::styled(" rxmltv ", Style::new().add_modifier(Modifier::BOLD))),
            title_area,
        );
        let selected = Style::new().fg(Color::Black).bg(Color::Cyan);
        let lines: Vec<Line<'static>> = tab_rows
            .iter()
            .map(|row| {
                let mut spans: Vec<Span<'static>> = Vec::new();
                for &i in row {
                    let style = if i == self.tab.index() { selected } else { Style::new() };
                    spans.push(Span::styled(format!(" {} ", tab_titles[i]), style));
                    spans.push(Span::raw(" "));
                }
                Line::from(spans)
            })
            .collect();
        f.render_widget(Paragraph::new(lines), tabs_area);

        match self.tab {
            Tab::Guide => {
                let marks = match self.guide.guide() {
                    Some(g) => crate::notify::marked_airings(&self.notify.rules, g),
                    None => std::collections::HashSet::new(),
                };
                self.guide.draw(f, body, &self.favorites, &marks, &self.opts.ui, &mut self.images)
            }
            Tab::Favorites => {
                self.favorites_tab.draw(f, body, &self.favorites, self.guide.guide(), &self.opts.ui)
            }
            Tab::Settings => {
                let categories = self.guide.guide().map(|g| g.top_categories.as_slice()).unwrap_or(&[]);
                self.settings.draw(f, body, &self.opts, &self.config_path, categories)
            }
            Tab::Update => self.update.draw(f, body, &self.opts),
            Tab::Upload => self.upload.draw(f, body, &self.opts),
            Tab::Share => self.share.draw(f, body, &self.opts),
            Tab::Notifications => {
                self.notifications_tab.draw(f, body, &self.notify, self.guide.guide(), &self.opts)
            }
        }

        self.draw_footer(f, footer);

        if let Some((title, body)) = self.popups.front() {
            draw_popup(f, area, title, body, self.popups.len());
        }

        if let Some(confirm) = &self.confirm {
            draw_confirm(f, area, confirm);
        }

        if self.help {
            draw_help(f, area);
        }

        // pictures would cover a popup, the question or the help
        if self.help || self.confirm.is_some() || !self.popups.is_empty() {
            self.images.suppress();
        }

        // a picture that cannot be had: say why once (it is also in <cache>/images/errors.log)
        if let Some(problem) = self.images.take_problem() {
            self.set_status(t!("A picture could not be loaded: {error}", error = problem));
        }
    }

    fn draw_footer(&mut self, f: &mut Frame, area: Rect) {
        if self.status.as_ref().is_some_and(|(_, at)| at.elapsed() > Duration::from_secs(6)) {
            self.status = None;
        }

        let line = match &self.status {
            Some((text, _)) => Line::from(Span::styled(text.clone(), Style::new().fg(Color::Yellow))),
            None => {
                let hints = match self.tab {
                    Tab::Guide => self.guide.hints(),
                    Tab::Favorites => self.favorites_tab.hints(),
                    Tab::Settings => self.settings.hints(),
                    Tab::Update => UpdateTab::hints(),
                    Tab::Upload => UploadTab::hints(),
                    Tab::Share => ShareTab::hints(),
                    Tab::Notifications => self.notifications_tab.hints(),
                };
                Line::from(Span::styled(hints, Style::new().fg(Color::DarkGray)))
            }
        };
        f.render_widget(Paragraph::new(line), area);
    }
}

/// A question that is answered with y or n.
struct Confirm {
    folder: PathBuf,
    /// Answering yes also starts the update that was asked for.
    start_update: bool,
}

fn draw_confirm(f: &mut Frame, area: Rect, confirm: &Confirm) {
    let lines = vec![
        Line::styled(
            t!("The folder {folder} does not exist. Create it?", folder = confirm.folder.display()),
            Style::new().add_modifier(Modifier::BOLD),
        ),
        Line::raw(""),
        Line::styled(t!("y  yes, create it    n  no"), Style::new().fg(Color::Cyan)),
    ];
    let popup = centered(area, 80.min(area.width), 6);
    f.render_widget(Clear, popup);
    f.render_widget(
        Paragraph::new(lines)
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: false })
            .block(Block::bordered().title(format!(" {} ", t!("Create folder?"))).border_style(Style::new().fg(Color::Yellow))),
        popup,
    );
}

/// A terminal bell.
fn bell() {
    let _ = io::stdout().write_all(b"\x07");
    let _ = io::stdout().flush();
}

/// A notification over everything else; `waiting` counts the ones queued, this one included.
fn draw_popup(f: &mut Frame, area: Rect, title: &str, body: &str, waiting: usize) {
    let mut lines = vec![
        Line::styled(title.to_string(), Style::new().add_modifier(Modifier::BOLD).fg(Color::Yellow)),
        Line::raw(""),
        Line::raw(body.to_string()),
        Line::raw(""),
        Line::styled(t!("Press Enter to close"), Style::new().fg(Color::DarkGray)),
    ];
    if waiting > 1 {
        lines.push(Line::styled(t!("{count} more waiting", count = waiting - 1), Style::new().fg(Color::DarkGray)));
    }
    let popup = centered(area, 64.min(area.width), lines.len() as u16 + 2);
    f.render_widget(Clear, popup);
    f.render_widget(
        Paragraph::new(lines)
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: false })
            .block(Block::bordered().title(format!(" {} ", t!("Notification"))).border_style(Style::new().fg(Color::Yellow))),
        popup,
    );
}

fn draw_help(f: &mut Frame, area: Rect) {
    let key = |k: &str, text: &str| {
        Line::from(vec![
            Span::styled(format!("{k:<22}"), Style::new().fg(Color::Cyan)),
            Span::raw(text.to_string()),
        ])
    };
    let heading = |text: &str| Line::from(Span::styled(text.to_string(), Style::new().add_modifier(Modifier::BOLD)));

    let lines = vec![
        heading(t!("Everywhere")),
        key("1-7 / F1-F7", t!("Guide, Favorites, Notifications, Update, Upload, Share, Settings")),
        key("?", t!("this help")),
        key("q", t!("quit (Ctrl+C quits at once)")),
        Line::raw(""),
        heading(t!("Guide")),
        key("Tab", t!("next pane: channels, programmes, details")),
        key("Up Down j k", t!("move; PgUp PgDn Home End jump")),
        key("Left Right h l", t!("previous / next day")),
        key("n", t!("jump to what is on now")),
        key("p", t!("jump to primetime")),
        key("v", t!("switch between the list and the grid layout")),
        key("[ ]", t!("previous / next day (in the grid, ← → pick the channel)")),
        key("/", t!("search programme titles in all channels")),
        key("f", t!("filter the channel list by name")),
        key("r", t!("reload the guide file")),
        key("*", t!("add / remove the show as a favorite")),
        key("b", t!("add / remove a notification for the show")),
        key("K J / Shift+Up Down", t!("move the channel up / down (channels pane)")),
        Line::raw(""),
        heading(t!("Favorites")),
        key("Enter", t!("show the next airing in the Guide")),
        key("a  d", t!("add a title / remove the selected one")),
        Line::raw(""),
        heading(t!("Settings")),
        key("Enter / Space", t!("edit a value, toggle an option, open a list")),
        key("Left Right", t!("change a number, or the protocol, by one")),
        key("s", t!("save the settings to the settings file")),
        Line::raw(""),
        heading(t!("Update")),
        key("s", t!("start the update (download the guide)")),
        key("x", t!("cancel the running update")),
        Line::raw(""),
        heading(t!("Upload")),
        key("s", t!("upload the output file now")),
        key("x", t!("cancel the upload")),
        Line::raw(""),
        heading(t!("Share")),
        key("s", t!("start / stop sharing over HTTP")),
        Line::raw(""),
        heading(t!("Notifications")),
        key("d r c m R", t!("delete, once/every time, this channel/all, minutes, re-arm")),
        key("t", t!("send a test notification")),
        Line::raw(""),
        Line::styled(t!("Esc or ? closes this help"), Style::new().fg(Color::DarkGray)),
    ];

    let popup = centered(area, 84, lines.len() as u16 + 2);
    f.render_widget(Clear, popup);
    f.render_widget(
        Paragraph::new(lines)
            .block(Block::bordered().title(format!(" {} ", t!("Help"))).border_style(Style::new().fg(Color::Yellow)))
            .alignment(Alignment::Left)
            .wrap(Wrap { trim: false }),
        popup,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_text_is_cut_with_an_ellipsis() {
        assert_eq!(fit("Nova Cinema", 20), "Nova Cinema");
        assert_eq!(fit("Nova Cinema", 5), "Nova…");
        assert_eq!(fit("Nova", 0), "");
        assert_eq!(fit("Česká televize", 6), "Česká…");
    }

    #[test]
    fn popups_never_exceed_the_screen() {
        let area = Rect::new(0, 0, 40, 10);
        let r = centered(area, 100, 100);
        assert_eq!((r.x, r.y, r.width, r.height), (0, 0, 40, 10));
        let r = centered(area, 20, 4);
        assert_eq!((r.x, r.y, r.width, r.height), (10, 3, 20, 4));
    }

    #[test]
    fn tabs_wrap_onto_more_rows_when_the_terminal_is_narrow() {
        let widths = [9, 13, 17, 10, 10, 9, 12]; // a title and two spaces each
        // wide enough: one row
        assert_eq!(layout_tabs(&widths, 200), vec![vec![0, 1, 2, 3, 4, 5, 6]]);
        // narrower: the tabs that no longer fit go on the next row, in order, none lost
        let rows = layout_tabs(&widths, 50);
        assert!(rows.len() > 1);
        assert_eq!(rows.concat(), vec![0, 1, 2, 3, 4, 5, 6]);
        for row in &rows {
            let used: usize = row.iter().map(|&i| widths[i] + 1).sum();
            assert!(used <= 50, "{row:?} needs {used}");
        }
        // a tab wider than the screen still gets its own row
        assert_eq!(layout_tabs(&[40, 5], 20), vec![vec![0], vec![1]]);
        assert_eq!(layout_tabs(&[], 20), vec![Vec::<usize>::new()]);
    }

    #[test]
    fn colours_are_parsed() {
        assert_eq!(parse_color("Red"), Color::Red);
        assert_eq!(parse_color("#ff8000"), Color::Rgb(255, 128, 0));
        assert_eq!(parse_color("nonsense"), Color::White);
        assert_eq!(parse_color("orange"), Color::Rgb(255, 165, 0));
    }

    #[test]
    fn the_progress_bar_keeps_its_width_and_label() {
        let line = progress_line(20, 0.5, "10/20 channels");
        let text: String = line.spans.iter().map(|s| s.content.to_string()).collect();
        assert_eq!(text.chars().count(), 20);
        assert!(text.contains("10/20 channels"));
        // the label crosses the boundary between the two colours, and stays readable on both sides
        assert_eq!(line.spans[0].style.fg, Some(Color::Black));
        assert_eq!(line.spans[1].style.fg, Some(Color::White));

        let empty = progress_line(10, 0.0, "");
        assert_eq!(empty.spans[0].content.chars().count(), 0);
        let full = progress_line(10, 2.0, "x"); // out of range is clamped
        assert_eq!(full.spans[0].content.chars().count(), 10);
        assert_eq!(progress_line(3, 0.5, "far too long").width(), 3);
    }
}
