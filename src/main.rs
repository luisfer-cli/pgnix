mod board;
mod cli;
mod config;
mod engine;
mod engine_panel;
mod game;
mod theme;

use board::Board;
#[cfg(test)]
use board::{board_metrics, draw_piece, piece_symbol, square_center, square_rect};
use game::{
    AnnotationColor, Annotations, Arrow, Game, MoveNode, game_range, load_games, move_info,
    move_info_line, parse_annotations, parse_games,
};
#[cfg(test)]
use game::{MarkedSquare, MoveInfo};
use theme::{Theme, load_theme};

use std::{
    error::Error,
    fs::{self, File, OpenOptions},
    io::{self, Cursor, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use crossterm::event::{self, Event, KeyCode, KeyEventKind};
use ratatui::{
    DefaultTerminal, Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color as UiColor, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem, ListState, Paragraph},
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
        "Posición inicial",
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
            Span::styled(
                game.nodes[index].san.clone().unwrap_or_else(|| "?".into()),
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
    message: String,
    engine: engine::Engine,
    flipped: bool,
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
        list.select(Some(0));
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
            message: "↑/↓ elegir · Enter abrir · / buscar · : comandos".into(),
            engine: engine::Engine::new(),
            flipped: false,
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
        self.list.select(Some(next));
    }

    fn move_ply(&mut self, delta: isize) {
        let game = &self.games[self.selected];
        if delta > 0 {
            if let Some(&next) = game.nodes[self.node].children.first() {
                self.node = next;
                self.ply += 1;
            }
        } else if delta < 0
            && let Some(parent) = game.nodes[self.node].parent
        {
            self.node = parent;
            self.ply = self.ply.saturating_sub(1);
        }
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
        }
    }

    fn apply_search(&mut self) {
        self.filtered = self
            .games
            .iter()
            .enumerate()
            .filter(|(_, game)| self.search.trim().is_empty() || game.matches(self.search.trim()))
            .map(|(index, _)| index)
            .collect();
        if let Some(&selected) = self.filtered.first() {
            self.selected = selected;
            self.ply = 0;
            self.node = 0;
            self.list.select(Some(0));
            self.message = format!("{} partidas encontradas", self.filtered.len());
        } else {
            self.list.select(None);
            self.message = "Sin coincidencias".into();
        }
    }

    fn add_move(&mut self, notation: &str) -> Result<(), String> {
        let parent = self.node;
        let san = San::from_ascii(notation.as_bytes()).map_err(|e| format!("SAN inválido: {e}"))?;
        let mv = san
            .to_move(&self.games[self.selected].nodes[parent].position)
            .map_err(|e| format!("jugada ilegal: {e}"))?;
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
        let node = self.games[self.selected].nodes.len();
        let game = &mut self.games[self.selected];
        game.nodes.push(MoveNode {
            parent: Some(parent),
            children: Vec::new(),
            san: Some(notation.to_owned()),
            position,
            comments: Vec::new(),
            annotations: Annotations::default(),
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
            .ok_or("no se puede borrar la posición inicial")?;
        let game = &mut self.games[self.selected];
        let index = game.nodes[parent]
            .children
            .iter()
            .position(|&child| child == node)
            .ok_or("variante no encontrada")?;
        game.nodes[parent].children.remove(index);
        self.node = parent;
        self.ply = self.ply.saturating_sub(1);
        self.refresh_draft()
    }

    fn edit_move(&mut self, notation: &str) -> Result<(), String> {
        let game = &self.games[self.selected];
        let node = self.node;
        let parent = game.nodes[node]
            .parent
            .ok_or("selecciona una jugada para editar")?;
        if !game.nodes[node].children.is_empty() {
            return Err("solo se pueden editar jugadas sin continuaciones; crea una variante desde la posición anterior".into());
        }
        let san = San::from_ascii(notation.as_bytes()).map_err(|e| format!("SAN inválido: {e}"))?;
        let mv = san
            .to_move(&game.nodes[parent].position)
            .map_err(|e| format!("jugada ilegal: {e}"))?;
        let mut position = game.nodes[parent].position.clone();
        position.play_unchecked(mv);
        if game.nodes[parent]
            .children
            .iter()
            .any(|&other| other != node && game.nodes[other].position == position)
        {
            return Err("esa jugada ya existe en esta posición".into());
        }
        let node = &mut self.games[self.selected].nodes[node];
        node.position = position;
        node.san = Some(notation.to_owned());
        self.refresh_draft()
    }

    fn add_comment(&mut self, comment: String) -> Result<(), String> {
        if comment.trim().is_empty() {
            return Err("el comentario no puede estar vacío".into());
        }
        let node = &mut self.games[self.selected].nodes[self.node];
        parse_annotations(&comment, &mut node.annotations);
        node.comments.push(comment);
        self.refresh_draft()
    }

    fn set_tag(&mut self, value: &str) -> Result<(), String> {
        let (name, content) = value.split_once('=').ok_or("cabecera: usa Nombre=Valor")?;
        if name.trim().is_empty() {
            return Err("el nombre de la cabecera no puede estar vacío".into());
        }
        self.games[self.selected]
            .tags
            .insert(name.trim().to_owned(), content.trim().to_owned());
        self.refresh_draft()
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
        "no se pudo crear el archivo temporal",
    ))
}

fn save_draft(app: &mut App) -> Result<(), Box<dyn Error>> {
    if !app.valid {
        return Err("corrige el PGN antes de guardar".into());
    }
    if fs::symlink_metadata(&app.path)?.file_type().is_symlink() {
        return Err("no se puede guardar sobre un enlace simbólico".into());
    }
    if fs::read_to_string(&app.path)? != app.original {
        return Err("el archivo cambió fuera de pgnix; no se sobrescribió".into());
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
                            "q" => app.message = "Hay cambios sin guardar; usa :w o :q!".into(),
                            "w" | "wq" => match save_draft(app) {
                                Ok(()) if command.trim() == "wq" => return Ok(Action::Quit),
                                Ok(()) => app.message = "Archivo guardado".into(),
                                Err(error) => app.message = format!("No se guardó: {error}"),
                            },
                            "motor on" => {
                                if app.engine.path.is_empty() {
                                    app.message =
                                        "Configura primero :motor ruta /ruta/al/motor".into();
                                } else {
                                    let config = config::Config {
                                        engine_path: app.engine.path.clone(),
                                        engine_depth: app.engine.depth,
                                        engine_enabled: true,
                                    };
                                    match config::save(&config) {
                                        Ok(()) => {
                                            app.engine.enabled = true;
                                            app.engine.stop();
                                            app.message = "Motor activado y guardado".into();
                                        }
                                        Err(error) => {
                                            app.message =
                                                format!("No se guardó la configuración: {error}")
                                        }
                                    }
                                }
                            }
                            "motor off" => {
                                let config = config::Config {
                                    engine_path: app.engine.path.clone(),
                                    engine_depth: app.engine.depth,
                                    engine_enabled: false,
                                };
                                match config::save(&config) {
                                    Ok(()) => {
                                        app.engine.enabled = false;
                                        app.engine.stop();
                                        app.engine.status = "Desactivado".into();
                                        app.message = "Motor desactivado y guardado".into();
                                    }
                                    Err(error) => {
                                        app.message =
                                            format!("No se guardó la configuración: {error}")
                                    }
                                }
                            }
                            text if text.starts_with("motor ruta ") => {
                                let path = text["motor ruta ".len()..].trim();
                                if path.is_empty() {
                                    app.message = "Indica la ruta del ejecutable".into();
                                } else {
                                    let config = config::Config {
                                        engine_path: path.to_owned(),
                                        engine_depth: app.engine.depth,
                                        engine_enabled: app.engine.enabled,
                                    };
                                    match config::save(&config) {
                                        Ok(()) => {
                                            app.engine.stop();
                                            app.engine.path = config.engine_path;
                                            app.message = "Ruta del motor guardada".into();
                                        }
                                        Err(error) => {
                                            app.message =
                                                format!("No se guardó la configuración: {error}")
                                        }
                                    }
                                }
                            }
                            text if text.starts_with("motor profundidad ") => {
                                match text["motor profundidad ".len()..].trim().parse::<u8>() {
                                    Ok(depth @ 1..=64) => {
                                        let config = config::Config {
                                            engine_path: app.engine.path.clone(),
                                            engine_depth: depth,
                                            engine_enabled: app.engine.enabled,
                                        };
                                        match config::save(&config) {
                                            Ok(()) => {
                                                app.engine.depth = depth;
                                                app.engine.stop();
                                                app.message =
                                                    format!("Profundidad guardada: {depth}");
                                            }
                                            Err(error) => {
                                                app.message = format!(
                                                    "No se guardó la configuración: {error}"
                                                )
                                            }
                                        }
                                    }
                                    _ => {
                                        app.message =
                                            "La profundidad debe estar entre 1 y 64".into()
                                    }
                                }
                            }
                            _ => app.message = format!("Comando desconocido: :{command}"),
                        }
                    }
                    _ => {}
                }
                continue;
            }
            if app.mode == Mode::Search {
                match key.code {
                    KeyCode::Esc => {
                        app.input.clear();
                        app.mode = Mode::Normal;
                    }
                    KeyCode::Backspace => {
                        app.input.pop();
                    }
                    KeyCode::Char(c) => app.input.push(c),
                    KeyCode::Enter => {
                        app.search.clone_from(&app.input);
                        app.apply_search();
                        app.input.clear();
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
                        app.mode = Mode::Normal;
                        app.message = "Modo normal".into();
                    }
                    KeyCode::Left if app.input.is_empty() => app.move_ply(-1),
                    KeyCode::Right if app.input.is_empty() => app.move_ply(1),
                    KeyCode::Up if app.input.is_empty() => app.select_variation(-1),
                    KeyCode::Down if app.input.is_empty() => app.select_variation(1),
                    KeyCode::Backspace => {
                        app.input.pop();
                    }
                    KeyCode::Char(c) => app.input.push(c),
                    KeyCode::Enter => {
                        let input = app.input.trim().to_owned();
                        let result = if input == "/borrar!" {
                            app.delete_move()
                        } else if let Some(value) = input.strip_prefix("/editar ") {
                            app.edit_move(value.trim())
                        } else if let Some(value) = input.strip_prefix("/comentario ") {
                            app.add_comment(value.trim().to_owned())
                        } else if let Some(value) = input.strip_prefix("/cabecera ") {
                            app.set_tag(value.trim())
                        } else if input.starts_with('/') {
                            Err("Comando desconocido: usa /editar, /borrar!, /comentario o /cabecera".into())
                        } else {
                            app.add_move(&input)
                        };
                        match result {
                            Ok(()) => {
                                app.input.clear();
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
                    app.mode = Mode::Search;
                }
                KeyCode::Char('i') if app.screen == Screen::Game => {
                    app.mode = Mode::Insert;
                    app.message =
                        "SAN + Enter · flechas navegar · /editar SAN · /borrar! · Esc salir".into();
                }
                KeyCode::Char('r') if app.screen == Screen::Game => {
                    app.flipped = !app.flipped;
                    app.message = if app.flipped {
                        "Tablero girado · negras abajo".into()
                    } else {
                        "Tablero normal · blancas abajo".into()
                    };
                }
                KeyCode::Char('q') if !app.dirty => return Ok(Action::Quit),
                KeyCode::Char('q') => app.message = "Hay cambios sin guardar; usa :w o :q!".into(),
                KeyCode::Enter if app.screen == Screen::Games && !app.filtered.is_empty() => {
                    app.screen = Screen::Game;
                    app.message = "←/→ jugadas · [/] variantes · i editar · Esc volver".into();
                }
                KeyCode::Esc if app.screen == Screen::Game => {
                    app.screen = Screen::Games;
                    app.message = "↑/↓ elegir · Enter abrir · / buscar · : comandos".into();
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
        let items = app.filtered.iter().map(|&index| {
            ListItem::new(format!(
                "{:>4}  {}  ·  {}  ·  {}",
                index + 1,
                app.games[index].title(),
                app.games[index].tag("Date"),
                app.games[index].tag("Event")
            ))
        });
        let list = List::new(items)
            .block(
                Block::default()
                    .border_style(borders)
                    .title(format!(
                        " Partidas ({}/{}) · Enter abrir ",
                        app.filtered.len(),
                        app.games.len()
                    ))
                    .borders(Borders::ALL),
            )
            .highlight_symbol("▶ ")
            .highlight_style(selection_style(theme));
        frame.render_stateful_widget(list, outer[1], &mut app.list);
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
        frame.render_widget(
            Board {
                position: &node.position,
                annotations: &node.annotations,
                theme,
                flipped: app.flipped,
            },
            board_area,
        );
        let (mut lines, selected_row) = tree_lines(game, app.node, theme);
        let mut details = vec![Line::from(format!(
            "{} · {} · {}",
            game.title(),
            game.tag("Date"),
            game.tag("Event")
        ))];
        details.push(Line::from(move_info_line(&move_info(&node.comments))));
        for comment in &node.comments {
            if let Some(comment) = visible_comment(comment) {
                details.push(Line::from(comment));
            }
        }
        let detail_height = (details.len() as u16)
            .min(4)
            .min(pgn_panel.height.saturating_sub(3));
        let (engine_panel_area, detail_area, tree_area) = if app.engine.enabled {
            let panels = Layout::vertical([
                Constraint::Length(4),
                Constraint::Length(detail_height),
                Constraint::Min(0),
            ])
            .split(pgn_panel);
            (Some(panels[0]), panels[1], panels[2])
        } else {
            let panels = Layout::vertical([Constraint::Length(detail_height), Constraint::Min(0)])
                .split(pgn_panel);
            (None, panels[0], panels[1])
        };
        if let Some(area) = engine_panel_area {
            engine_panel::draw_horizontal(frame, area, &app.engine, theme);
        }
        frame.render_widget(Paragraph::new(details), detail_area);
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
                        .title(" Árbol de jugadas · [/] variantes ")
                        .borders(Borders::ALL),
                ),
            tree_area,
        );
    }

    frame.render_widget(
        Paragraph::new(if app.mode == Mode::Command {
            format!(":{}", app.command.as_deref().unwrap_or_default())
        } else if app.mode == Mode::Search {
            format!("/{}", app.input)
        } else if app.mode == Mode::Insert {
            format!(" INSERT {}  ·  {}", app.input, app.message)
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
        let rows = Layout::vertical([Constraint::Length(26), Constraint::Min(0)]).split(area);
        (rows[0], rows[1])
    }
}

fn visible_comment(comment: &str) -> Option<String> {
    let mut visible = String::with_capacity(comment.len());
    let mut rest = comment;
    while let Some(start) = ["[%cal", "[%csl"]
        .iter()
        .filter_map(|directive| rest.find(directive))
        .min()
    {
        visible.push_str(&rest[..start]);
        let end = rest[start..].find(']')?;
        rest = &rest[start + end + 1..];
    }
    visible.push_str(rest);
    let visible = visible.split_whitespace().collect::<Vec<_>>().join(" ");
    (!visible.is_empty()).then_some(visible)
}

#[cfg(test)]
mod tests;

fn main() -> Result<(), Box<dyn Error>> {
    cli::run()
}
