//! Two-pane Ratatui renderer for `anime-levisione`.

use anime_levisione_core::model::{Anime, ProviderId};
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, BorderType, Clear, List, ListItem, ListState, Paragraph, Wrap};
use unicode_width::UnicodeWidthStr;

use crate::app::{self, App, Focus, Modal, SettingRow, Tab};
use crate::events::AudioTarget;
use crate::input::Input;

const ACTIVE: Color = Color::Green;
const MUTED: Color = Color::DarkGray;
const ACCENT: Color = Color::Cyan;
const SELECTED: Color = Color::Rgb(20, 25, 155);
const SPINNER: [&str; 4] = ["|", "/", "-", "\\"];

fn dim(text: impl Into<String>) -> Span<'static> {
    Span::styled(text.into(), Style::default().fg(MUTED))
}

fn accent(text: impl Into<String>) -> Span<'static> {
    Span::styled(text.into(), Style::default().fg(ACCENT))
}

fn panel(title: Line<'static>, active: bool) -> Block<'static> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .title(title)
        .border_style(Style::default().fg(if active { ACTIVE } else { Color::Gray }))
}

fn count_footer(index: Option<usize>, count: usize) -> Line<'static> {
    Line::from(format!(
        "{} of {}",
        index.map_or(0, |i| (i + 1).min(count)),
        count
    ))
    .alignment(Alignment::Right)
}

fn selected_style(active: bool) -> Style {
    Style::default()
        .bg(if active { SELECTED } else { Color::DarkGray })
        .fg(Color::White)
}

fn format_time(seconds: f64) -> String {
    let seconds = seconds.max(0.0) as u64;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// Render the full TUI frame and update mouse hit regions.
pub fn draw(frame: &mut Frame, app: &mut App) {
    app.hit_regions = Default::default();
    let area = frame.area();
    if area.width == 0 || area.height == 0 {
        return;
    }

    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .split(area);

    draw_top_bar(frame, app, rows[0]);
    draw_main(frame, app, rows[1]);
    draw_status_bar(frame, app, rows[2]);
    draw_footer(frame, app, rows[3]);

    if let Some(modal) = app.modal {
        draw_modal(frame, app, modal);
    }
}

fn draw_top_bar(frame: &mut Frame, app: &mut App, area: Rect) {
    app.hit_regions.search_bar = area;
    let focused = app.focus == Focus::Search;

    // Build right-aligned status + filters metadata.
    let mut right_spans = Vec::new();
    for id in ProviderId::ALL {
        let status = app.search.statuses.iter().find(|s| s.provider == id);
        let (label, color) = match status {
            Some(s) if s.pending => (
                format!("{} {} ", id.short(), SPINNER[app.tick / 3 % 4]),
                Color::Yellow,
            ),
            Some(s) if s.error.is_some() => (format!("{} ! ", id.short()), Color::Red),
            Some(s) => (format!("{} {} ", id.short(), s.count), ACTIVE),
            None => (format!("{} ", id.short()), MUTED),
        };
        right_spans.push(Span::styled(label, Style::default().fg(color)));
    }
    if app.search.pending.is_some() {
        right_spans.push(dim("typing… "));
    }
    right_spans.push(dim("│ p:"));
    right_spans.push(accent(
        app.search
            .provider_filter
            .map_or("All".to_string(), |p| p.short().to_string()),
    ));
    right_spans.push(dim(" a:"));
    right_spans.push(accent(app.search.audio_filter.label()));
    if app.demo {
        right_spans.push(Span::styled(" DEMO", Style::default().fg(Color::Yellow)));
    } else if app.config.private {
        right_spans.push(Span::styled(" PRIVATE", Style::default().fg(Color::Yellow)));
    }

    let right_line = Line::from(right_spans);
    let right_width = right_line.width() as u16;
    let show_right = area.width > right_width + 20;
    let (search_area, meta_area) = if show_right {
        let cols = Layout::horizontal([Constraint::Min(16), Constraint::Length(right_width + 1)])
            .split(area);
        (cols[0], Some(cols[1]))
    } else {
        (area, None)
    };

    let prefix = if focused { "Search> " } else { "/ " };
    let prefix_width = prefix.width();
    let query_span = if app.search.query.value.is_empty() && !focused {
        dim("Search anime…")
    } else {
        Span::raw(app.search.query.value.clone())
    };
    let available = (search_area.width as usize).saturating_sub(prefix_width);
    let scroll = app
        .search
        .query
        .column()
        .saturating_sub(available.saturating_sub(1));
    let prefix_style = Style::default()
        .fg(if focused { ACTIVE } else { ACCENT })
        .add_modifier(if focused {
            Modifier::BOLD
        } else {
            Modifier::empty()
        });
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(prefix, prefix_style),
            query_span,
        ]))
        .scroll((0, scroll.min(u16::MAX as usize) as u16)),
        search_area,
    );
    if let Some(meta_area) = meta_area {
        frame.render_widget(
            Paragraph::new(right_line).alignment(Alignment::Right),
            meta_area,
        );
    }

    if focused && app.modal.is_none() && available > 0 {
        let cursor_col = app
            .search
            .query
            .column()
            .saturating_sub(scroll)
            .min(available.saturating_sub(1));
        frame.set_cursor_position((
            search_area.x + prefix_width as u16 + cursor_col as u16,
            area.y,
        ));
    }
}

