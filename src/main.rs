mod board;
mod cli;
mod config;
mod engine;
mod engine_panel;
mod full_analysis;
mod game;
mod theme;

use board::Board;
#[cfg(test)]
use board::{board_metrics, draw_piece, piece_symbol, square_center, square_rect};
#[cfg(test)]
use game::move_info;
use game::{
    AnnotationColor, Annotations, Arrow, Game, MoveNode, game_range, load_games, parse_annotations,
    parse_games,
};
#[cfg(test)]
use game::{MarkedSquare, MoveInfo};
use theme::{Theme, load_theme};

use std::{
    collections::BTreeSet,
    error::Error,
    fs::{self, File, OpenOptions},
    io::{self, Cursor, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, TryRecvError},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use crossterm::event::{self, Event, KeyCode, KeyEventKind};
use ratatui::{
    DefaultTerminal, Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color as UiColor, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Gauge, List, ListItem, ListState, Paragraph, Wrap},
};
use shakmaty::{Position, san::San};

fn formatted_moves(game: &Game, current: Option<usize>) -> Line<'static> {
    let mut spans = Vec::new();
    for (index, san) in game.moves.iter().enumerate() {
        if index % 2 == 0 {
            spans.push(Span::raw(format!("{}. ", index / 2 + 1)));
        }
        let style = if current == Some(index + 1) {
            Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD)
        } else {
            Style::default()
        };
        spans.push(Span::styled(format!("{san} "), style));
    }
    Line::from(spans)
}

fn tree_lines(game: &Game, current: usize, theme: &Theme) -> (Vec<Line<'static>>, usize) {
    let mut lines = vec![Line::from(Span::styled(
        "Initial position",
        if current == 0 {
            selection_style(theme)
        } else {
            Style::default()
        },
    ))];
    let mut selected_row = 0;
    let fen_fields: Vec<&str> = game
        .tags
        .get("FEN")
        .map(|fen| fen.split_whitespace().collect())
        .unwrap_or_default();
    let first_ply = fen_fields
        .get(5)
        .and_then(|n| n.parse::<usize>().ok())
        .unwrap_or(1)
        .saturating_sub(1)
        .saturating_mul(2)
        + usize::from(fen_fields.get(1) == Some(&"b"));
    // Each task represents the first move of a line and its alternative siblings.
    let mut stack = Vec::new();
    if let Some((&first, alternatives)) = game.nodes[0].children.split_first() {
        stack.push((first, 0usize, 0usize, false, alternatives.to_vec()));
    }
    while let Some((node, depth, indent, branch, alternatives)) = stack.pop() {
        if node == current {
            selected_row = lines.len();
        }
        let ply = first_ply.saturating_add(depth);
        let prefix = if ply % 2 == 0 {
            format!("{}. ", ply / 2 + 1)
        } else {
            format!("{}... ", ply / 2 + 1)
        };
        let mut spans = vec![Span::raw(format!(
            "{}{}{}",
            "   ".repeat(indent.min(12).saturating_sub(usize::from(branch))),
            if branch { "└─ " } else { "" },
            prefix
        ))];
        let move_span = |index: usize| {
            let san = game.nodes[index].san.clone().unwrap_or_else(|| "?".into());
            let nags = game.nodes[index]
                .nags
                .iter()
                .filter_map(|nag| match nag {
                    1 => Some("!"),
                    2 => Some("?"),
                    3 => Some("!!"),
                    4 => Some("??"),
                    5 => Some("!?"),
                    6 => Some("?!"),
                    _ => None,
                })
                .collect::<String>();
            Span::styled(
                format!("{san}{nags}"),
                if index == current {
                    selection_style(theme)
                } else {
                    Style::default()
                },
            )
        };
        spans.push(move_span(node));

        let mut end = node;
        let mut consumed = 1;
        let mut black_alternatives = Vec::new();
        if ply % 2 == 0
            && let Some((&black, rest)) = game.nodes[node].children.split_first()
        {
            spans.push(Span::raw(" "));
            spans.push(move_span(black));
            if black == current {
                selected_row = lines.len();
            }
            black_alternatives = rest.to_vec();
            end = black;
            consumed = 2;
        }
        lines.push(Line::from(spans));

        if let Some((&next, rest)) = game.nodes[end].children.split_first() {
            stack.push((next, depth + consumed, indent, false, rest.to_vec()));
        }
        for &alternative in black_alternatives.iter().rev() {
            stack.push((alternative, depth + 1, indent + 1, true, Vec::new()));
        }
        for &alternative in alternatives.iter().rev() {
            stack.push((alternative, depth, indent + 1, true, Vec::new()));
        }
    }
    (lines, selected_row)
}

fn node_depth(game: &Game, mut node: usize) -> usize {
    let mut depth = 0;
    while let Some(parent) = game.nodes[node].parent {
        node = parent;
        depth += 1;
    }
    depth
}

fn input_backspace(input: &mut String, cursor: &mut usize) {
    if *cursor == 0 {
        return;
    }
    let previous = input[..*cursor]
        .char_indices()
        .next_back()
        .map(|(index, _)| index)
        .unwrap_or(0);
    input.replace_range(previous..*cursor, "");
    *cursor = previous;
}

fn input_delete(input: &mut String, cursor: usize) {
    if cursor >= input.len() {
        return;
    }
    let next = input[cursor..]
        .char_indices()
        .nth(1)
        .map(|(offset, _)| cursor + offset)
        .unwrap_or(input.len());
    input.replace_range(cursor..next, "");
}

fn input_move_left(input: &str, cursor: &mut usize) {
    *cursor = input[..*cursor]
        .char_indices()
        .next_back()
        .map(|(index, _)| index)
        .unwrap_or(0);
}

fn input_move_right(input: &str, cursor: &mut usize) {
    *cursor = input[*cursor..]
        .char_indices()
        .nth(1)
        .map(|(offset, _)| *cursor + offset)
        .unwrap_or(input.len());
}

fn preview_line_position(
    start: &shakmaty::Chess,
    line: &[String],
    plies: usize,
) -> shakmaty::Chess {
    let mut position = start.clone();
    for notation in line.iter().take(plies) {
        let Ok(san) = San::from_ascii(notation.as_bytes()) else {
            break;
        };
        let Ok(mv) = san.to_move(&position) else {
            break;
        };
        position.play_unchecked(mv);
    }
    position
}

fn visible_comment(comment: &str) -> Option<String> {
    let mut visible = String::with_capacity(comment.len());
    let mut rest = comment;
    loop {
        let start = ["[%cal", "[%csl", "[%eval"]
            .iter()
            .filter_map(|directive| rest.find(directive))
            .min();
        let Some(start) = start else {
            visible.push_str(rest);
            break;
        };
        visible.push_str(&rest[..start]);
        let Some(end) = rest[start..].find(']') else {
            visible.push_str(&rest[start..]);
            break;
        };
        rest = &rest[start + end + 1..];
    }
    let visible = visible.split_whitespace().collect::<Vec<_>>().join(" ");
    (!visible.is_empty()).then_some(visible)
}

fn evaluation_comment(comments: &[String]) -> Option<String> {
    let mut evaluation = None;
    for comment in comments {
        let mut rest = comment.as_str();
        while let Some(start) = rest.find("[%eval") {
            rest = &rest[start + "[%eval".len()..];
            let Some(end) = rest.find(']') else {
                break;
            };
            let value = rest[..end].trim();
            if !value.is_empty() {
                let (score, depth) = value
                    .split_once(',')
                    .map(|(score, depth)| (score.trim(), Some(depth.trim())))
                    .unwrap_or((value, None));
                evaluation = Some(match depth {
                    Some(depth) if !depth.is_empty() => {
                        format!("Evaluation: {score} · depth {depth}")
                    }
                    _ => format!("Evaluation: {score}"),
                });
            }
            rest = &rest[end + 1..];
        }
    }
    evaluation
}

