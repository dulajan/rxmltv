//! The editor for the combined channels (Settings > Combined channels): channels that share one station are written as one.

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style};
use ratatui::text::Line;
use ratatui::widgets::{Block, Clear, List, ListItem, ListState, Paragraph, Wrap};
use ratatui::Frame;

use super::input::Input;
use super::picker::Outcome;
use super::{border_style, centered, fit, selected_style};
use crate::combine::Combine;
use crate::t;
use crate::Options;

enum Mode {
    Browse,
    /// Typing a new combination.
    Add(Input),
    /// Typing the new text of the combination at this position.
    Edit(usize, Input),
}

pub struct CombineEditor {
    state: ListState,
    mode: Mode,
    notice: Option<String>,
}

impl CombineEditor {
    pub fn open(o: &Options) -> Self {
        let mut state = ListState::default();
        if !o.combines.is_empty() {
            state.select(Some(0));
        }
        CombineEditor { state, mode: Mode::Browse, notice: None }
    }

    pub fn hints(&self) -> &'static str {
        match self.mode {
            Mode::Browse => t!("↑↓ move · a add · e/Enter edit · d delete · Esc close"),
            Mode::Add(_) | Mode::Edit(..) => t!("type the channels separated by commas, then | and a name · Enter accept · Esc cancel"),
        }
    }

    pub fn on_key(&mut self, key: KeyEvent, o: &mut Options) -> Outcome {
        let mut outcome = Outcome { changed: false, close: false };
        match std::mem::replace(&mut self.mode, Mode::Browse) {
            Mode::Add(mut input) => match key.code {
                KeyCode::Esc => {}
                KeyCode::Enter => match Combine::parse(&input.value()) {
                    Ok(combine) => {
                        o.combines.push(combine);
                        self.state.select(Some(o.combines.len() - 1));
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
                KeyCode::Enter => match Combine::parse(&input.value()) {
                    Ok(combine) => {
                        if let Some(slot) = o.combines.get_mut(index) {
                            *slot = combine;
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
                let len = o.combines.len();
                let current = self.state.selected().unwrap_or(0);
                match key.code {
                    KeyCode::Esc | KeyCode::Char('q') => outcome.close = true,
                    KeyCode::Up | KeyCode::Char('k') => self.select(current.saturating_sub(1), len),
                    KeyCode::Down | KeyCode::Char('j') => self.select(current + 1, len),
                    KeyCode::Home | KeyCode::Char('g') => self.select(0, len),
                    KeyCode::End | KeyCode::Char('G') => self.select(len, len),
                    KeyCode::Char('a') => self.mode = Mode::Add(Input::new("")),
                    KeyCode::Enter | KeyCode::Char('e') => {
                        if let Some(combine) = o.combines.get(current) {
                            self.mode = Mode::Edit(current, Input::new(&combine.to_line()));
                        }
                    }
                    KeyCode::Char('d') | KeyCode::Delete => {
                        if current < len {
                            o.combines.remove(current);
                            self.select(current, len - 1);
                            outcome.changed = true;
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

    pub fn draw(&mut self, f: &mut Frame, area: Rect, o: &Options) {
        let [list_area, info_area] = Layout::vertical([Constraint::Min(4), Constraint::Length(6)]).areas(area);

        let width = list_area.width.saturating_sub(4) as usize;
        let items: Vec<ListItem<'static>> = o.combines.iter().map(|c| ListItem::new(fit(&c.to_line(), width))).collect();
        let block = Block::bordered()
            .title(format!(" {} ", t!("Combined channels ({count})", count = o.combines.len())))
            .border_style(border_style(true));
        if items.is_empty() {
            f.render_widget(
                Paragraph::new(t!("No combinations yet. Press a to add one.")).wrap(Wrap { trim: false }).block(block),
                list_area,
            );
        } else {
            let list = List::new(items).block(block).highlight_style(selected_style()).highlight_symbol("▸ ");
            f.render_stateful_widget(list, list_area, &mut self.state);
        }

        let mut lines = vec![
            Line::styled(
                t!("Channels that share one station (ČT :D by day, ČT art at night) are written as one channel."),
                Style::new().fg(Color::DarkGray),
            ),
            Line::styled(
                t!("Each channel by XMLTV id, id or name; after | the name of the combined channel. Example: ČT :D, ČT art | ČT :D / ČT art"),
                Style::new().fg(Color::DarkGray),
            ),
            Line::styled(
                t!("The first channel keeps its id and logo. The other channels are downloaded with it."),
                Style::new().fg(Color::DarkGray),
            ),
        ];
        if let Some(notice) = &self.notice {
            lines.push(Line::styled(notice.clone(), Style::new().fg(Color::Yellow)));
        }
        f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }).block(Block::bordered()), info_area);

        let prompt = match &self.mode {
            Mode::Add(input) => Some((t!("Add a combination"), input)),
            Mode::Edit(_, input) => Some((t!("Edit the combination"), input)),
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