fn draw_main(frame: &mut Frame, app: &mut App, area: Rect) {
    if area.width < 64 {
        match app.focus {
            Focus::Episodes | Focus::EpisodeFilter => draw_right_pane(frame, app, area),
            Focus::Search | Focus::Titles => draw_titles_pane(frame, app, area),
        }
        return;
    }

    let left_pct = if area.width >= 110 { 40 } else { 44 };
    let cols = Layout::horizontal([Constraint::Percentage(left_pct), Constraint::Min(24)])
        .spacing(1)
        .split(area);
    draw_titles_pane(frame, app, cols[0]);
    draw_right_pane(frame, app, cols[1]);
}

fn draw_titles_pane(frame: &mut Frame, app: &mut App, area: Rect) {
    let active = app.focus == Focus::Titles;
    let has_query = app.has_query();

    // Render clickable tab headers inside the block title.
    let mut tab_spans = Vec::new();
    let mut cursor_x = area.x + 1;
    for (idx, tab) in Tab::ALL.into_iter().enumerate() {
        if idx > 0 {
            tab_spans.push(Span::raw(" "));
            cursor_x = cursor_x.saturating_add(1);
        }
        let selected = app.tab == tab;
        let text = if selected {
            format!("[{}] {}", tab.shortcut(), tab.label(has_query))
        } else {
            format!("{} {}", tab.shortcut(), tab.label(has_query))
        };
        let width = text.width() as u16;
        let rect = Rect::new(
            cursor_x,
            area.y,
            width.min(area.right().saturating_sub(cursor_x)),
            1,
        );
        app.hit_regions.tabs.push((tab, rect));
        cursor_x = cursor_x.saturating_add(width);

        let style = if selected {
            Style::default()
                .fg(if active { ACTIVE } else { Color::White })
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(MUTED)
        };
        tab_spans.push(Span::styled(text, style));
    }

    let visible = app.visible_titles();
    let block = panel(Line::from(tab_spans), active)
        .title_bottom(count_footer(app.titles_state().selected(), visible.len()));
    let inner = block.inner(area);
    app.hit_regions.titles = inner;

    if visible.is_empty() {
        frame.render_widget(block, area);
        let message = empty_titles_message(app);
        frame.render_widget(
            Paragraph::new(message)
                .style(Style::default().fg(MUTED))
                .wrap(Wrap { trim: false }),
            inner,
        );
        return;
    }

    let items: Vec<ListItem<'static>> =
        visible.iter().map(|anime| title_item(app, anime)).collect();
    let list = List::new(items)
        .block(block)
        .highlight_style(selected_style(active))
        .highlight_symbol("");
    frame.render_stateful_widget(list, area, app.titles_state_mut());
    app.hit_regions.titles_offset = app.titles_state().offset();
}

fn empty_titles_message(app: &App) -> &'static str {
    match app.tab {
        Tab::Discover => {
            if app.search.pending.is_some() || app.search.statuses.iter().any(|s| s.pending) {
                "Searching sources…\nYou can keep typing."
            } else if app.search.statuses.iter().any(|s| s.error.is_some()) {
                "A source is unavailable.\n! diagnostics · r retry\np switch provider"
            } else if app.has_query() {
                "No matching anime.\n\nTry a shorter title or another spelling.\np / a clear filters · Esc clears search."
            } else {
                "No titles loaded yet.\nPress / to search or r to refresh."
            }
        }
        Tab::Continue => "Watched and in-progress anime appear here.",
        Tab::Watchlist => "Press w on any title to save it here.",
        Tab::Offline => "Press d on any episode to download it for offline playback.",
    }
}

fn title_item(app: &App, anime: &Anime) -> ListItem<'static> {
    if app.tab == Tab::Continue {
        let entry = app
            .library
            .history
            .iter()
            .find(|h| h.anime.key() == anime.key());
        let ep_label = entry.map_or("?", |h| h.last_episode.as_str());
        let resume = entry
            .and_then(|h| h.progress.get(&h.last_episode))
            .filter(|p| !p.completed && p.seconds > 0.0)
            .map(|p| format!(" · {}", format_time(p.seconds)))
            .unwrap_or_default();
        return ListItem::new(Line::from(vec![
            accent(format!(" Ep {ep_label} ")),
            Span::raw(anime.title.clone()),
            dim(resume),
        ]));
    }
    let saved = app.library.bookmarked(anime);
    ListItem::new(Line::from(vec![
        Span::styled(
            if saved { "* " } else { "  " },
            Style::default().fg(Color::Yellow),
        ),
        Span::styled(
            format!("{} ", anime.provider.short()),
            Style::default().fg(if anime.provider == ProviderId::AnimeWorld {
                ACCENT
            } else {
                Color::Magenta
            }),
        ),
        Span::raw(anime.title.clone()),
        dim(if anime.dub { " [ITA]" } else { "" }),
    ]))
}

