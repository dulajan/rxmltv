//! The editor for the list of XMLTV sources to import (Settings > Import XMLTV sources), and the choice of the
//! channels to take from a source.

use std::collections::HashSet;
use std::sync::mpsc::{self, Receiver};

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style};
use ratatui::text::Line;
use ratatui::widgets::{Block, Clear, List, ListItem, ListState, Paragraph, Wrap};
use ratatui::Frame;
use tokio::runtime::Handle;

use super::input::Input;
use super::picker::Outcome;
use super::{border_style, centered, fit, selected_style};
use crate::import::{self, ImportSource};
use crate::t;
use crate::Options;

type Channels = Vec<(String, String)>;

/// Choosing the channels of one source: they are read from the file in the background.
struct Choose {
    /// Which source (a position in the list).
    index: usize,
    url: String,
    state: ListState,
    /// (XMLTV id, name)
    items: Channels,
    checked: HashSet<String>,
    /// Channels that were chosen before, if any (empty: all were).
    before: HashSet<String>,
    filter: String,
    typing: Option<Input>,
    loading: Option<Receiver<Result<Channels, String>>>,
}

impl Choose {
    /// The positions in `items` that match the filter.
    fn visible(&self) -> Vec<usize> {
        let filter = self.filter.to_lowercase();
        (0..self.items.len())
            .filter(|&i| {
                filter.is_empty()
                    || self.items[i].0.to_lowercase().contains(&filter)
                    || self.items[i].1.to_lowercase().contains(&filter)
            })
            .collect()
    }

    fn select(&mut self, position: usize) {
        let len = self.visible().len();
        self.state.select(if len == 0 { None } else { Some(position.min(len - 1)) });
    }
}

enum Mode {
    Browse,
    /// Typing a new source.
    Add(Input),
    /// Typing the new text of the source at this position.
    Edit(usize, Input),
    Choose(Box<Choose>),
}

pub struct ImportEditor {
    state: ListState,
    mode: Mode,
    notice: Option<String>,
    handle: Handle,
    /// The result of "test the source" (channels, programmes) or the error.
    test: Option<Receiver<Result<(usize, usize), String>>>,
}

impl ImportEditor {
    pub fn open(o: &Options, handle: Handle) -> Self {
        let mut state = ListState::default();
        if !o.imports.is_empty() {
            state.select(Some(0));
        }
        ImportEditor { state, mode: Mode::Browse, notice: None, handle, test: None }
    }