fn remove_eval_directive(comment: &str) -> String {
    let mut output = String::with_capacity(comment.len());
    let mut rest = comment;
    loop {
        let Some(start) = rest.find("[%eval") else {
            output.push_str(rest);
            break;
        };
        output.push_str(&rest[..start]);
        let Some(end) = rest[start..].find(']') else {
            output.push_str(&rest[start..]);
            break;
        };
        rest = &rest[start + end + 1..];
    }
    output.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn apply_game_evaluations(game: &mut Game, evaluations: Vec<Option<String>>) -> usize {
    let mut annotated = 0;
    let mut node_index = 0;
    for (position_index, evaluation) in evaluations.into_iter().enumerate() {
        if let Some(evaluation) = evaluation {
            let node = &mut game.nodes[node_index];
            let mut comments = Vec::new();
            for comment in &node.comments {
                let comment = remove_eval_directive(comment);
                if !comment.trim().is_empty() {
                    comments.push(comment);
                }
            }
            comments.push(format!("[%eval {evaluation}]"));
            node.comments = comments;
            annotated += 1;
        }
        if position_index + 1 < game.positions.len() {
            let Some(&next) = game.nodes[node_index].children.first() else {
                break;
            };
            node_index = next;
        }
    }
    annotated
}

fn parse_eval_value(comments: &[String]) -> Option<f32> {
    comments
        .iter()
        .flat_map(|comment| comment.split("[%eval").skip(1))
        .filter_map(|rest| rest.split_once(']').map(|(value, _)| value.trim()))
        .last()
        .and_then(|value| {
            let value = value.split(',').next().unwrap_or(value).trim();
            if let Some(mate) = value.strip_prefix('#') {
                let mate = mate.parse::<i32>().ok()?;
                Some(if mate < 0 { -1000.0 } else { 1000.0 })
            } else {
                value.parse::<f32>().ok()
            }
        })
}

fn classify_analysis_errors(game: &Game) -> Vec<AnalysisError> {
    game.nodes
        .iter()
        .enumerate()
        .filter_map(|(index, node)| {
            let parent = node.parent?;
            let before = parse_eval_value(&game.nodes[parent].comments)?;
            let after = parse_eval_value(&node.comments)?;
            let loss = match game.nodes[parent].position.turn() {
                shakmaty::Color::White => before - after,
                shakmaty::Color::Black => after - before,
            };
            let kind = if loss >= 2.0 {
                "Blunder"
            } else if loss >= 1.0 {
                "Error"
            } else if loss >= 0.5 {
                "Inaccuracy"
            } else {
                return None;
            };
            Some(AnalysisError {
                node: index,
                kind,
                loss,
            })
        })
        .collect()
}

struct App {
    theme: Theme,
    games: Vec<Game>,
    selected: usize,
    ply: usize,
    node: usize,
    list: ListState,
    path: PathBuf,
    original: String,
    draft: String,
    dirty: bool,
    valid: bool,
    command: Option<String>,
    mode: Mode,
    screen: Screen,
    search: String,
    filtered: Vec<usize>,
    input: String,
    input_cursor: usize,
    message: String,
    engine: engine::Engine,
    flipped: bool,
    popup: Option<MetadataPopup>,
    confirm_delete: bool,
    confirm_delete_move: bool,
    show_help: bool,
    undo: Vec<String>,
    redo: Vec<String>,
    sort_mode: u8,
    engine_preview: Option<usize>,
    metadata_scroll: u16,
    marked_games: BTreeSet<usize>,
    full_analysis: Option<FullAnalysis>,
    position_filter: Option<shakmaty::Chess>,
    opening_explorer: Option<OpeningExplorer>,
    analysis_errors: Vec<AnalysisError>,
    next_analysis_error: usize,
    analysis_game: Option<usize>,
    comment_scroll: u16,
}

struct MetadataPopup {
    new_game: bool,
    engine_config: bool,
    fields: Vec<(String, String)>,
    selected: usize,
    cursor: usize,
}

struct FullAnalysis {
    game_index: usize,
    receiver: Receiver<full_analysis::Event>,
    canceled: Arc<AtomicBool>,
    completed: usize,
    total: usize,
}

#[derive(Default)]
struct OpeningExplorer {
    rows: Vec<OpeningMove>,
    selected: usize,
}

#[derive(Default)]
struct OpeningMove {
    san: String,
    games: usize,
    white_wins: usize,
    draws: usize,
    black_wins: usize,
}

#[derive(Clone, Debug, PartialEq)]
struct AnalysisError {
    node: usize,
    kind: &'static str,
    loss: f32,
}

impl Drop for FullAnalysis {
    fn drop(&mut self) {
        self.canceled.store(true, Ordering::Relaxed);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Screen {
    Games,
    Game,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Normal,
    Insert,
    Search,
    Command,
}

impl App {
    fn new(games: Vec<Game>, path: PathBuf, original: String) -> Self {
        let mut list = ListState::default();
        list.select((!games.is_empty()).then_some(0));
        let game_count = games.len();
        Self {
            theme: Theme::default(),
            games,
            selected: 0,
            ply: 0,
            node: 0,
            list,
            path,
            draft: original.clone(),
            original,
            dirty: false,
            valid: true,
            command: None,
            mode: Mode::Normal,
            screen: Screen::Games,
            search: String::new(),
            filtered: (0..game_count).collect(),
            input: String::new(),
            input_cursor: 0,
            message: "↑/↓ select · Enter open · a add · e edit · d delete · / search"
                .into(),
            engine: engine::Engine::new(),
            flipped: false,
            popup: None,
            confirm_delete: false,
            confirm_delete_move: false,
            show_help: false,
            undo: Vec::new(),
            redo: Vec::new(),
            sort_mode: 0,
            engine_preview: None,
            metadata_scroll: 0,
            marked_games: BTreeSet::new(),
            full_analysis: None,
            position_filter: None,
            opening_explorer: None,
            analysis_errors: Vec::new(),
            next_analysis_error: 0,
            analysis_game: None,
            comment_scroll: 0,
        }
    }

    fn select_game(&mut self, delta: isize) {
        if self.filtered.is_empty() {
            return;
        }
        let current = self
            .filtered
            .iter()
            .position(|&i| i == self.selected)
            .unwrap_or(0);
        let next = current
            .saturating_add_signed(delta)
            .min(self.filtered.len() - 1);
        self.selected = self.filtered[next];
        self.ply = 0;
        self.node = 0;
        self.comment_scroll = 0;
        self.list.select(Some(next));
    }

    fn move_ply(&mut self, delta: isize) {
        let game = &self.games[self.selected];
        if delta > 0 {
            if let Some(&next) = game.nodes[self.node].children.first() {
                self.node = next;
                self.ply += 1;
                self.comment_scroll = 0;
            }
        } else if delta < 0
            && let Some(parent) = game.nodes[self.node].parent
        {
            self.node = parent;
            self.ply = self.ply.saturating_sub(1);
            self.comment_scroll = 0;
        }
    }

    fn jump_annotation(&mut self, direction: isize) {
        let game = &self.games[self.selected];
        let nodes = game
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| {
                !node.comments.is_empty()
                    || !node.annotations.arrows.is_empty()
                    || !node.annotations.squares.is_empty()
            })
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        if nodes.is_empty() {
            self.message = "This game no has comments ni annotations".into();
            return;
        }
        let next = if direction >= 0 {
            nodes
                .iter()
                .copied()
                .find(|&index| index > self.node)
                .unwrap_or(nodes[0])
        } else {
            nodes
                .iter()
                .rev()
                .copied()
                .find(|&index| index < self.node)
                .unwrap_or(*nodes.last().unwrap())
        };
        self.node = next;
        self.ply = node_depth(game, next);
        self.comment_scroll = 0;
        self.message = "Jumped to the next annotated position".into();
    }

    fn select_variation(&mut self, delta: isize) {
        let game = &self.games[self.selected];
        let Some(parent) = game.nodes[self.node].parent else {
            return;
        };
        let siblings = &game.nodes[parent].children;
        if let Some(index) = siblings.iter().position(|&node| node == self.node) {
            let next = index.saturating_add_signed(delta).min(siblings.len() - 1);
            self.node = siblings[next];
            self.comment_scroll = 0;
        }
    }

    fn apply_search(&mut self) {
        self.filtered = self
            .games
            .iter()
            .enumerate()
            .filter(|(_, game)| {
                (self.search.trim().is_empty() || game.matches(self.search.trim()))
                    && self.position_filter.as_ref().is_none_or(|position| {
                        game.nodes.iter().any(|node| node.position == *position)
                    })
            })
            .map(|(index, _)| index)
            .collect();
        self.sort_filtered();
        if let Some(&selected) = self.filtered.first() {
            self.selected = selected;
            self.ply = 0;
            self.node = 0;
            self.list.select(Some(0));
            self.message = format!("{} games encontradas", self.filtered.len());
        } else {
            self.list.select(None);
            self.message = "Sin coincidencias".into();
        }
    }

    fn search_current_position(&mut self) {
        if self.screen != Screen::Game {
            return;
        }
        self.position_filter = Some(self.games[self.selected].nodes[self.node].position.clone());
        self.screen = Screen::Games;
        self.apply_search();
        self.message = format!(
            "Position search: {} games · PGN filters can be combined",
            self.filtered.len()
        );
    }

    fn clear_position_search(&mut self) {
        self.position_filter = None;
        self.apply_search();
    }

    fn open_opening_explorer(&mut self) {
        let position = &self.games[self.selected].nodes[self.node].position;
        let mut rows = std::collections::BTreeMap::<String, OpeningMove>::new();
        for game in &self.games {
            let mut seen = BTreeSet::new();
            for node in &game.nodes {
                if node.position != *position {
                    continue;
                }
                for &child in &node.children {
                    let Some(san) = game.nodes[child].san.as_deref() else {
                        continue;
                    };
                    if !seen.insert(san.to_owned()) {
                        continue;
                    }
                    let row = rows.entry(san.to_owned()).or_default();
                    row.san = san.to_owned();
                    row.games += 1;
                    match game.tag("Result") {
                        "1-0" => row.white_wins += 1,
                        "0-1" => row.black_wins += 1,
                        "1/2-1/2" => row.draws += 1,
                        _ => {}
                    }
                }
            }
        }
        let mut rows = rows.into_values().collect::<Vec<_>>();
        rows.sort_by(|a, b| b.games.cmp(&a.games).then_with(|| a.san.cmp(&b.san)));
        self.opening_explorer = Some(OpeningExplorer { rows, selected: 0 });
    }

    fn jump_analysis_error(&mut self) {
        if self.analysis_game != Some(self.selected) {
            self.message = "This game has not been reviewed by the engine yet".into();
            return;
        }
        if self.analysis_errors.is_empty() {
            self.message = "No errors analizados en this game".into();
            return;
        }
        let error = &self.analysis_errors[self.next_analysis_error % self.analysis_errors.len()];
        self.node = error.node;
        self.ply = node_depth(&self.games[self.selected], self.node);
        self.message = format!(
            "{}: loss estimada of {:.2} pawns · {}/{}",
            error.kind,
            error.loss,
            self.next_analysis_error % self.analysis_errors.len() + 1,
            self.analysis_errors.len()
        );
        self.next_analysis_error = (self.next_analysis_error + 1) % self.analysis_errors.len();
    }

    fn sort_filtered(&mut self) {
        match self.sort_mode {
            1 => self.filtered.sort_by_key(|&i| {
                (
                    self.games[i].tag("White").to_lowercase(),
                    self.games[i].tag("Black").to_lowercase(),
                )
            }),
            2 => self
                .filtered
                .sort_by_key(|&i| self.games[i].tag("Date").to_owned()),
            3 => self
                .filtered
                .sort_by_key(|&i| self.games[i].tag("Result").to_owned()),
            _ => self.filtered.sort_unstable(),
        }
        if let Some(position) = self.filtered.iter().position(|&i| i == self.selected) {
            self.list.select(Some(position));
        }
    }

    fn export_selected(&mut self, destination: &str) {
        let selected = if self.marked_games.is_empty() {
            self.filtered
                .get(self.list.selected().unwrap_or(0))
                .copied()
                .into_iter()
                .collect::<Vec<_>>()
        } else {
            self.marked_games.iter().copied().collect::<Vec<_>>()
        };
        if selected.is_empty() {
            self.message = "No games selected".into();
            return;
        }
        let pgn = selected
            .iter()
            .filter_map(|&index| self.games.get(index))
            .map(Game::pgn)
            .collect::<Vec<_>>()
            .join("\n");
        let result = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(destination);
        let result = match result {
            Ok(mut file) => {
                let write_result = file
                    .write_all(pgn.as_bytes())
                    .and_then(|()| file.sync_all());
                if write_result.is_err() {
                    let _ = fs::remove_file(destination);
                }
                write_result
            }
            Err(error) => Err(error),
        };
        self.message = match result {
            Ok(()) => format!("{} game(s) exportada(s) a {destination}", selected.len()),
            Err(error) => format!("Export failed: {error}"),
        };
    }

    fn start_full_analysis(&mut self) {
        if self.full_analysis.is_some() {
            self.message = "Ya there are a analysis in progress".into();
            return;
        }
        if self.engine.path.is_empty() {
            self.message = "Configure a UCI engine first with :engine path".into();
            return;
        }
        let game_index = self.selected;
        let positions = self.games[game_index].positions.clone();
        let (receiver, canceled) = full_analysis::start(
            self.engine.path.clone(),
            positions.clone(),
            self.engine.depth,
            self.engine.threads,
            self.engine.hash_mb,
        );
        self.full_analysis = Some(FullAnalysis {
            game_index,
            receiver,
            canceled,
            completed: 0,
            total: positions.len(),
        });
        self.message = format!(
            "Analyzing game complete: {} positions",
            positions.len()
        );
    }

    fn poll_full_analysis(&mut self) {
        let mut events = Vec::new();
        let mut disconnected = false;
        if let Some(job) = &self.full_analysis {
            loop {
                match job.receiver.try_recv() {
                    Ok(event) => events.push(event),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }
        let mut finished = None;
        for event in events {
            match event {
                full_analysis::Event::Progress { completed, total } => {
                    if let Some(job) = &mut self.full_analysis {
                        job.completed = completed;
                        job.total = total;
                    }
                }
                full_analysis::Event::Finished(result) => finished = Some(result),
            }
        }
        if disconnected && finished.is_none() {
            finished = Some(Err("the analysis process ended unexpectedly".into()));
        }
        let Some(result) = finished else {
            return;
        };
        let Some(job) = self.full_analysis.take() else {
            return;
        };
        match result {
            Ok(evaluations) => {
                self.push_undo();
                let annotated =
                    apply_game_evaluations(&mut self.games[job.game_index], evaluations);
                self.analysis_errors = classify_analysis_errors(&self.games[job.game_index]);
                self.next_analysis_error = 0;
                self.analysis_game = Some(job.game_index);
                self.selected = job.game_index;
                match self.refresh_draft() {
                    Ok(()) => {
                        let blunders = self
                            .analysis_errors
                            .iter()
                            .filter(|error| error.kind == "Blunder")
                            .count();
                        let mistakes = self
                            .analysis_errors
                            .iter()
                            .filter(|error| error.kind == "Error")
                            .count();
                        let inaccuracies = self
                            .analysis_errors
                            .iter()
                            .filter(|error| error.kind == "Inaccuracy")
                            .count();
                        self.message = format!(
                            "Analysis: {annotated}/{} evals · {blunders} graves · {mistakes} errors · {inaccuracies} imprecisiones · x for review · :w save",
                            job.total,
                        )
                    }
                    Err(error) => self.message = format!("Could not apply the analysis: {error}"),
                }
            }
            Err(error) => self.message = error,
        }
    }

    fn add_move(&mut self, notation: &str) -> Result<(), String> {
        let parent = self.node;
        let san = San::from_ascii(notation.as_bytes()).map_err(|e| format!("SAN invalid: {e}"))?;
        let mv = san
            .to_move(&self.games[self.selected].nodes[parent].position)
            .map_err(|e| format!("move illegal: {e}"))?;
        let mut position = self.games[self.selected].nodes[parent].position.clone();
        position.play_unchecked(mv);
        if let Some(&existing) = self.games[self.selected].nodes[parent]
            .children
            .iter()
            .find(|&&child| self.games[self.selected].nodes[child].position == position)
        {
            self.node = existing;
            self.ply += 1;
            return Ok(());
        }
        self.push_undo();
        let node = self.games[self.selected].nodes.len();
        let game = &mut self.games[self.selected];
        game.nodes.push(MoveNode {
            parent: Some(parent),
            children: Vec::new(),
            san: Some(notation.to_owned()),
            position,
            comments: Vec::new(),
            annotations: Annotations::default(),
            nags: Vec::new(),
        });
        game.nodes[parent].children.push(node);
        self.node = node;
        self.ply += 1;
        self.refresh_draft()
    }

    fn refresh_draft(&mut self) -> Result<(), String> {
        let range = game_range(&self.draft, self.selected).map_err(|e| e.to_string())?;
        let replacement = self.games[self.selected].pgn();
        self.draft.replace_range(range, &replacement);
        self.dirty = self.draft != self.original;
        self.valid = parse_games(Cursor::new(self.draft.as_bytes())).is_ok();
        Ok(())
    }

    fn delete_move(&mut self) -> Result<(), String> {
        let node = self.node;
        let parent = self.games[self.selected].nodes[node]
            .parent
            .ok_or("cannot delete the initial position")?;
        let index = self.games[self.selected].nodes[parent]
            .children
            .iter()
            .position(|&child| child == node)
            .ok_or("variation no encontrada")?;
        self.push_undo();
        self.games[self.selected].nodes[parent]
            .children
            .remove(index);
        self.node = parent;
        self.ply = self.ply.saturating_sub(1);
        self.refresh_draft()
    }

    fn edit_move(&mut self, notation: &str) -> Result<(), String> {
        let game = &self.games[self.selected];
        let node = self.node;
        let parent = game.nodes[node]
            .parent
            .ok_or("select a move for edit")?;
        if !game.nodes[node].children.is_empty() {
            return Err("only moves without continuations can be edited; create a variation from the previous position".into());
        }
        let san = San::from_ascii(notation.as_bytes()).map_err(|e| format!("SAN invalid: {e}"))?;
        let mv = san
            .to_move(&game.nodes[parent].position)
            .map_err(|e| format!("move illegal: {e}"))?;
        let mut position = game.nodes[parent].position.clone();
        position.play_unchecked(mv);
        if game.nodes[parent]
            .children
            .iter()
            .any(|&other| other != node && game.nodes[other].position == position)
        {
            return Err("esa move already existe en this position".into());
        }
        self.push_undo();
        let node = &mut self.games[self.selected].nodes[node];
        node.position = position;
        node.san = Some(notation.to_owned());
        self.refresh_draft()
    }

    fn add_comment(&mut self, comment: String) -> Result<(), String> {
        if comment.trim().is_empty() {
            return Err("the comment cannot be empty".into());
        }
        self.push_undo();
        let node = &mut self.games[self.selected].nodes[self.node];
        parse_annotations(&comment, &mut node.annotations);
        node.comments.push(comment);
        self.refresh_draft()
    }

    fn add_nag(&mut self, glyph: &str) -> Result<(), String> {
        let nag = match glyph {
            "!" => 1,
            "?" => 2,
            "!!" => 3,
            "??" => 4,
            "!?" => 5,
            "?!" => 6,
            _ => return Err("Valid NAG: !, ?, !!, ??, !? or ?!".into()),
        };
        if self.node == 0 {
            return Err("select a move for anotarla".into());
        }
        let nags = &self.games[self.selected].nodes[self.node].nags;
        if nags.contains(&nag) {
            return Err("that annotation is already on the move".into());
        }
        self.push_undo();
        self.games[self.selected].nodes[self.node].nags.push(nag);
        self.refresh_draft()
    }

    fn edit_last_comment(&mut self, comment: String) -> Result<(), String> {
        if comment.trim().is_empty() {
            return Err("the comment cannot be empty".into());
        }
        if self.games[self.selected].nodes[self.node]
            .comments
            .is_empty()
        {
            return Err("this position no has comments".into());
        }
        self.push_undo();
        let comments = &mut self.games[self.selected].nodes[self.node].comments;
        let last = comments
            .last_mut()
            .ok_or("this position no has comments")?;
        *last = comment;
        let node = &mut self.games[self.selected].nodes[self.node];
        node.annotations = Annotations::default();
        for comment in &node.comments {
            parse_annotations(comment, &mut node.annotations);
        }
        self.refresh_draft()
    }

    fn delete_last_comment(&mut self) -> Result<(), String> {
        if self.games[self.selected].nodes[self.node]
            .comments
            .is_empty()
        {
            return Err("this position no has comments".into());
        }
        self.push_undo();
        let comments = &mut self.games[self.selected].nodes[self.node].comments;
        comments.pop();
        let node = &mut self.games[self.selected].nodes[self.node];
        node.annotations = Annotations::default();
        for comment in &node.comments {
            parse_annotations(comment, &mut node.annotations);
        }
        self.refresh_draft()
    }

    fn set_tag(&mut self, value: &str) -> Result<(), String> {
        let (name, content) = value.split_once('=').ok_or("header: use Nombre=Valor")?;
        if name.trim().is_empty() {
            return Err("the header name cannot be empty".into());
        }
        self.push_undo();
        self.games[self.selected]
            .tags
            .insert(name.trim().to_owned(), content.trim().to_owned());
        self.refresh_draft()
    }

    fn open_metadata_popup(&mut self, new_game: bool) {
        let game = (!new_game).then(|| &self.games[self.selected]);
        let mut keys = [
            "White",
            "Black",
            "Result",
            "Event",
            "Site",
            "Date",
            "Round",
            "ECO",
            "Opening",
            "Variation",
            "WhiteElo",
            "BlackElo",
            "TimeControl",
            "Annotator",
            "Termination",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();
        if let Some(game) = game {
            let extras = game
                .tags
                .keys()
                .filter(|key| !keys.contains(key))
                .cloned()
                .collect::<Vec<_>>();
            keys.extend(extras);
        }
        let fields = keys
            .into_iter()
            .map(|key| {
                let value = game
                    .and_then(|game| game.tags.get(&key))
                    .cloned()
                    .unwrap_or_default();
                (key, value)
            })
            .collect();
        self.popup = Some(MetadataPopup {
            new_game,
            engine_config: false,
            fields,
            selected: 0,
            cursor: 0,
        });
    }

    fn open_engine_popup(&mut self) {
        self.popup = Some(MetadataPopup {
            new_game: false,
            engine_config: true,
            fields: vec![
                ("Ejecutable UCI".into(), self.engine.path.clone()),
                ("Depth (1-64)".into(), self.engine.depth.to_string()),
                ("Threads (1-64)".into(), self.engine.threads.to_string()),
                ("Hash MB (16-4096)".into(), self.engine.hash_mb.to_string()),
                ("Variations (1-8)".into(), self.engine.multipv.to_string()),
            ],
            selected: 0,
            cursor: self.engine.path.len(),
        });
    }

    fn commit_engine_popup(&mut self) -> Result<(), String> {
        let popup = self.popup.take().ok_or("configuration unavailable")?;
        let value = |index: usize| popup.fields[index].1.trim();
        let path = value(0);
        if path.is_empty() {
            return Err("enter the UCI executable path or name".into());
        }
        let depth = value(1)
            .parse::<u8>()
            .ok()
            .filter(|n| (1..=64).contains(n))
            .ok_or("depth must be between 1 and 64")?;
        let threads = value(2)
            .parse::<u8>()
            .ok()
            .filter(|n| (1..=64).contains(n))
            .ok_or("threads must be between 1 and 64")?;
        let hash_mb = value(3)
            .parse::<u16>()
            .ok()
            .filter(|n| (16..=4096).contains(n))
            .ok_or("Hash must be between 16 and 4096 MB")?;
        let multipv = value(4)
            .parse::<u8>()
            .ok()
            .filter(|n| (1..=8).contains(n))
            .ok_or("variations must be between 1 and 8")?;
        let config = config::Config {
            engine_path: path.to_owned(),
            engine_depth: depth,
            engine_enabled: self.engine.enabled,
            engine_threads: threads,
            engine_hash_mb: hash_mb,
            engine_multipv: multipv,
        };
        config::save(&config).map_err(|error| format!("could not save the configuration: {error}"))?;
        self.engine.stop();
        self.engine.path = config.engine_path;
        self.engine.depth = depth;
        self.engine.threads = threads;
        self.engine.hash_mb = hash_mb;
        self.engine.multipv = multipv;
        self.message = "UCI engine and resources saved".into();
        Ok(())
    }

    fn commit_metadata_popup(&mut self) -> Result<(), String> {
        let popup = self.popup.take().ok_or("popup unavailable")?;
        self.push_undo();
        let mut tags = popup
            .fields
            .into_iter()
            .filter(|(_, value)| !value.trim().is_empty())
            .collect::<std::collections::BTreeMap<_, _>>();
        tags.entry("White".into()).or_insert("?".into());
        tags.entry("Black".into()).or_insert("?".into());
        tags.entry("Result".into()).or_insert("*".into());
        let new_game_index = self.games.len();

        if popup.new_game {
            let result_tag = tags.get("Result").cloned().unwrap_or_else(|| "*".into());
            let mut pgn = String::new();
            for (key, value) in tags {
                pgn.push_str(&format!("[{key} \"{}\"]\n", value.replace('"', "\\\"")));
            }
            pgn.push_str(&format!("\n{result_tag}\n"));
            if !self.draft.ends_with('\n') {
                self.draft.push('\n');
            }
            self.draft.push('\n');
            self.draft.push_str(&pgn);
        } else {
            let mut game = self.games[self.selected].clone();
            game.tags = tags;
            let range = game_range(&self.draft, self.selected).map_err(|e| e.to_string())?;
            self.draft.replace_range(range, &game.pgn());
        }
        self.reload_draft()?;
        if popup.new_game {
            self.selected = new_game_index;
            self.list.select(
                self.filtered
                    .iter()
                    .position(|&index| index == self.selected),
            );
        }
        self.message = if popup.new_game {
            "Game added; use :w for save".into()
        } else {
            "Headers updated; use :w to save".into()
        };
        Ok(())
    }

    fn reload_draft(&mut self) -> Result<(), String> {
        self.games = parse_games(Cursor::new(self.draft.as_bytes())).map_err(|e| e.to_string())?;
        self.filtered = (0..self.games.len()).collect();
        self.marked_games.clear();
        self.selected = self.selected.min(self.games.len().saturating_sub(1));
        if self.filtered.is_empty() {
            self.list.select(None);
        } else {
            self.list.select(Some(
                self.filtered
                    .iter()
                    .position(|&index| index == self.selected)
                    .unwrap_or(0),
            ));
        }
        self.dirty = self.draft != self.original;
        self.valid = true;
        Ok(())
    }

    fn delete_selected_game(&mut self) {
        let Ok(range) = game_range(&self.draft, self.selected) else {
            self.message = "Could not locate the game".into();
            return;
        };
        self.push_undo();
        self.draft.replace_range(range, "");
        match self.reload_draft() {
            Ok(()) => self.message = "Game removed; use :w for save".into(),
            Err(error) => self.message = format!("Could not delete: {error}"),
        }
    }

    fn push_undo(&mut self) {
        self.undo.push(self.draft.clone());
        if self.undo.len() > 100 {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    fn undo_change(&mut self) {
        if let Some(previous) = self.undo.pop() {
            self.redo.push(self.draft.clone());
            self.draft = previous;
            match self.reload_draft() {
                Ok(()) => self.message = "Cambio deshecho".into(),
                Err(error) => self.message = error,
            }
        } else {
            self.message = "No changes for undo".into();
        }
    }

    fn redo_change(&mut self) {
        if let Some(next) = self.redo.pop() {
            self.undo.push(self.draft.clone());
            self.draft = next;
            match self.reload_draft() {
                Ok(()) => self.message = "Cambio rehecho".into(),
                Err(error) => self.message = error,
            }
        } else {
            self.message = "No changes for redo".into();
        }
    }
}

fn run_tui(path: &Path) -> Result<(), Box<dyn Error>> {
    let original = fs::read_to_string(path)?;
    let games = parse_games(Cursor::new(original.as_bytes()))?;
    let mut app = App::new(games, path.to_path_buf(), original);
    app.theme = load_theme()?;
    let config = config::load()?;
    app.engine.path = config.engine_path;
    app.engine.depth = config.engine_depth;
    app.engine.threads = config.engine_threads;
    app.engine.hash_mb = config.engine_hash_mb;
    app.engine.multipv = config.engine_multipv;
    app.engine.enabled = config.engine_enabled && !app.engine.path.is_empty();
    let mut terminal = ratatui::init();
    let result = tui_loop(&mut terminal, &mut app)?;
    ratatui::restore();
    match result {
        Action::Quit => Ok(()),
    }
}

enum Action {
    Quit,
}

fn temporary_file(directory: &Path) -> io::Result<(PathBuf, File)> {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    for attempt in 0..100 {
        let path = directory.join(format!(
            ".pgnix-{}-{nonce}-{attempt}.pgn",
            std::process::id()
        ));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not create the temporary file",
    ))
}

fn save_draft(app: &mut App) -> Result<(), Box<dyn Error>> {
    if !app.valid {
        return Err("fix the PGN before saving".into());
    }
    if fs::symlink_metadata(&app.path)?.file_type().is_symlink() {
        return Err("cannot save over a symbolic link".into());
    }
    if fs::read_to_string(&app.path)? != app.original {
        return Err("the file changed outside pgnix; it was not overwritten".into());
    }
    let directory = app
        .path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let (path, mut file) = temporary_file(directory)?;
    let result = (|| -> io::Result<()> {
        file.set_permissions(fs::metadata(&app.path)?.permissions())?;
        file.write_all(app.draft.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&path, &app.path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&path);
    }
    result?;
    app.original.clone_from(&app.draft);
    app.dirty = false;
    Ok(())
}

fn tui_loop(terminal: &mut DefaultTerminal, app: &mut App) -> io::Result<Action> {
    loop {
        app.poll_full_analysis();
        let position =
            (app.screen == Screen::Game).then(|| &app.games[app.selected].nodes[app.node].position);
        app.engine.sync(position);
        app.engine.update();
        terminal.draw(|frame| draw(frame, app))?;
        if !event::poll(Duration::from_millis(100))? {
            continue;
        }
        if let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press
        {
            if let Some(job) = &app.full_analysis {
                if key.code == KeyCode::Esc {
                    job.canceled.store(true, Ordering::Relaxed);
                    app.message = "Cancelando analysis…".into();
                }
                continue;
            }
            if app.opening_explorer.is_some() {
                match key.code {
                    KeyCode::Esc | KeyCode::Char('b') => app.opening_explorer = None,
                    KeyCode::Up | KeyCode::Char('k') => {
                        if let Some(explorer) = &mut app.opening_explorer {
                            explorer.selected = explorer.selected.saturating_sub(1);
                        }
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        if let Some(explorer) = &mut app.opening_explorer
                            && !explorer.rows.is_empty()
                        {
                            explorer.selected =
                                (explorer.selected + 1).min(explorer.rows.len() - 1);
                        }
                    }
                    KeyCode::Enter => {
                        let selected_san = app
                            .opening_explorer
                            .as_ref()
                            .and_then(|explorer| explorer.rows.get(explorer.selected))
                            .map(|row| row.san.clone());
                        app.opening_explorer = None;
                        if let Some(san) = selected_san
                            && let Err(error) = app.add_move(&san)
                        {
                            app.message = error;
                        }
                    }
                    _ => {}
                }
                continue;
            }
            if app.mode == Mode::Command {
                let command = app.command.get_or_insert_with(String::new);
                match key.code {
                    KeyCode::Esc => {
                        app.command = None;
                        app.mode = Mode::Normal;
                    }
                    KeyCode::Backspace => {
                        command.pop();
                    }
                    KeyCode::Char(c) => command.push(c),
                    KeyCode::Enter => {
                        let command = app.command.take().unwrap_or_default();
                        app.mode = Mode::Normal;
                        match command.trim() {
                            "q!" => return Ok(Action::Quit),
                            "q" if !app.dirty => return Ok(Action::Quit),
                            "q" => app.message = "Hay changes sin save; use :w or :q!".into(),
                            "w" | "wq" => match save_draft(app) {
                                Ok(()) if command.trim() == "wq" => return Ok(Action::Quit),
                                Ok(()) => app.message = "File saved".into(),
                                Err(error) => app.message = format!("Could not save: {error}"),
                            },
                            text if text.starts_with("export ") => {
                                app.export_selected(text["export ".len()..].trim());
                            }
                            "position delete" => {
                                app.clear_position_search();
                                app.message = "Filtro of position deleted".into();
                            }
                            "engine on" => {
                                if app.engine.path.is_empty() {
                                    app.message =
                                        "Configure :engine path /path/to/engine first".into();
                                } else {
                                    let config = config::Config {
                                        engine_path: app.engine.path.clone(),
                                        engine_depth: app.engine.depth,
                                        engine_enabled: true,
                                        engine_threads: app.engine.threads,
                                        engine_hash_mb: app.engine.hash_mb,
                                        engine_multipv: app.engine.multipv,
                                    };
                                    match config::save(&config) {
                                        Ok(()) => {
                                            app.engine.enabled = true;
                                            app.engine.stop();
                                            app.message = "Engine enabled and saved".into();
                                        }
                                        Err(error) => {
                                            app.message =
                                                format!("Could not save la configuration: {error}")
                                        }
                                    }
                                }
                            }
                            "engine configure" => app.open_engine_popup(),
                            "engine off" => {
                                let config = config::Config {
                                    engine_path: app.engine.path.clone(),
                                    engine_depth: app.engine.depth,
                                    engine_enabled: false,
                                    engine_threads: app.engine.threads,
                                    engine_hash_mb: app.engine.hash_mb,
                                    engine_multipv: app.engine.multipv,
                                };
                                match config::save(&config) {
                                    Ok(()) => {
                                        app.engine.enabled = false;
                                        app.engine.stop();
                                        app.engine.status = "Desactivado".into();
                                        app.message = "Engine Disabled and saved".into();
                                    }
                                    Err(error) => {
                                        app.message =
                                            format!("Could not save la configuration: {error}")
                                    }
                                }
                            }
                            text if text.starts_with("engine path ") => {
                                let path = text["engine path ".len()..].trim();
                                if path.is_empty() {
                                    app.message = "Enter the executable path".into();
                                } else {
                                    let config = config::Config {
                                        engine_path: path.to_owned(),
                                        engine_depth: app.engine.depth,
                                        engine_enabled: app.engine.enabled,
                                        engine_threads: app.engine.threads,
                                        engine_hash_mb: app.engine.hash_mb,
                                        engine_multipv: app.engine.multipv,
                                    };
                                    match config::save(&config) {
                                        Ok(()) => {
                                            app.engine.stop();
                                            app.engine.path = config.engine_path;
                                            app.message = "Ruta of the engine saved".into();
                                        }
                                        Err(error) => {
                                            app.message =
                                                format!("Could not save la configuration: {error}")
                                        }
                                    }
                                }
                            }
                            text if text.starts_with("engine depth ") => {
                                match text["engine depth ".len()..].trim().parse::<u8>() {
                                    Ok(depth @ 1..=64) => {
                                        let config = config::Config {
                                            engine_path: app.engine.path.clone(),
                                            engine_depth: depth,
                                            engine_enabled: app.engine.enabled,
                                            engine_threads: app.engine.threads,
                                            engine_hash_mb: app.engine.hash_mb,
                                            engine_multipv: app.engine.multipv,
                                        };
                                        match config::save(&config) {
                                            Ok(()) => {
                                                app.engine.depth = depth;
                                                app.engine.stop();
                                                app.message =
                                                    format!("Depth saved: {depth}");
                                            }
                                            Err(error) => {
                                                app.message = format!(
                                                    "Could not save the configuration: {error}"
                                                )
                                            }
                                        }
                                    }
                                    _ => {
                                        app.message =
                                            "Depth debe estar between 1 and 64".into()
                                    }
                                }
                            }
                            text if text.starts_with("engine threads ") => {
                                match text["engine threads ".len()..].trim().parse::<u8>() {
                                    Ok(threads @ 1..=64) => {
                                        let config = config::Config {
                                            engine_path: app.engine.path.clone(),
                                            engine_depth: app.engine.depth,
                                            engine_enabled: app.engine.enabled,
                                            engine_threads: threads,
                                            engine_hash_mb: app.engine.hash_mb,
                                            engine_multipv: app.engine.multipv,
                                        };
                                        match config::save(&config) {
                                            Ok(()) => {
                                                app.engine.threads = threads;
                                                app.engine.stop();
                                                app.message = format!("Threads of the engine: {threads}");
                                            }
                                            Err(error) => {
                                                app.message = format!("Could not save: {error}")
                                            }
                                        }
                                    }
                                    _ => app.message = "Threads deben estar between 1 and 64".into(),
                                }
                            }
                            text if text.starts_with("engine memory ") => {
                                match text["engine memory ".len()..].trim().parse::<u16>() {
                                    Ok(hash_mb @ 16..=4096) => {
                                        let config = config::Config {
                                            engine_path: app.engine.path.clone(),
                                            engine_depth: app.engine.depth,
                                            engine_enabled: app.engine.enabled,
                                            engine_threads: app.engine.threads,
                                            engine_hash_mb: hash_mb,
                                            engine_multipv: app.engine.multipv,
                                        };
                                        match config::save(&config) {
                                            Ok(()) => {
                                                app.engine.hash_mb = hash_mb;
                                                app.engine.stop();
                                                app.message =
                                                    format!("Engine memory: {hash_mb} MB");
                                            }
                                            Err(error) => {
                                                app.message = format!("Could not save: {error}")
                                            }
                                        }
                                    }
                                    _ => {
                                        app.message =
                                            "The memory debe estar between 16 and 4096 MB".into()
                                    }
                                }
                            }
                            text if text.starts_with("engine variations ") => {
                                match text["engine variations ".len()..].trim().parse::<u8>() {
                                    Ok(multipv @ 1..=8) => {
                                        let config = config::Config {
                                            engine_path: app.engine.path.clone(),
                                            engine_depth: app.engine.depth,
                                            engine_enabled: app.engine.enabled,
                                            engine_threads: app.engine.threads,
                                            engine_hash_mb: app.engine.hash_mb,
                                            engine_multipv: multipv,
                                        };
                                        match config::save(&config) {
                                            Ok(()) => {
                                                app.engine.multipv = multipv;
                                                app.engine.stop();
                                                app.message = format!(
                                                    "Engine candidate lines: {multipv}"
                                                );
                                            }
                                            Err(error) => {
                                                app.message = format!("Could not save: {error}")
                                            }
                                        }
                                    }
                                    _ => {
                                        app.message = "Variations deben estar between 1 and 8".into()
                                    }
                                }
                            }
                            _ => app.message = format!("Comando unknown: :{command}"),
                        }
                    }
                    _ => {}
                }
                continue;
            }
            if let Some(popup) = &mut app.popup {
                match key.code {
                    KeyCode::Esc => app.popup = None,
                    KeyCode::Tab | KeyCode::Down => {
                        popup.selected = (popup.selected + 1) % popup.fields.len();
                        popup.cursor = popup.fields[popup.selected].1.len();
                    }
                    KeyCode::BackTab | KeyCode::Up => {
                        popup.selected = popup
                            .selected
                            .checked_sub(1)
                            .unwrap_or(popup.fields.len() - 1);
                        popup.cursor = popup.fields[popup.selected].1.len();
                    }
                    KeyCode::Backspace => {
                        if popup.cursor > 0 {
                            let value = &mut popup.fields[popup.selected].1;
                            let previous = value[..popup.cursor]
                                .char_indices()
                                .next_back()
                                .map(|(index, _)| index)
                                .unwrap_or(0);
                            value.replace_range(previous..popup.cursor, "");
                            popup.cursor = previous;
                        }
                    }
                    KeyCode::Delete => {
                        let value = &mut popup.fields[popup.selected].1;
                        if popup.cursor < value.len() {
                            let next = value[popup.cursor..]
                                .char_indices()
                                .nth(1)
                                .map(|(offset, _)| popup.cursor + offset)
                                .unwrap_or(value.len());
                            value.replace_range(popup.cursor..next, "");
                        }
                    }
                    KeyCode::Left => {
                        popup.cursor = popup.fields[popup.selected].1[..popup.cursor]
                            .char_indices()
                            .next_back()
                            .map(|(index, _)| index)
                            .unwrap_or(0);
                    }
                    KeyCode::Right => {
                        let value = &popup.fields[popup.selected].1;
                        popup.cursor = value[popup.cursor..]
                            .char_indices()
                            .nth(1)
                            .map(|(offset, _)| popup.cursor + offset)
                            .unwrap_or(value.len());
                    }
                    KeyCode::Home => popup.cursor = 0,
                    KeyCode::End => popup.cursor = popup.fields[popup.selected].1.len(),
                    KeyCode::Char(c) => {
                        popup.fields[popup.selected].1.insert(popup.cursor, c);
                        popup.cursor += c.len_utf8();
                    }
                    KeyCode::Enter => {
                        let result = if popup.engine_config {
                            app.commit_engine_popup()
                        } else {
                            app.commit_metadata_popup()
                        };
                        if let Err(error) = result {
                            app.message = error;
                        }
                    }
                    _ => {}
                }
                continue;
            }
            if app.confirm_delete {
                match key.code {
                    KeyCode::Char('y' | 'Y') | KeyCode::Enter => {
                        app.confirm_delete = false;
                        app.delete_selected_game();
                    }
                    _ => app.confirm_delete = false,
                }
                continue;
            }
            if app.confirm_delete_move {
                match key.code {
                    KeyCode::Char('y' | 'Y') | KeyCode::Enter => {
                        app.confirm_delete_move = false;
                        match app.delete_move() {
                            Ok(()) => app.message = "Variante removed".into(),
                            Err(error) => app.message = error,
                        }
                    }
                    _ => app.confirm_delete_move = false,
                }
                continue;
            }
            if let Some(ply) = app.engine_preview {
                match key.code {
                    KeyCode::Esc | KeyCode::Char('v') => {
                        app.engine_preview = None;
                        app.message = "Preview of the engine cerrada".into();
                    }
                    KeyCode::Left | KeyCode::Char('h') => {
                        app.engine_preview = Some(ply.saturating_sub(1));
                    }
                    KeyCode::Right | KeyCode::Char('l') => {
                        app.engine_preview = Some(
                            (ply + 1).min(app.engine.principal_variation.len().saturating_sub(1)),
                        );
                    }
                    KeyCode::Enter => {
                        let variation = app.engine.principal_variation.clone();
                        for san in variation {
                            if let Err(error) = app.add_move(&san) {
                                app.message = format!("Variante incompleta: {error}");
                                break;
                            }
                        }
                        app.engine_preview = None;
                    }
                    _ => {}
                }
                continue;
            }
            if app.mode == Mode::Search {
                match key.code {
                    KeyCode::Esc => {
                        app.input.clear();
                        app.input_cursor = 0;
                        app.mode = Mode::Normal;
                    }
                    KeyCode::Backspace => {
                        input_backspace(&mut app.input, &mut app.input_cursor);
                    }
                    KeyCode::Delete => input_delete(&mut app.input, app.input_cursor),
                    KeyCode::Left => input_move_left(&app.input, &mut app.input_cursor),
                    KeyCode::Right => input_move_right(&app.input, &mut app.input_cursor),
                    KeyCode::Home => app.input_cursor = 0,
                    KeyCode::End => app.input_cursor = app.input.len(),
                    KeyCode::Char(c) => {
                        app.input.insert(app.input_cursor, c);
                        app.input_cursor += c.len_utf8();
                    }
                    KeyCode::Enter => {
                        app.search.clone_from(&app.input);
                        app.apply_search();
                        app.input.clear();
                        app.input_cursor = 0;
                        app.mode = Mode::Normal;
                    }
                    _ => {}
                }
                continue;
            }
            if app.mode == Mode::Insert {
                match key.code {
                    KeyCode::Esc => {
                        app.input.clear();
                        app.input_cursor = 0;
                        app.mode = Mode::Normal;
                        app.message = "Modo normal".into();
                    }
                    KeyCode::Left if app.input.is_empty() => app.move_ply(-1),
                    KeyCode::Right if app.input.is_empty() => app.move_ply(1),
                    KeyCode::Up if app.input.is_empty() => app.select_variation(-1),
                    KeyCode::Down if app.input.is_empty() => app.select_variation(1),
                    KeyCode::Left => input_move_left(&app.input, &mut app.input_cursor),
                    KeyCode::Right => input_move_right(&app.input, &mut app.input_cursor),
                    KeyCode::Home => app.input_cursor = 0,
                    KeyCode::End => app.input_cursor = app.input.len(),
                    KeyCode::Backspace => {
                        input_backspace(&mut app.input, &mut app.input_cursor);
                    }
                    KeyCode::Delete => input_delete(&mut app.input, app.input_cursor),
                    KeyCode::Char(c) => {
                        app.input.insert(app.input_cursor, c);
                        app.input_cursor += c.len_utf8();
                    }
                    KeyCode::Enter => {
                        let input = app.input.trim().to_owned();
                        let result = if input == "/delete!" {
                            app.confirm_delete_move = true;
                            Ok(())
                        } else if input == "/delete-comment" {
                            app.delete_last_comment()
                        } else if let Some(value) = input.strip_prefix("/edit ") {
                            app.edit_move(value.trim())
                        } else if let Some(value) = input.strip_prefix("/edit-comment ") {
                            app.edit_last_comment(value.trim().to_owned())
                        } else if let Some(value) = input.strip_prefix("/comment ") {
                            app.add_comment(value.trim().to_owned())
                        } else if let Some(value) = input.strip_prefix("/nag ") {
                            app.add_nag(value.trim())
                        } else if let Some(value) = input.strip_prefix("/header ") {
                            app.set_tag(value.trim())
                        } else if input.starts_with('/') {
                            Err("Comando unknown: use /edit, /delete!, /comment or /header".into())
                        } else {
                            app.add_move(&input)
                        };
                        match result {
                            Ok(()) => {
                                app.input.clear();
                                app.input_cursor = 0;
                                app.message = "Cambio aplicado".into();
                            }
                            Err(error) => app.message = error,
                        }
                    }
                    _ => {}
                }
                continue;
            }
            match key.code {
                KeyCode::Char(':') => {
                    app.command = Some(String::new());
                    app.mode = Mode::Command;
                }
                KeyCode::Char('/') if app.screen == Screen::Games => {
                    app.input.clear();
                    app.input_cursor = 0;
                    app.mode = Mode::Search;
                }
                KeyCode::Char('a') if app.screen == Screen::Games => {
                    app.open_metadata_popup(true);
                }
                KeyCode::Char('A') if app.screen == Screen::Games && !app.filtered.is_empty() => {
                    app.start_full_analysis();
                }
                KeyCode::Char('M') => app.open_engine_popup(),
                KeyCode::Char('p') if app.screen == Screen::Game => {
                    app.search_current_position();
                }
                KeyCode::Char('b') if app.screen == Screen::Game => {
                    app.open_opening_explorer();
                }
                KeyCode::Char('x') if app.screen == Screen::Game => {
                    app.jump_analysis_error();
                }
                KeyCode::Char('e') if app.screen == Screen::Games && !app.filtered.is_empty() => {
                    app.open_metadata_popup(false);
                }
                KeyCode::Char('d') if app.screen == Screen::Games && !app.filtered.is_empty() => {
                    app.confirm_delete = true;
                }
                KeyCode::Char(' ') if app.screen == Screen::Games && !app.filtered.is_empty() => {
                    let selected_index = app.list.selected().unwrap_or(0);
                    if let Some(&game_index) = app.filtered.get(selected_index)
                        && !app.marked_games.insert(game_index)
                    {
                        app.marked_games.remove(&game_index);
                    }
                }
                KeyCode::Char('o') if app.screen == Screen::Games => {
                    app.sort_mode = (app.sort_mode + 1) % 4;
                    app.sort_filtered();
                    app.message = match app.sort_mode {
                        1 => "Orden: players".into(),
                        2 => "Orden: fecha".into(),
                        3 => "Orden: result".into(),
                        _ => "Orden: PGN original".into(),
                    };
                }
                KeyCode::Char('[') if app.screen == Screen::Games => {
                    app.metadata_scroll = app.metadata_scroll.saturating_sub(1);
                }
                KeyCode::Char(']') if app.screen == Screen::Games => {
                    app.metadata_scroll = app.metadata_scroll.saturating_add(1);
                }
                KeyCode::Char('s') => match save_draft(app) {
                    Ok(()) => app.message = "File saved".into(),
                    Err(error) => app.message = format!("Could not save: {error}"),
                },
                KeyCode::PageDown if app.screen == Screen::Games => app.select_game(10),
                KeyCode::PageUp if app.screen == Screen::Games => app.select_game(-10),
                KeyCode::PageDown if app.screen == Screen::Game => {
                    app.comment_scroll = app.comment_scroll.saturating_add(3);
                }
                KeyCode::PageUp if app.screen == Screen::Game => {
                    app.comment_scroll = app.comment_scroll.saturating_sub(3);
                }
                KeyCode::Char('u') => app.undo_change(),
                KeyCode::Char('U') => app.redo_change(),
                KeyCode::Char('?') => app.show_help = !app.show_help,
                KeyCode::Char('i') if app.screen == Screen::Game => {
                    app.mode = Mode::Insert;
                    app.message =
                        "SAN + Enter · flechas navegar · /edit SAN · /delete! · Esc exit".into();
                }
                KeyCode::Char('c') if app.screen == Screen::Game => {
                    app.mode = Mode::Insert;
                    app.input = "/comment ".into();
                    app.input_cursor = app.input.len();
                    app.message =
                        "Add a comment or [%cal]/[%csl] · Enter apply · Esc cancel".into();
                }
                KeyCode::Char('C') if app.screen == Screen::Game => {
                    app.mode = Mode::Insert;
                    let previous = app.games[app.selected].nodes[app.node]
                        .comments
                        .last()
                        .cloned();
                    if let Some(previous) = previous {
                        app.input = format!("/edit-comment {previous}");
                        app.input_cursor = app.input.len();
                        app.message =
                            "Edit the last comment · Enter apply · Esc cancel".into();
                    } else {
                        app.input = "/comment ".into();
                        app.input_cursor = app.input.len();
                        app.message = "There was no comment; write a new one".into();
                    }
                }
                KeyCode::Char('r') if app.screen == Screen::Game => {
                    app.flipped = !app.flipped;
                    app.message = if app.flipped {
                        "Tablero girado · Black abajo".into()
                    } else {
                        "Tablero normal · White abajo".into()
                    };
                }
                KeyCode::Char('n') if app.screen == Screen::Game => app.jump_annotation(1),
                KeyCode::Char('N') if app.screen == Screen::Game => app.jump_annotation(-1),
                KeyCode::Char(c @ '1'..='8') if app.screen == Screen::Game => {
                    let index = usize::from(c as u8 - b'1');
                    if app.engine.select_candidate(index) {
                        app.engine_preview = None;
                        app.message = format!("Candidate line {} selected", index + 1);
                    }
                }
                KeyCode::Char('v')
                    if app.screen == Screen::Game && !app.engine.principal_variation.is_empty() =>
                {
                    app.engine_preview = Some(0);
                    app.message =
                        "Preview engine · ←/→ recorrer · Enter add variation · Esc exit"
                            .into();
                }
                KeyCode::Char('q') if !app.dirty => return Ok(Action::Quit),
                KeyCode::Char('q') => app.message = "Hay changes sin save; use :w or :q!".into(),
                KeyCode::Enter if app.screen == Screen::Games && !app.filtered.is_empty() => {
                    app.screen = Screen::Game;
                    app.message = "←/→ moves · [/] variations · i edit · Esc back".into();
                }
                KeyCode::Esc if app.screen == Screen::Game => {
                    app.screen = Screen::Games;
                    app.message =
                        "↑/↓ select · Enter open · a add · e edit · d delete · / search"
                            .into();
                }
                KeyCode::Down | KeyCode::Char('j') if app.screen == Screen::Games => {
                    app.select_game(1)
                }
                KeyCode::Up | KeyCode::Char('k') if app.screen == Screen::Games => {
                    app.select_game(-1)
                }
                KeyCode::Right | KeyCode::Char('l') | KeyCode::Char(' ')
                    if app.screen == Screen::Game =>
                {
                    app.move_ply(1)
                }
                KeyCode::Left | KeyCode::Char('h') if app.screen == Screen::Game => {
                    app.move_ply(-1)
                }
                KeyCode::Char('[') if app.screen == Screen::Game => app.select_variation(-1),
                KeyCode::Char(']') if app.screen == Screen::Game => app.select_variation(1),
                KeyCode::Char('g') | KeyCode::Home if app.screen == Screen::Game => {
                    app.ply = 0;
                    app.node = 0;
                }
                KeyCode::Char('G') | KeyCode::End if app.screen == Screen::Game => {
                    while !app.games[app.selected].nodes[app.node].children.is_empty() {
                        app.move_ply(1);
                    }
                }
                _ => {}
            }
        }
    }
}

fn draw(frame: &mut Frame, app: &mut App) {
    let theme = &app.theme;
    let base = Style::default().fg(theme.foreground).bg(theme.background);
    let borders = Style::default().fg(theme.border);
    frame.render_widget(Block::default().style(base), frame.area());
    let compact = frame.area().height < 32;
    let outer = Layout::vertical([
        Constraint::Length(if compact { 1 } else { 3 }),
        Constraint::Min(10),
        Constraint::Length(if compact { 1 } else { 3 }),
    ])
    .split(frame.area());
    frame.render_widget(
        Paragraph::new(" ♞ PGNIX  ·  explorador PGN")
            .style(base.fg(theme.title).add_modifier(Modifier::BOLD))
            .block(Block::default().border_style(borders).borders(if compact {
                Borders::NONE
            } else {
                Borders::ALL
            })),
        outer[0],
    );

    if app.screen == Screen::Games {
        let (games_area, metadata_area) = games_layout(outer[1]);
        let marked_background = if theme.selection_background == UiColor::Reset {
            UiColor::Indexed(24)
        } else {
            theme.selection_background
        };
        let items = app.filtered.iter().map(|&index| {
            let marked = app.marked_games.contains(&index);
            let marker = if marked { "◆" } else { " " };
            let item = ListItem::new(format!(
                "{marker} {:>4}  {} – {}  ·  {}",
                index + 1,
                app.games[index].tag("White"),
                app.games[index].tag("Black"),
                app.games[index].tag("Result")
            ));
            if marked {
                item.style(Style::default().fg(theme.foreground).bg(marked_background))
            } else {
                item
            }
        });
        let list = List::new(items)
            .block(
                Block::default()
                    .border_style(borders)
                    .title(format!(
                        " Games ({}/{}){} · Enter open ",
                        app.filtered.len(),
                        app.games.len(),
                        if app.position_filter.is_some() {
                            " · position"
                        } else {
                            ""
                        }
                    ))
                    .borders(Borders::ALL),
            )
            .highlight_symbol("▶ ")
            .highlight_style(selection_style(theme));
        frame.render_stateful_widget(list, games_area, &mut app.list);
        if let Some(index) = app.filtered.get(app.list.selected().unwrap_or(0)) {
            draw_game_metadata(
                frame,
                metadata_area,
                &app.games[*index],
                app.metadata_scroll,
                theme,
            );
        }
    } else {
        let (board_panel, pgn_panel) = content_layout(outer[1]);
        let block = Block::default()
            .title(" Tablero ")
            .border_style(borders)
            .borders(Borders::ALL);
        let board_area = block.inner(board_panel);
        frame.render_widget(block, board_panel);
        let game = &app.games[app.selected];
        let node = &game.nodes[app.node];
        let preview_position = app.engine_preview.map(|ply| {
            preview_line_position(
                &node.position,
                &app.engine.principal_variation,
                ply.saturating_add(1),
            )
        });
        let empty_annotations = Annotations::default();
        let board_position = preview_position.as_ref().unwrap_or(&node.position);
        let board_annotations = if preview_position.is_some() {
            &empty_annotations
        } else {
            &node.annotations
        };
        frame.render_widget(
            Board {
                position: board_position,
                annotations: board_annotations,
                theme,
                flipped: app.flipped,
            },
            board_area,
        );
        draw_player_labels(frame, board_area, game, app.flipped, theme);
        let (mut lines, selected_row) = tree_lines(game, app.node, theme);
        let mut comment_lines = evaluation_comment(&node.comments)
            .map(|evaluation| {
                vec![Line::styled(
                    evaluation,
                    Style::default()
                        .fg(theme.title)
                        .add_modifier(Modifier::BOLD),
                )]
            })
            .unwrap_or_default();
        comment_lines.extend(
            node.comments
                .iter()
                .filter_map(|comment| visible_comment(comment))
                .map(Line::from)
                .collect::<Vec<_>>(),
        );
        let show_comments = !comment_lines.is_empty();
        let mut constraints = Vec::new();
        if app.engine.enabled {
            constraints.push(Constraint::Length(7));
        }
        constraints.push(Constraint::Min(0));
        if show_comments {
            constraints.push(Constraint::Length(
                (comment_lines.len() as u16 + 2).clamp(3, 6),
            ));
        }
        let panels = Layout::vertical(constraints).split(pgn_panel);
        let mut panel_index = 0;
        if app.engine.enabled {
            engine_panel::draw_horizontal(frame, panels[panel_index], &app.engine, theme);
            panel_index += 1;
        }
        let tree_area = panels[panel_index];
        let visible_rows = tree_area.height.saturating_sub(2) as usize;
        let scroll = selected_row
            .saturating_sub(visible_rows.saturating_sub(1))
            .min(u16::MAX as usize) as u16;
        frame.render_widget(
            Paragraph::new(std::mem::take(&mut lines))
                .scroll((scroll, 0))
                .block(
                    Block::default()
                        .border_style(borders)
                        .title(" Move tree · [/] variations ")
                        .borders(Borders::ALL),
                ),
            tree_area,
        );
        if show_comments {
            frame.render_widget(
                Paragraph::new(comment_lines)
                    .scroll((app.comment_scroll, 0))
                    .wrap(Wrap { trim: false })
                    .block(
                        Block::default()
                            .title(" Comments ")
                            .borders(Borders::ALL)
                            .border_style(borders),
                    ),
                panels[panel_index + 1],
            );
        }
    }

    frame.render_widget(
        Paragraph::new(if app.mode == Mode::Command {
            format!(":{}", app.command.as_deref().unwrap_or_default())
        } else if app.mode == Mode::Search {
            format!(
                "/{}│{}",
                &app.input[..app.input_cursor],
                &app.input[app.input_cursor..]
            )
        } else if app.mode == Mode::Insert {
            format!(
                " INSERT {}│{}  ·  {}",
                &app.input[..app.input_cursor],
                &app.input[app.input_cursor..],
                app.message
            )
        } else {
            format!(
                " NORMAL{} · {}",
                if app.dirty { " [+]" } else { "" },
                app.message
            )
        })
        .style(base.fg(theme.status).add_modifier(Modifier::DIM))
        .block(Block::default().border_style(borders).borders(if compact {
            Borders::NONE
        } else {
            Borders::ALL
        })),
        outer[2],
    );
    if let Some(popup) = &app.popup {
        draw_metadata_popup(frame, frame.area(), popup, theme);
    }
    if app.confirm_delete {
        draw_notice(
            frame,
            frame.area(),
            "Delete the selected game?  y: confirm · any other key: cancel",
            theme,
        );
    }
    if app.confirm_delete_move {
        draw_notice(
            frame,
            frame.area(),
            "¿Eliminar this move and todas sus continuaciones?  and: confirm · any other key: cancel",
            theme,
        );
    }
    if let Some(job) = &app.full_analysis {
        let ratio = if job.total == 0 {
            0.0
        } else {
            job.completed as f64 / job.total as f64
        };
        let width = 66.min(frame.area().width.saturating_sub(4));
        let progress_area = Rect {
            x: frame.area().x + (frame.area().width - width) / 2,
            y: frame.area().y + frame.area().height / 2,
            width,
            height: 3.min(frame.area().height),
        };
        frame.render_widget(Clear, progress_area);
        frame.render_widget(
            Gauge::default()
                .block(
                    Block::default()
                        .title(" Analyzing game · Esc cancela ")
                        .borders(Borders::ALL)
                        .border_style(Style::default().fg(theme.title)),
                )
                .gauge_style(Style::default().fg(theme.status).bg(theme.background))
                .ratio(ratio.clamp(0.0, 1.0))
                .label(format!("{} / {} positions", job.completed, job.total)),
            progress_area,
        );
    }
    if app.show_help {
        draw_notice(
            frame,
            frame.area(),
            "Help\nList: ↑/↓ or j/k move · A analyze game · M configure engine · Space mark for export · Enter open · a add · e edit · d delete · o sort · [/ ] scroll data · / search\nGame: PageUp/Down comments · p search position · b openings · x review errors · ←/→ moves · [/] variations · 1-8 engine · v PV · n/N annotations · g/G start/end · r rotate · i edit · c/C comments\nGlobal: :w save · :q exit · :q! discard · u undo · U redo · ? close help",
            theme,
        );
    }
    if let Some(explorer) = &app.opening_explorer {
        draw_opening_explorer(frame, frame.area(), explorer, theme);
    }
}

fn draw_opening_explorer(frame: &mut Frame, area: Rect, explorer: &OpeningExplorer, theme: &Theme) {
    let width = 72.min(area.width.saturating_sub(2));
    let height = (explorer.rows.len() as u16 + 4).min(area.height.saturating_sub(2));
    let popup = Rect {
        x: area.x + area.width.saturating_sub(width) / 2,
        y: area.y + area.height.saturating_sub(height) / 2,
        width,
        height,
    };
    let mut lines = vec![Line::from("Move   Games   Blancas   Tablas   Negras")];
    for (index, row) in explorer.rows.iter().enumerate() {
        let scored = row.white_wins + row.draws + row.black_wins;
        let pct = |value: usize| match (value * 100).checked_div(scored) {
            Some(percent) => format!("{percent:>3}% "),
            None => "  — ".to_owned(),
        };
        let marker = if index == explorer.selected {
            "▶ "
        } else {
            "  "
        };
        lines.push(Line::from(format!(
            "{marker}{:<7} {:>7}   {}   {}   {}",
            row.san,
            row.games,
            pct(row.white_wins),
            pct(row.draws),
            pct(row.black_wins)
        )));
    }
    if explorer.rows.is_empty() {
        lines.push(Line::from("No games that contengan this position."));
    }
    frame.render_widget(Clear, popup);
    frame.render_widget(
        Paragraph::new(lines)
            .style(Style::default().fg(theme.foreground))
            .block(
                Block::default()
                    .title(" Explorador of openings · ↑/↓ select · Enter jugar · Esc cerrar ")
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(theme.title)),
            ),
        popup,
    );
}

fn draw_notice(frame: &mut Frame, area: Rect, text: &str, theme: &Theme) {
    let width = 76.min(area.width.saturating_sub(4));
    let height = 8.min(area.height.saturating_sub(2));
    let notice_area = Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    };
    frame.render_widget(Clear, notice_area);
    frame.render_widget(
        Paragraph::new(text).wrap(Wrap { trim: true }).block(
            Block::default()
                .title(" Confirmation / help ")
                .borders(Borders::ALL)
                .border_style(Style::default().fg(theme.title)),
        ),
        notice_area,
    );
}

fn draw_metadata_popup(frame: &mut Frame, area: Rect, popup: &MetadataPopup, theme: &Theme) {
    let width = 58.min(area.width.saturating_sub(4));
    let height = (popup.fields.len() as u16 + 4).min(area.height.saturating_sub(2));
    let popup_area = Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    };
    let lines = popup
        .fields
        .iter()
        .enumerate()
        .map(|(index, (key, value))| {
            let marker = if index == popup.selected {
                "▶ "
            } else {
                "  "
            };
            let value = if index == popup.selected {
                format!("{}│{}", &value[..popup.cursor], &value[popup.cursor..])
            } else {
                value.clone()
            };
            Line::from(format!("{marker}{key:<24} {value}"))
        })
        .collect::<Vec<_>>();
    frame.render_widget(Clear, popup_area);
    frame.render_widget(
        Paragraph::new(lines)
            .scroll((
                popup
                    .selected
                    .saturating_sub(usize::from(height.saturating_sub(4))) as u16,
                0,
            ))
            .style(Style::default().fg(theme.foreground))
            .block(
                Block::default()
                    .title(if popup.engine_config {
                        " Configure analysis engine "
                    } else if popup.new_game {
                        " Nueva game "
                    } else {
                        " Edit headers "
                    })
                    .border_style(Style::default().fg(theme.title))
                    .borders(Borders::ALL),
            ),
        popup_area,
    );
}

fn selection_style(theme: &Theme) -> Style {
    let style = Style::default().add_modifier(Modifier::BOLD);
    if theme.selection_foreground == UiColor::Reset && theme.selection_background == UiColor::Reset
    {
        style.add_modifier(Modifier::REVERSED)
    } else {
        style
            .fg(theme.selection_foreground)
            .bg(theme.selection_background)
    }
}

fn content_layout(area: Rect) -> (Rect, Rect) {
    if area.width >= 66 {
        let columns = Layout::horizontal([Constraint::Length(42), Constraint::Min(0)]).split(area);
        (columns[0], columns[1])
    } else {
        let rows = Layout::vertical([Constraint::Length(28), Constraint::Min(0)]).split(area);
        (rows[0], rows[1])
    }
}

fn games_layout(area: Rect) -> (Rect, Rect) {
    if area.width >= 80 {
        let columns = Layout::horizontal([Constraint::Min(0), Constraint::Length(36)]).split(area);
        (columns[0], columns[1])
    } else {
        let rows = Layout::vertical([Constraint::Min(10), Constraint::Length(10)]).split(area);
        (rows[0], rows[1])
    }
}

fn draw_game_metadata(frame: &mut Frame, area: Rect, game: &Game, scroll: u16, theme: &Theme) {
    let mut lines = vec![Line::from("  a b c d e f g h")];
    for rank in (0..8u32).rev() {
        let mut row = format!("{} ", rank + 1);
        for file in 0..8u32 {
            let square =
                shakmaty::Square::from_coords(shakmaty::File::new(file), shakmaty::Rank::new(rank));
            let glyph = game.nodes[0]
                .position
                .board()
                .piece_at(square)
                .map(|piece| {
                    let letter = match piece.role {
                        shakmaty::Role::King => 'K',
                        shakmaty::Role::Queen => 'Q',
                        shakmaty::Role::Rook => 'R',
                        shakmaty::Role::Bishop => 'B',
                        shakmaty::Role::Knight => 'N',
                        shakmaty::Role::Pawn => 'P',
                    };
                    if piece.color == shakmaty::Color::White {
                        letter
                    } else {
                        letter.to_ascii_lowercase()
                    }
                })
                .unwrap_or('.');
            row.push(glyph);
            row.push(' ');
        }
        row.push_str(&format!("{}", rank + 1));
        lines.push(Line::from(row));
    }
    lines.push(Line::from("  a b c d e f g h"));
    lines.push(Line::from(""));
    lines.extend(
        game.tags
            .iter()
            .map(|(key, value)| Line::from(format!("{key}: {value}"))),
    );
    frame.render_widget(
        Paragraph::new(lines)
            .scroll((scroll, 0))
            .style(Style::default().fg(theme.foreground))
            .wrap(Wrap { trim: false })
            .block(
                Block::default()
                    .title(" Preview · information PGN ")
                    .border_style(Style::default().fg(theme.border))
                    .borders(Borders::ALL),
            ),
        area,
    );
}

fn draw_player_labels(frame: &mut Frame, area: Rect, game: &Game, flipped: bool, theme: &Theme) {
    if area.height < 2 {
        return;
    }
    let white = format!("♔ {}", game.tag("White"));
    let black = format!("♚ {}", game.tag("Black"));
    let (top, bottom) = if flipped {
        (white, black)
    } else {
        (black, white)
    };
    let label_style = Style::default()
        .fg(theme.title)
        .add_modifier(Modifier::BOLD);
    frame.render_widget(
        Paragraph::new(top)
            .style(label_style)
            .alignment(ratatui::layout::Alignment::Center),
        Rect { height: 1, ..area },
    );
    frame.render_widget(
        Paragraph::new(bottom)
            .style(label_style)
            .alignment(ratatui::layout::Alignment::Center),
        Rect {
            y: area.y + area.height - 1,
            height: 1,
            ..area
        },
    );
}

#[cfg(test)]
mod tests;

fn main() -> Result<(), Box<dyn Error>> {
    cli::run()
}