fn draw_right_pane(frame: &mut Frame, app: &mut App, area: Rect) {
    let focused = matches!(app.focus, Focus::Episodes | Focus::EpisodeFilter);
    let selected = app.selected_anime();
    let episodes = app.visible_episodes();

    let header_title = match (&selected, app.episode_filter.value.is_empty()) {
        (Some(anime), true) => format!(" {} ", anime.title),
        (Some(anime), false) => {
            format!(" {} · filter: {} ", anime.title, app.episode_filter.value)
        }
        (None, _) => " Episodes ".into(),
    };
    let title_style = Style::default()
        .fg(if focused { ACTIVE } else { Color::Reset })
        .add_modifier(Modifier::BOLD);
    let block = panel(Line::from(Span::styled(header_title, title_style)), focused)
        .title_bottom(count_footer(app.episodes_state.selected(), episodes.len()));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let Some(selected) = selected else {
        let welcome = vec![
            Line::from(Span::styled(
                "anime-levisione",
                Style::default().fg(ACTIVE).add_modifier(Modifier::BOLD),
            )),
            Line::from("Anime, without leaving your terminal."),
            Line::from(""),
            Line::from(vec![accent("/ "), Span::raw("Search providers")]),
            Line::from(vec![
                accent("1-4 "),
                Span::raw("Discover · Continue · Watchlist · Offline"),
            ]),
            Line::from(vec![
                accent("h/l "),
                Span::raw("Switch Titles ↔ Episodes · Enter to play"),
            ]),
            Line::from(vec![
                accent(", "),
                Span::raw("Settings & Telegram sync · ? all shortcuts"),
            ]),
        ];
        frame.render_widget(Paragraph::new(welcome).wrap(Wrap { trim: false }), inner);
        return;
    };

    let anime = app.detail().map_or(&selected, |(a, _)| a).clone();
    let header_height = if inner.height >= 12 {
        5
    } else if inner.height >= 7 {
        3
    } else {
        0
    };

    let (header_area, episodes_area) = if header_height > 0 {
        let split =
            Layout::vertical([Constraint::Length(header_height), Constraint::Min(1)]).split(inner);
        (Some(split[0]), split[1])
    } else {
        (None, inner)
    };

    if let Some(header_area) = header_area {
        draw_details_header(frame, app, &anime, header_area);
    }

    app.hit_regions.episodes = episodes_area;
    if episodes.is_empty() {
        let message = if let Some(error) = &app.detail_error {
            format!("{error}\n\nPress r to retry or p to switch provider.")
        } else if app.detail_loading {
            "Loading episodes…".into()
        } else if !app.episode_filter.value.is_empty() {
            "No matching episodes. Press Esc to clear filter.".into()
        } else {
            "No episodes available.".into()
        };
        frame.render_widget(
            Paragraph::new(message)
                .style(Style::default().fg(MUTED))
                .wrap(Wrap { trim: false }),
            episodes_area,
        );
        return;
    }

    let items: Vec<ListItem<'static>> = episodes
        .iter()
        .map(|episode| {
            let progress = app.library.progress(&anime, episode);
            let (marker, color) = if progress.is_some_and(|p| p.completed) {
                ("+", ACTIVE)
            } else if progress.is_some_and(|p| p.seconds > 0.0) {
                (">", Color::Yellow)
            } else {
                (" ", MUTED)
            };
            let is_offline = app
                .offline
                .iter()
                .any(|o| o.anime.key() == anime.key() && o.episode.number == episode.number);
            ListItem::new(Line::from(vec![
                Span::styled(format!(" {marker} "), Style::default().fg(color)),
                Span::raw(episode.label()),
                progress
                    .filter(|p| !p.completed && p.seconds > 0.0)
                    .map_or_else(
                        || dim(""),
                        |p| accent(format!("  resume {}", format_time(p.seconds))),
                    ),
                Span::styled(
                    if is_offline { "  [offline]" } else { "" },
                    Style::default().fg(ACTIVE),
                ),
            ]))
        })
        .collect();

    frame.render_stateful_widget(
        List::new(items).highlight_style(selected_style(focused)),
        episodes_area,
        &mut app.episodes_state,
    );
    app.hit_regions.episodes_offset = app.episodes_state.offset();
}