    pub fn hints(&self) -> &'static str {
        match self.mode {
            Mode::Browse => {
                t!("↑↓ move · a add · e/Enter edit · c channels · d delete · t test the source · Esc close")
            }
            Mode::Add(_) | Mode::Edit(..) => {
                t!("type the address, then key=PATH or insecure if needed · Enter accept · Esc cancel")
            }
            Mode::Choose(_) => t!("↑↓ move · Space pick · a all · n none · / filter · Enter accept · Esc cancel"),
        }
    }

    /// Picks up the result of a test, or of reading the channels of a source.
    pub fn tick(&mut self) {
        if let Some(receiver) = &self.test {
            if let Ok(result) = receiver.try_recv() {
                self.notice = Some(match result {
                    Ok((channels, programmes)) => t!(
                        "The source works: {channels} channels, {programmes} programmes.",
                        channels = channels,
                        programmes = programmes
                    ),
                    Err(e) => t!("The source failed: {error}", error = e),
                });
                self.test = None;
            }
        }

        let mut failure: Option<String> = None;
        if let Mode::Choose(choose) = &mut self.mode {
            if let Some(receiver) = &choose.loading {
                if let Ok(result) = receiver.try_recv() {
                    choose.loading = None;
                    match result {
                        Ok(items) if items.is_empty() => failure = Some(t!("The source has no channels.").to_string()),
                        Ok(items) => {
                            // what was chosen before, or all of them
                            choose.checked = if choose.before.is_empty() {
                                items.iter().map(|(id, _)| id.clone()).collect()
                            } else {
                                items.iter().filter(|(id, _)| choose.before.contains(id)).map(|(id, _)| id.clone()).collect()
                            };
                            choose.items = items;
                            choose.select(0);
                        }
                        Err(e) => failure = Some(t!("The source failed: {error}", error = e)),
                    }
                }
            }
        }
        if let Some(message) = failure {
            self.notice = Some(message);
            self.mode = Mode::Browse;
        }
    }

    pub fn on_key(&mut self, key: KeyEvent, o: &mut Options) -> Outcome {
        let mut outcome = Outcome { changed: false, close: false };
        match std::mem::replace(&mut self.mode, Mode::Browse) {
            Mode::Add(mut input) => match key.code {
                KeyCode::Esc => {}
                KeyCode::Enter => match ImportSource::parse(&input.value()) {
                    Ok(source) => {
                        o.imports.push(source);
                        self.state.select(Some(o.imports.len() - 1));
                        outcome.changed = true;
                    }
                    Err(e) => {
                        self.notice = Some(e);
                        self.mode = Mode::Add(input);
                    }
                },
                _ => {
                    let _ = input.handle(&key);
                    self.mode = Mode::Add(input);
                }
            },
            Mode::Edit(index, mut input) => match key.code {
                KeyCode::Esc => {}
                KeyCode::Enter => match ImportSource::parse(&input.value()) {
                    Ok(source) => {
                        if let Some(slot) = o.imports.get_mut(index) {
                            *slot = source;
                            outcome.changed = true;
                        }
                    }
                    Err(e) => {
                        self.notice = Some(e);
                        self.mode = Mode::Edit(index, input);
                    }
                },
                _ => {
                    let _ = input.handle(&key);
                    self.mode = Mode::Edit(index, input);
                }
            },
            Mode::Choose(choose) => self.choose_key(key, choose, o, &mut outcome),
            Mode::Browse => {
                self.notice = None;
                let len = o.imports.len();
                let current = self.state.selected().unwrap_or(0);
                match key.code {
                    KeyCode::Esc | KeyCode::Char('q') => outcome.close = true,
                    KeyCode::Up | KeyCode::Char('k') => self.select(current.saturating_sub(1), len),
                    KeyCode::Down | KeyCode::Char('j') => self.select(current + 1, len),
                    KeyCode::Home | KeyCode::Char('g') => self.select(0, len),
                    KeyCode::End | KeyCode::Char('G') => self.select(len, len),
                    KeyCode::Char('a') => self.mode = Mode::Add(Input::new("")),
                    KeyCode::Enter | KeyCode::Char('e') => {
                        if let Some(source) = o.imports.get(current) {
                            self.mode = Mode::Edit(current, Input::new(&source.to_line()));
                        }
                    }
                    KeyCode::Char('d') | KeyCode::Delete => {
                        if current < len {
                            o.imports.remove(current);
                            self.select(current, len - 1);
                            outcome.changed = true;
                        }
                    }
                    KeyCode::Char('t') => self.start_test(o.imports.get(current).cloned()),
                    KeyCode::Char('c') => {
                        if let Some(source) = o.imports.get(current).cloned() {
                            self.start_choose(current, source);
                        }
                    }
                    _ => {}
                }
            }
        }
        outcome
    }

    fn select(&mut self, index: usize, len: usize) {
        self.state.select(if len == 0 { None } else { Some(index.min(len - 1)) });
    }

    /// Reads and parses the source in the background and reports what it holds.
    fn start_test(&mut self, source: Option<ImportSource>) {
        let Some(source) = source else { return };
        let (sender, receiver) = mpsc::channel();
        self.test = Some(receiver);
        self.notice = Some(t!("Testing {url} ...", url = source.display()));
        let handle = self.handle.clone();
        std::thread::spawn(move || {
            let result = handle.block_on(async {
                let bytes = import::fetch(&source).await?;
                let imported = import::parse_xmltv(&import::into_text(bytes)?)?;
                Ok::<_, String>((imported.channels.len(), imported.programmes.len()))
            });
            let _ = sender.send(result);
        });
    }

    /// Reads the channels of the source in the background, then lets the user pick.
    fn start_choose(&mut self, index: usize, source: ImportSource) {
        let (sender, receiver) = mpsc::channel();
        let handle = self.handle.clone();
        let url = source.display();
        let before: HashSet<String> = source.only.iter().cloned().collect();
        std::thread::spawn(move || {
            let result = handle.block_on(async {
                let bytes = import::fetch(&source).await?;
                // the programmes are not needed here, so none are kept
                let imported = import::parse_xmltv_with(&import::into_text(bytes)?, &|_, _| false)?;
                Ok::<_, String>(imported.channels.into_iter().map(|c| (c.id, c.name)).collect::<Channels>())
            });
            let _ = sender.send(result);
        });
        self.mode = Mode::Choose(Box::new(Choose {
            index,
            url,
            state: ListState::default(),
            items: Vec::new(),
            checked: HashSet::new(),
            before,
            filter: String::new(),
            typing: None,
            loading: Some(receiver),
        }));
    }

    fn choose_key(&mut self, key: KeyEvent, mut c: Box<Choose>, o: &mut Options, outcome: &mut Outcome) {
        // still reading the file: only Esc does anything
        if c.loading.is_some() {
            if key.code != KeyCode::Esc {
                self.mode = Mode::Choose(c);
            }
            return;
        }

        // typing the filter
        if let Some(mut input) = c.typing.take() {
            match key.code {
                KeyCode::Esc => {}
                KeyCode::Enter => {
                    c.filter = input.value();
                    c.select(0);
                }
                _ => {
                    let _ = input.handle(&key);
                    c.typing = Some(input);
                }
            }
            self.mode = Mode::Choose(c);
            return;
        }

        let visible = c.visible();
        let current = c.state.selected().unwrap_or(0);
        match key.code {
            KeyCode::Esc => return, // nothing changed
            KeyCode::Up | KeyCode::Char('k') => c.select(current.saturating_sub(1)),
            KeyCode::Down | KeyCode::Char('j') => c.select(current + 1),
            KeyCode::PageUp => c.select(current.saturating_sub(10)),
            KeyCode::PageDown => c.select(current + 10),
            KeyCode::Home | KeyCode::Char('g') => c.select(0),
            KeyCode::End | KeyCode::Char('G') => c.select(visible.len()),
            KeyCode::Char(' ') => {
                if let Some(&i) = visible.get(current) {
                    let id = c.items[i].0.clone();
                    if !c.checked.remove(&id) {
                        c.checked.insert(id);
                    }
                }
            }
            KeyCode::Char('a') => {
                for &i in &visible {
                    c.checked.insert(c.items[i].0.clone());
                }
            }
            KeyCode::Char('n') => {
                for &i in &visible {
                    c.checked.remove(&c.items[i].0);
                }
            }
            KeyCode::Char('/') => c.typing = Some(Input::new(&c.filter)),
            KeyCode::Enter => {
                if c.checked.is_empty() {
                    self.notice = Some(t!("Pick at least one channel (or delete the source).").to_string());
                } else {
                    // all of them: no restriction
                    let only: Vec<String> = if c.checked.len() >= c.items.len() {
                        Vec::new()
                    } else {
                        c.items.iter().filter(|(id, _)| c.checked.contains(id)).map(|(id, _)| id.clone()).collect()
                    };
                    if let Some(slot) = o.imports.get_mut(c.index) {
                        slot.only = only;
                        outcome.changed = true;
                    }
                    return;
                }
            }
            _ => {}
        }
        self.mode = Mode::Choose(c);
    }

    pub fn draw(&mut self, f: &mut Frame, area: Rect, o: &Options) {
        if let Mode::Choose(choose) = &mut self.mode {
            draw_choose(f, area, choose, self.notice.as_deref());
            return;
        }

        let [list_area, info_area] = Layout::vertical([Constraint::Min(4), Constraint::Length(6)]).areas(area);

        let width = list_area.width.saturating_sub(4) as usize;
        let items: Vec<ListItem<'static>> = o
            .imports
            .iter()
            .map(|source| {
                let mut line = source.display();
                if let Some(key) = &source.key {
                    line.push_str(&format!("  key={key}"));
                }
                if source.insecure {
                    line.push_str("  insecure");
                }
                if !source.only.is_empty() {
                    line.push_str(&format!("  {}", t!("{count} channels chosen", count = source.only.len())));
                }
                ListItem::new(fit(&line, width))
            })
            .collect();

        let block = Block::bordered()
            .title(format!(" {} ", t!("Import XMLTV sources ({count})", count = o.imports.len())))
            .border_style(border_style(true));
        if items.is_empty() {
            f.render_widget(
                Paragraph::new(t!("No sources yet. Press a to add one.")).wrap(Wrap { trim: false }).block(block),
                list_area,
            );
        } else {
            let list = List::new(items).block(block).highlight_style(selected_style()).highlight_symbol("▸ ");
            f.render_stateful_widget(list, list_area, &mut self.state);
        }

        let mut lines = vec![
            Line::styled(
                t!("Addresses: http(s)://, dav(s)://, ftp(s)://, sftp://, smb://, nfs://, file:// or a path. .gz is unpacked."),
                Style::new().fg(Color::DarkGray),
            ),
            Line::styled(
                t!("A user name and password go in the address: ftp://user:password@host/epg.xml"),
                Style::new().fg(Color::DarkGray),
            ),
            Line::styled(
                t!("The programmes are added to the guide: where a channel is already in it, only days it does not cover."),
                Style::new().fg(Color::DarkGray),
            ),
        ];
        if let Some(notice) = &self.notice {
            lines.push(Line::styled(notice.clone(), Style::new().fg(Color::Yellow)));
        }
        f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }).block(Block::bordered()), info_area);

        let prompt = match &self.mode {
            Mode::Add(input) => Some((t!("Add a source"), input)),
            Mode::Edit(_, input) => Some((t!("Edit the source"), input)),
            _ => None,
        };
        if let Some((title, input)) = prompt {
            let popup = centered(area, area.width.saturating_sub(4).min(100), 4);
            f.render_widget(Clear, popup);
            let block = Block::bordered().title(format!(" {title} ")).border_style(Style::new().fg(Color::Yellow));
            let inner = block.inner(popup);
            f.render_widget(block, popup);
            f.render_widget(Paragraph::new(Line::from(input.spans(inner.width.saturating_sub(1) as usize))), inner);
        }
    }
}

