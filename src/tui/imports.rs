//! The editor for the list of XMLTV sources to import (Settings > Import XMLTV sources).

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

enum Mode {
    Browse,
    /// Typing a new source.
    Add(Input),
    /// Typing the new text of the source at this position.
    Edit(usize, Input),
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
            Mode::Browse => t!("↑↓ move · a add · e/Enter edit · d delete · t test the source · Esc close"),
            Mode::Add(_) | Mode::Edit(..) => {
                t!("type the address, then key=PATH or insecure if needed · Enter accept · Esc cancel")
            }
        }
    }

    /// Picks up the result of a test.
    pub fn tick(&mut self) {
        let Some(receiver) = &self.test else { return };
        if let Ok(result) = receiver.try_recv() {
            self.notice = Some(match result {
                Ok((channels, programmes)) => {
                    t!("The source works: {channels} channels, {programmes} programmes.", channels = channels, programmes = programmes)
                }
                Err(e) => t!("The source failed: {error}", error = e),
            });
            self.test = None;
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

    pub fn draw(&mut self, f: &mut Frame, area: Rect, o: &Options) {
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
            Mode::Browse => None,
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