fn draw_details_header(frame: &mut Frame, app: &App, anime: &Anime, area: Rect) {
    let mut meta_spans = vec![
        accent(anime.provider.to_string()),
        dim(" · "),
        Span::raw(anime.audio()),
    ];
    if !anime.kind.is_empty() {
        meta_spans.push(dim(" · "));
        meta_spans.push(Span::raw(anime.kind.clone()));
    }
    if !anime.year.is_empty() {
        meta_spans.push(dim(" · "));
        meta_spans.push(Span::raw(anime.year.clone()));
    }
    if anime.episodes > 0 {
        meta_spans.push(dim(format!(" · {} eps", anime.episodes)));
    }
    if !anime.score.is_empty() {
        meta_spans.push(Span::styled(
            format!(" · ★ {}", anime.score),
            Style::default().fg(Color::Yellow),
        ));
    }
    if app.library.bookmarked(anime) {
        meta_spans.push(Span::styled(
            " · * watchlist",
            Style::default().fg(Color::Yellow),
        ));
    }

    let mut lines = vec![Line::from(meta_spans)];
    if area.height >= 4 {
        let synopsis = if anime.synopsis.is_empty() {
            "No synopsis supplied by this source. (i: details)".to_string()
        } else {
            anime.synopsis.clone()
        };
        lines.push(Line::from(Span::styled(
            synopsis,
            Style::default().fg(Color::Gray),
        )));
    }

    // Reserve the last row of the header for a clean divider line.
    let content_height = area.height.saturating_sub(1);
    if content_height > 0 {
        frame.render_widget(
            Paragraph::new(Text::from(lines)).wrap(Wrap { trim: true }),
            Rect {
                height: content_height,
                ..area
            },
        );
    }

    let divider_y = area.y + content_height;
    let divider_label = if app.focus == Focus::EpisodeFilter {
        format!("─ Filter: {} ", app.episode_filter.value)
    } else if !anime.synopsis.is_empty() {
        "─ Episodes (i: full synopsis · f: filter · A: pick audio) ".into()
    } else {
        "─ Episodes (f: filter · A: pick audio) ".into()
    };
    let fill = (area.width as usize).saturating_sub(divider_label.width());
    let divider = format!("{divider_label}{}", "─".repeat(fill));
    frame.render_widget(
        Paragraph::new(Span::styled(divider, Style::default().fg(MUTED))),
        Rect::new(area.x, divider_y, area.width, 1),
    );
}