/// The channels of a source with a check box each.
fn draw_choose(f: &mut Frame, area: Rect, c: &mut Choose, notice: Option<&str>) {
    let [list_area, info_area] = Layout::vertical([Constraint::Min(4), Constraint::Length(4)]).areas(area);

    if c.loading.is_some() {
        f.render_widget(
            Paragraph::new(t!("Loading the channels of {url} ...", url = c.url))
                .wrap(Wrap { trim: false })
                .block(Block::bordered().border_style(border_style(true))),
            list_area,
        );
        return;
    }

    let visible = c.visible();
    let width = list_area.width.saturating_sub(8) as usize;
    let items: Vec<ListItem<'static>> = visible
        .iter()
        .map(|&i| {
            let (id, name) = &c.items[i];
            let mark = if c.checked.contains(id) { "[x]" } else { "[ ]" };
            ListItem::new(fit(&format!("{mark} {name}  ({id})"), width))
        })
        .collect();
    let title = t!("Channels of {url}: {picked} of {total} picked", url = c.url, picked = c.checked.len(), total = c.items.len());
    let list = List::new(items)
        .block(Block::bordered().title(format!(" {title} ")).border_style(border_style(true)))
        .highlight_style(selected_style())
        .highlight_symbol("▸ ");
    f.render_stateful_widget(list, list_area, &mut c.state);

    let mut lines = vec![Line::styled(
        if c.filter.is_empty() { String::new() } else { t!("Filter: {text}", text = c.filter) },
        Style::new().fg(Color::DarkGray),
    )];
    if let Some(notice) = notice {
        lines.push(Line::styled(notice.to_string(), Style::new().fg(Color::Yellow)));
    }
    f.render_widget(Paragraph::new(lines).block(Block::bordered()), info_area);

    if let Some(input) = &c.typing {
        let popup = centered(area, area.width.saturating_sub(4).min(60), 4);
        f.render_widget(Clear, popup);
        let block = Block::bordered().title(format!(" {} ", t!("Filter"))).border_style(Style::new().fg(Color::Yellow));
        let inner = block.inner(popup);
        f.render_widget(block, popup);
        f.render_widget(Paragraph::new(Line::from(input.spans(inner.width.saturating_sub(1) as usize))), inner);
    }
}