fn draw_status_bar(frame: &mut Frame, app: &App, area: Rect) {
    let mut spans = Vec::new();
    if app.playback.active {
        spans.push(accent("▶ "));
        spans.push(Span::raw(app.playback.label.clone()));
    }
    if app.download.active {
        if !spans.is_empty() {
            spans.push(dim("  │  "));
        }
        let progress = if app.download.progress.is_empty() {
            "resolving…".to_string()
        } else {
            app.download.progress.clone()
        };
        let queued = if app.download.queue.is_empty() {
            String::new()
        } else {
            format!(" (+{} queued)", app.download.queue.len())
        };
        spans.push(accent(format!(
            "{} ↓ {} · {progress}{queued}",
            SPINNER[app.tick / 3 % 4],
            app.download.label
        )));
    }
    if let Some(notice) = app.latest_notice() {
        if !spans.is_empty() {
            spans.push(dim("  │  "));
        }
        spans.push(Span::styled(
            notice.text.clone(),
            Style::default().fg(if notice.error {
                Color::Red
            } else {
                Color::Reset
            }),
        ));
    }

    if let Some((version, _)) = &app.update {
        let badge = format!(" [v{version} available]");
        let badge_width = badge.width() as u16;
        if area.width > badge_width + 12 {
            let cols = Layout::horizontal([Constraint::Min(10), Constraint::Length(badge_width)])
                .split(area);
            frame.render_widget(Paragraph::new(Line::from(spans)), cols[0]);
            frame.render_widget(
                Paragraph::new(Span::styled(badge, Style::default().fg(ACCENT)))
                    .alignment(Alignment::Right),
                cols[1],
            );
            return;
        }
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_footer(frame: &mut Frame, app: &App, area: Rect) {
    let help = match app.focus {
        Focus::Search => {
            "Type to search | Enter: submit | ↑/↓: history | Esc: browse | Ctrl+u: clear"
        }
        Focus::EpisodeFilter => "Filter episodes: type | Enter/Esc: done | Ctrl+u: clear",
        Focus::Episodes => {
            "Enter: play | A: pick audio | s: restart | n/N: next/prev | m: watched | d: download | f: filter | h: titles"
        }
        Focus::Titles => {
            "/ search | 1-4 tabs | h/l panes | Enter: open/resume | w: watchlist | i: synopsis | , settings | ! logs | ? help | q quit"
        }
    };
    frame.render_widget(
        Paragraph::new(help).style(Style::default().fg(Color::Magenta)),
        area,
    );
}

fn draw_modal(frame: &mut Frame, app: &mut App, modal: Modal) {
    let outer = frame.area();
    let width = outer.width.saturating_sub(6).min(88);
    let height = match modal {
        Modal::Quit => 7,
        Modal::Login => 13,
        Modal::ConnectionKey => 16,
        Modal::Settings => 22,
        Modal::Diagnostics => 22,
        Modal::Synopsis => 22,
        Modal::Help => 26,
        Modal::Audio => app
            .audio_prompt
            .as_ref()
            .map_or(8, |prompt| prompt.tracks.len() as u16 + 6)
            .clamp(8, 20),
    }
    .min(outer.height.saturating_sub(2));
    if width < 10 || height < 4 {
        return;
    }
    let area = Rect::new(
        outer.x + (outer.width - width) / 2,
        outer.y + (outer.height - height) / 2,
        width,
        height,
    );
    frame.render_widget(Clear, area);

    let audio_for_download = app
        .audio_prompt
        .as_ref()
        .is_some_and(|prompt| prompt.target == AudioTarget::Download);
    let title = match modal {
        Modal::Help => "Keybindings & about · Esc to close",
        Modal::Settings => "Settings · j/k move · Enter toggle · Esc close",
        Modal::Diagnostics => "Diagnostics & notice history · Esc to close",
        Modal::Synopsis => "Anime details · j/k scroll · Esc to close",
        Modal::Login => "Telegram sync · Tab field · Enter connect · Esc cancel",
        Modal::ConnectionKey => "Secret connection key · Esc close and hide",
        Modal::Quit => "Quit anime-levisione?",
        Modal::Audio if audio_for_download => {
            "Choose download audio · ↑/↓ select · Enter download · Esc cancel"
        }
        Modal::Audio => "Choose audio language · ↑/↓ select · Enter play · Esc cancel",
    };
    let block = panel(
        Line::from(Span::styled(
            title,
            Style::default().fg(ACTIVE).add_modifier(Modifier::BOLD),
        )),
        true,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);

    match modal {
        Modal::Audio => draw_audio_modal(frame, app, inner, audio_for_download),
        Modal::Login => draw_login_modal(frame, app, inner),
        Modal::Settings => draw_settings_modal(frame, app, inner),
        Modal::Synopsis => draw_synopsis_modal(frame, app, inner),
        Modal::ConnectionKey => {
            frame.render_widget(
                Paragraph::new(format!(
                    "SECRET: grants access to your bot and library. Save it privately.\nPaste this key on your other devices (Telegram login):\n\n{}\n\nYou can also retrieve it with `anime-levisione account`.\nNever post it in the bot chat or share it publicly.",
                    app.sync.connection_key
                ))
                .wrap(Wrap { trim: false }),
                inner,
            );
        }
        Modal::Diagnostics => draw_diagnostics_modal(frame, app, inner),
        Modal::Help => draw_help_modal(frame, app, inner),
        Modal::Quit => {
            let lines = vec![
                Line::from("A player or download is still running."),
                Line::from("Stop active jobs and exit?"),
                Line::from(""),
                Line::from(accent("y: stop and quit    n / Esc: keep watching")),
            ];
            frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
        }
    }
}

fn draw_audio_modal(frame: &mut Frame, app: &mut App, inner: Rect, for_download: bool) {
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .split(inner);
    let header = if for_download {
        format!("{} · saving to {}", app.download.label, app.download.target)
    } else {
        app.playback.label.clone()
    };
    frame.render_widget(Paragraph::new(header), rows[0]);
    if let Some(prompt) = app.audio_prompt.as_mut() {
        let items: Vec<ListItem<'static>> = prompt
            .tracks
            .iter()
            .map(|track| {
                ListItem::new(Line::from(vec![
                    Span::raw(track.label.clone()),
                    dim(track
                        .language
                        .as_ref()
                        .map_or(String::new(), |language| format!(" ({language})"))),
                    dim(if track.default { " · default" } else { "" }),
                ]))
            })
            .collect();
        frame.render_stateful_widget(
            List::new(items)
                .highlight_symbol("> ")
                .highlight_style(selected_style(true)),
            rows[1],
            &mut prompt.state,
        );
        for row in 0..rows[1].height {
            let index = prompt.state.offset() + usize::from(row);
            if index < prompt.tracks.len() {
                app.hit_regions.audio_rows.push((
                    Rect::new(rows[1].x, rows[1].y + row, rows[1].width, 1),
                    index,
                ));
            }
        }
    }
    frame.render_widget(
        Paragraph::new(if for_download {
            "Enter: download · Esc: cancel"
        } else {
            "Enter: play · Esc: cancel"
        })
        .style(Style::default().fg(ACCENT)),
        rows[2],
    );
}

fn draw_login_modal(frame: &mut Frame, app: &App, inner: Rect) {
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(0),
    ])
    .split(inner);

    frame.render_widget(
        Paragraph::new("First device: create a dedicated bot with @BotFather and send /start.")
            .style(Style::default().fg(ACCENT)),
        rows[0],
    );
    frame.render_widget(
        Paragraph::new(
            "Other devices: paste the secret alib1 connection key from your first device.",
        )
        .style(Style::default().fg(Color::Gray)),
        rows[1],
    );

    let draw_field =
        |frame: &mut Frame, area: Rect, label: &str, input: &Input, masked: bool, focused: bool| {
            let style = Style::default().fg(if focused { ACCENT } else { Color::Gray });
            let label_width = 10usize;
            let available = (area.width as usize).saturating_sub(label_width);
            let displayed = if masked {
                "•".repeat(input.value.chars().count())
            } else {
                input.value.clone()
            };
            let cursor_col = if masked {
                input.column().min(displayed.chars().count())
            } else {
                input.column()
            };
            let scroll = cursor_col.saturating_sub(available.saturating_sub(1));
            frame.render_widget(
                Paragraph::new(Line::from(vec![
                    Span::styled(format!("{label:<label_width$}"), style),
                    Span::raw(displayed),
                ]))
                .scroll((0, scroll.min(u16::MAX as usize) as u16)),
                area,
            );
            if focused && !app.login.busy && available > 0 {
                let x = area.x
                    + label_width as u16
                    + cursor_col
                        .saturating_sub(scroll)
                        .min(available.saturating_sub(1)) as u16;
                frame.set_cursor_position((x, area.y));
            }
        };

    draw_field(
        frame,
        rows[3],
        "Chat ID:",
        &app.login.chat_id,
        false,
        app.login.field == 0,
    );
    draw_field(
        frame,
        rows[5],
        "Secret:",
        &app.login.token,
        true,
        app.login.field == 1,
    );

    let hint = if app.login.busy {
        "Connecting to your Telegram bot…"
    } else {
        "Chat ID is optional after sending /start · paste supported"
    };
    frame.render_widget(
        Paragraph::new(hint).style(Style::default().fg(ACCENT)),
        rows[7],
    );
}

fn draw_settings_modal(frame: &mut Frame, app: &App, inner: Rect) {
    let rows = app.setting_rows();
    let list_height = (rows.len() as u16).min(inner.height.saturating_sub(4));
    let split = Layout::vertical([
        Constraint::Length(list_height),
        Constraint::Length(1),
        Constraint::Min(1),
    ])
    .split(inner);

    let items: Vec<ListItem<'static>> = rows
        .iter()
        .map(|row| {
            let (label, value) = match row {
                SettingRow::Player => ("Player", app.config.player.clone()),
                SettingRow::PreferredAudio => (
                    "Preferred audio",
                    app::preferred_audio_label(app.config.preferred_audio.as_deref()),
                ),
                SettingRow::PrivateMode => (
                    "Private mode",
                    if app.config.private { "On" } else { "Off" }.into(),
                ),
                SettingRow::Mouse => (
                    "Mouse capture",
                    if app.config.mouse {
                        "On"
                    } else {
                        "Off (terminal copy/paste)"
                    }
                    .into(),
                ),
                SettingRow::TelegramConnectOrSync => {
                    if app.sync.identity.is_some() {
                        ("Telegram sync", format!("Sync now ({})", app.sync.label))
                    } else {
                        ("Telegram sync", "Connect personal bot…".into())
                    }
                }
                SettingRow::TelegramShowKey => ("Connection key", "Show secret key".into()),
                SettingRow::TelegramDisconnect => ("Disconnect Telegram", "Keep local data".into()),
            };
            ListItem::new(Line::from(vec![
                Span::styled(format!("{label:<22}"), Style::default().fg(ACCENT)),
                Span::raw(value),
            ]))
        })
        .collect();
    let mut state = ListState::default()
        .with_selected((!rows.is_empty()).then_some(app.settings_selected.min(rows.len() - 1)));
    frame.render_stateful_widget(
        List::new(items)
            .highlight_symbol("> ")
            .highlight_style(selected_style(true)),
        split[0],
        &mut state,
    );

    let mut info = vec![
        Line::from(dim(format!("Config & data: {}", app.data_path))),
        Line::from(dim(format!(
            "Downloads: {}",
            app.config.download_dir.display()
        ))),
        Line::from(dim(format!(
            "Mirrors: AW {} · AU {} · SC {}",
            app.config.animeworld_url, app.config.animeunity_url, app.config.streamingcommunity_url
        ))),
        Line::from(dim(
            "mpv enables automatic resume & watched tracking; VLC uses manual m.",
        )),
    ];
    if let Some((version, url)) = &app.update {
        info.push(Line::from(vec![
            accent(format!("Update v{version}: ")),
            Span::raw(url.clone()),
        ]));
    }
    frame.render_widget(Paragraph::new(info).wrap(Wrap { trim: false }), split[2]);
}

fn draw_synopsis_modal(frame: &mut Frame, app: &App, inner: Rect) {
    let Some(selected) = app.selected_anime() else {
        return;
    };
    let anime = app.detail().map_or(&selected, |(a, _)| a);
    let mut lines = vec![
        Line::from(Span::styled(
            anime.title.clone(),
            Style::default().fg(ACTIVE).add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
    ];
    let meta = [&anime.kind, &anime.year, &anime.status]
        .into_iter()
        .filter(|s| !s.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join(" · ");
    if !meta.is_empty() {
        lines.push(Line::from(meta));
    }
    lines.push(Line::from(vec![
        accent(anime.provider.to_string()),
        dim(" · "),
        Span::raw(anime.audio()),
        dim(" · "),
        Span::raw(if anime.episodes == 0 {
            "Episodes: unknown".into()
        } else {
            format!("{} episodes", anime.episodes)
        }),
        if anime.score.is_empty() {
            dim("")
        } else {
            Span::styled(
                format!(" · Score {}", anime.score),
                Style::default().fg(Color::Yellow),
            )
        },
    ]));
    if !anime.genres.is_empty() {
        lines.push(Line::from(dim(anime.genres.join(" · "))));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(if anime.synopsis.is_empty() {
        dim("No synopsis supplied by this source.")
    } else {
        Span::raw(anime.synopsis.clone())
    }));
    frame.render_widget(
        Paragraph::new(Text::from(lines))
            .wrap(Wrap { trim: false })
            .scroll((app.synopsis_scroll, 0)),
        inner,
    );
}

fn draw_diagnostics_modal(frame: &mut Frame, app: &App, inner: Rect) {
    let mut lines = vec![Line::from(Span::styled(
        "PROVIDERS",
        Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
    ))];
    for status in &app.search.statuses {
        lines.push(Line::from(Span::styled(
            format!(
                "  {}: {}",
                status.provider,
                if status.pending {
                    "requesting…".into()
                } else if let Some(error) = &status.error {
                    error.clone()
                } else {
                    format!("{} results", status.count)
                }
            ),
            Style::default().fg(if status.error.is_some() {
                Color::Red
            } else {
                ACTIVE
            }),
        )));
    }
    if app.search.statuses.is_empty() {
        lines.push(Line::from(dim("  No active provider requests.")));
    }
    lines.push(Line::from(""));
    let (sync_text, sync_color) = if app.config.private {
        (
            "Telegram sync: disabled in private mode".into(),
            Color::Yellow,
        )
    } else if let Some(error) = &app.sync.error {
        (format!("Telegram sync: {error}"), Color::Red)
    } else if app.sync.identity.is_some() {
        (format!("Telegram sync: {}", app.sync.label), ACTIVE)
    } else {
        (
            "Telegram sync: local only (open , Settings to connect)".into(),
            MUTED,
        )
    };
    lines.push(Line::from(Span::styled(
        sync_text,
        Style::default().fg(sync_color),
    )));
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "RECENT NOTICES",
        Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
    )));
    for notice in app.notices.iter().rev().take(10) {
        lines.push(Line::from(Span::styled(
            format!("  • {}", notice.text),
            Style::default().fg(if notice.error {
                Color::Red
            } else {
                Color::Gray
            }),
        )));
    }
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn draw_help_modal(frame: &mut Frame, app: &App, inner: Rect) {
    let mut lines: Vec<Line<'static>> = [
        "NAVIGATION",
        "  /            Search anime (↑/↓ cycles search history)",
        "  1 / 2 / 3 / 4  Discover · Continue · Watchlist · Offline",
        "  [ / ]        Previous / next tab",
        "  h / l / Tab  Switch Titles ↔ Episodes",
        "  j / k / ↑ / ↓  Move selection   g / G  First / last",
        "  Enter        Open episodes (Continue: resume directly) / play",
        "  i            Full synopsis & metadata",
        "",
        "PLAYBACK & LIBRARY",
        "  A            Play and force audio language picker",
        "  s / n / N    Restart / next / previous episode",
        "  w / m        Toggle watchlist / mark episode watched",
        "  d            Download episode (queues if one is running)",
        "  Ctrl+x / Ctrl+d  Stop playback / cancel download & queue",
        "  f            Filter episodes   Esc clears filter or search",
        "  p / a        Cycle provider / subtitle-dub filter",
        "  r            Refresh results or retry episodes",
        "  P            Toggle and save private mode",
        "  , / ! / ?    Settings & Telegram / Diagnostics & logs / Help",
        "  q / Ctrl+c   Quit",
    ]
    .into_iter()
    .map(Line::from)
    .collect();
    if let Some((version, url)) = &app.update {
        lines.push(Line::from(""));
        lines.push(Line::from(vec![
            accent(format!("Update available: v{version} · ")),
            Span::raw(url.clone()),
        ]));
    }
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

#[cfg(test)]
mod tests {
    use super::*;
    use anime_levisione_core::store::{Config, Library};
    use crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn mouse(kind: MouseEventKind, x: u16, y: u16) -> MouseEvent {
        MouseEvent {
            kind,
            column: x,
            row: y,
            modifiers: KeyModifiers::NONE,
        }
    }

    fn demo_app() -> App {
        let mut app = App::new(Config::default(), Library::default(), "test".into(), true);
        crate::demo::populate(&mut app);
        app
    }

    fn text(terminal: &Terminal<TestBackend>) -> String {
        let buffer = terminal.backend().buffer();
        (0..buffer.area.height)
            .map(|y| {
                (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn two_pane_layout_renders_cleanly_from_narrow_to_wide() -> anyhow::Result<()> {
        for (width, height) in [(40, 12), (64, 20), (80, 24), (120, 36), (160, 50)] {
            let mut app = demo_app();
            let mut terminal = Terminal::new(TestBackend::new(width, height))?;
            terminal.draw(|f| draw(f, &mut app))?;
            let rendered = text(&terminal);
            assert!(
                rendered.contains("Discover"),
                "{width}x{height} should render tab bar"
            );
            if width >= 64 {
                assert!(
                    app.hit_regions.titles.height >= 1 && app.hit_regions.episodes.height >= 1,
                    "{width}x{height} should render both panes"
                );
                assert!(rendered.contains("Sousou no Frieren"));
                assert!(rendered.contains("Episode 1"));
            }
        }
        Ok(())
    }

    #[test]
    fn narrow_terminal_switches_to_focused_pane() -> anyhow::Result<()> {
        let mut app = demo_app();
        let mut terminal = Terminal::new(TestBackend::new(45, 14))?;
        terminal.draw(|f| draw(f, &mut app))?;
        assert!(text(&terminal).contains("Discover"));
        app.focus = Focus::Episodes;
        terminal.draw(|f| draw(f, &mut app))?;
        assert!(text(&terminal).contains("Episode 1"));
        Ok(())
    }

    #[test]
    fn active_download_queue_and_update_badge_render_in_status_bar() -> anyhow::Result<()> {
        let mut app = demo_app();
        app.download.active = true;
        app.download.label = "Frieren · Ep 2".into();
        app.download.progress = "10.0 MiB / ~40.0 MiB · 25% · 2.0 MiB/s".into();
        app.update = Some(("0.7.0".into(), "https://example.invalid".into()));
        let mut terminal = Terminal::new(TestBackend::new(140, 30))?;
        terminal.draw(|f| draw(f, &mut app))?;
        let rendered = text(&terminal);
        assert!(rendered.contains("Frieren · Ep 2"));
        assert!(rendered.contains("25%"));
        assert!(rendered.contains("[v0.7.0 available]"));
        Ok(())
    }

    #[test]
    fn mouse_clicks_switch_tabs_and_select_rows_when_enabled() -> anyhow::Result<()> {
        let mut app = demo_app();
        let mut terminal = Terminal::new(TestBackend::new(100, 30))?;
        terminal.draw(|f| draw(f, &mut app))?;

        let watchlist_rect = app
            .hit_regions
            .tabs
            .iter()
            .find(|(tab, _)| *tab == Tab::Watchlist)
            .expect("watchlist tab")
            .1;
        app.mouse(mouse(
            MouseEventKind::Down(MouseButton::Left),
            watchlist_rect.x,
            watchlist_rect.y,
        ));
        assert_eq!(app.tab, Tab::Watchlist);

        terminal.draw(|f| draw(f, &mut app))?;
        let ep_rect = app.hit_regions.episodes;
        app.mouse(mouse(
            MouseEventKind::Down(MouseButton::Left),
            ep_rect.x,
            ep_rect.y + 1,
        ));
        assert_eq!(app.focus, Focus::Episodes);
        assert_eq!(app.episodes_state.selected(), Some(1));
        Ok(())
    }

    #[test]
    fn all_modals_render_without_panicking_across_sizes() -> anyhow::Result<()> {
        let mut app = demo_app();
        let (reply, _rx) = tokio::sync::oneshot::channel();
        let tracks = anime_levisione_core::audio::hls_tracks(
            "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,NAME=\"Italian\",LANGUAGE=\"ita\",DEFAULT=YES\n#EXT-X-MEDIA:TYPE=AUDIO,NAME=\"English\",LANGUAGE=\"eng\"",
        )?;
        app.playback.active = true;
        app.message(crate::events::Message::ChooseAudio {
            target: AudioTarget::Playback,
            request_id: app.playback.id,
            tracks,
            reply,
        });
        for modal in [
            Modal::Help,
            Modal::Settings,
            Modal::Diagnostics,
            Modal::Synopsis,
            Modal::Audio,
            Modal::Login,
            Modal::ConnectionKey,
            Modal::Quit,
        ] {
            app.modal = Some(modal);
            for (width, height) in [(40, 12), (80, 24), (120, 40)] {
                let mut terminal = Terminal::new(TestBackend::new(width, height))?;
                terminal.draw(|f| draw(f, &mut app))?;
            }
        }
        // Verify Login cursor tracks editing without panicking.
        app.modal = Some(Modal::Login);
        app.login.field = 0;
        app.login.chat_id = Input::new("12345");
        app.key(KeyCode::Left.into());
        let mut terminal = Terminal::new(TestBackend::new(80, 24))?;
        terminal.draw(|f| draw(f, &mut app))?;
        Ok(())
    }
}
