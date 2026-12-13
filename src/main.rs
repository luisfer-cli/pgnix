use std::{
    collections::BTreeMap,
    env,
    error::Error,
    fs::{self, File, OpenOptions},
    io::{self, BufReader, Cursor, Seek, Write},
    ops::ControlFlow,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use crossterm::event::{self, Event, KeyCode, KeyEventKind};
use pgn_reader::{RawComment, RawTag, Reader, SanPlus, Skip, Visitor};
use ratatui::{
    DefaultTerminal, Frame,
    buffer::Buffer,
    layout::{Constraint, Layout, Rect},
    style::{Color as UiColor, Modifier, Style},
    symbols::Marker,
    text::{Line, Span},
    widgets::canvas::{Canvas, Line as CanvasLine},
    widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Widget},
};
use shakmaty::{
    CastlingMode, Chess, Color, File as ChessFile, Position, Rank, Role, Square, fen::Fen, san::San,
};

#[derive(Clone, Debug)]
struct Theme {
    foreground: UiColor,
    background: UiColor,
    border: UiColor,
    title: UiColor,
    status: UiColor,
    selection_foreground: UiColor,
    selection_background: UiColor,
    light_square: UiColor,
    dark_square: UiColor,
    white_piece: UiColor,
    black_piece: UiColor,
    annotation_green: UiColor,
    annotation_red: UiColor,
    annotation_yellow: UiColor,
    annotation_blue: UiColor,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            foreground: UiColor::Reset,
            background: UiColor::Reset,
            border: UiColor::Reset,
            title: UiColor::Reset,
            status: UiColor::Reset,
            selection_foreground: UiColor::Reset,
            selection_background: UiColor::Reset,
            light_square: UiColor::Indexed(6),
            dark_square: UiColor::Indexed(4),
            white_piece: UiColor::Indexed(15),
            black_piece: UiColor::Indexed(0),
            annotation_green: UiColor::Indexed(2),
            annotation_red: UiColor::Indexed(1),
            annotation_yellow: UiColor::Indexed(3),
            annotation_blue: UiColor::Indexed(4),
        }
    }
}

impl Theme {
    fn parse(text: &str) -> Result<Self, String> {
        let mut theme = Self::default();
        for (index, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (key, value) = line
                .split_once('=')
                .ok_or_else(|| format!("línea {}: se esperaba clave=valor", index + 1))?;
            let value = value.trim();
            let invalid = || {
                format!(
                    "línea {}: usa un índice ANSI de 0 a 255, #RRGGBB o default",
                    index + 1
                )
            };
            let color = if value == "default" {
                UiColor::Reset
            } else if let Some(hex) = value.strip_prefix('#') {
                if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(invalid());
                }
                let rgb = u32::from_str_radix(hex, 16).map_err(|_| invalid())?;
                UiColor::Rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
            } else {
                UiColor::Indexed(value.parse::<u8>().map_err(|_| invalid())?)
            };
            let target = match key.trim() {
                "foreground" => &mut theme.foreground,
                "background" => &mut theme.background,
                "border" => &mut theme.border,
                "title" => &mut theme.title,
                "status" => &mut theme.status,
                "selection_foreground" => &mut theme.selection_foreground,
                "selection_background" => &mut theme.selection_background,
                "light_square" => &mut theme.light_square,
                "dark_square" => &mut theme.dark_square,
                "white_piece" => &mut theme.white_piece,
                "black_piece" => &mut theme.black_piece,
                "annotation_green" => &mut theme.annotation_green,
                "annotation_red" => &mut theme.annotation_red,
                "annotation_yellow" => &mut theme.annotation_yellow,
                "annotation_blue" => &mut theme.annotation_blue,
                _ => {
                    return Err(format!(
                        "línea {}: color desconocido: {}",
                        index + 1,
                        key.trim()
                    ));
                }
            };
            *target = color;
        }
        Ok(theme)
    }

    fn annotation(&self, color: AnnotationColor) -> UiColor {
        match color {
            AnnotationColor::Green => self.annotation_green,
            AnnotationColor::Red => self.annotation_red,
            AnnotationColor::Yellow => self.annotation_yellow,
            AnnotationColor::Blue => self.annotation_blue,
        }
    }
}

fn load_theme() -> Result<Theme, Box<dyn Error>> {
    let base = env::var_os("XDG_CONFIG_HOME")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".config")));
    let Some(path) = base.map(|p| p.join("chessdb").join("colors.conf")) else {
        return Ok(Theme::default());
    };
    match fs::read_to_string(&path) {
        Ok(text) => Theme::parse(&text).map_err(|e| format!("{}: {e}", path.display()).into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Theme::default()),
        Err(e) => Err(format!("{}: {e}", path.display()).into()),
    }
}

#[derive(Clone)]
struct Game {
    tags: BTreeMap<String, String>,
    moves: Vec<String>,
    positions: Vec<Chess>,
    annotations: Vec<Annotations>,
    nodes: Vec<MoveNode>,
}

#[derive(Clone)]
struct MoveNode {
    parent: Option<usize>,
    children: Vec<usize>,
    san: Option<String>,
    position: Chess,
    comments: Vec<String>,
    annotations: Annotations,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Annotations {
    arrows: Vec<Arrow>,
    squares: Vec<MarkedSquare>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Arrow {
    from: Square,
    to: Square,
    color: AnnotationColor,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MarkedSquare {
    square: Square,
    color: AnnotationColor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AnnotationColor {
    Green,
    Red,
    Yellow,
    Blue,
}

impl Game {
    fn tag(&self, name: &str) -> &str {
        self.tags.get(name).map(String::as_str).unwrap_or("?")
    }

    fn title(&self) -> String {
        format!(
            "{} – {}  {}",
            self.tag("White"),
            self.tag("Black"),
            self.tag("Result")
        )
    }

    fn matches(&self, query: &str) -> bool {
        let query = query.to_lowercase();
        self.tags
            .values()
            .any(|value| value.to_lowercase().contains(&query))
    }

    fn pgn(&self) -> String {
        let mut output = String::new();
        for (name, value) in &self.tags {
            output.push_str(&format!("[{name} \"{}\"]\n", value.replace('"', "\\\"")));
        }
        output.push('\n');
        for comment in &self.nodes[0].comments {
            output.push_str(&format!("{{{comment}}} "));
        }
        serialize_branch(self, 0, &mut output);
        output.push_str(self.tag("Result"));
        output.push('\n');
        output
    }
}

fn serialize_branch(game: &Game, node: usize, output: &mut String) {
    let Some(&main) = game.nodes[node].children.first() else {
        return;
    };
    write_node(game, main, output);
    for &variation in game.nodes[node].children.iter().skip(1) {
        output.push_str(" (");
        write_node(game, variation, output);
        serialize_branch(game, variation, output);
        output.push(')');
    }
    serialize_branch(game, main, output);
}

fn write_node(game: &Game, node: usize, output: &mut String) {
    let current = &game.nodes[node];
    if let Some(san) = &current.san {
        output.push_str(san);
        for comment in &current.comments {
            output.push_str(" {");
            output.push_str(comment);
            output.push('}');
        }
    }
    output.push(' ');
}

struct BuildingGame {
    game: Game,
    position: Chess,
    ply: usize,
    node: usize,
    variation_stack: Vec<Option<(usize, Chess)>>,
}

struct GameVisitor;

impl Visitor for GameVisitor {
    type Tags = BTreeMap<String, String>;
    type Movetext = Result<BuildingGame, String>;
    type Output = Result<Game, String>;

    fn begin_tags(&mut self) -> ControlFlow<Self::Output, Self::Tags> {
        ControlFlow::Continue(BTreeMap::new())
    }

    fn tag(
        &mut self,
        tags: &mut Self::Tags,
        name: &[u8],
        value: RawTag<'_>,
    ) -> ControlFlow<Self::Output> {
        tags.insert(
            String::from_utf8_lossy(name).into_owned(),
            value.decode_utf8_lossy().into_owned(),
        );
        ControlFlow::Continue(())
    }

    fn begin_movetext(&mut self, tags: Self::Tags) -> ControlFlow<Self::Output, Self::Movetext> {
        let position = match tags.get("FEN") {
            Some(fen) => Fen::from_ascii(fen.as_bytes())
                .map_err(|error| format!("FEN inválido: {error}"))
                .and_then(|fen| {
                    fen.into_position(CastlingMode::Standard)
                        .map_err(|error| format!("posición inicial inválida: {error}"))
                }),
            None => Ok(Chess::default()),
        };
        ControlFlow::Continue(position.map(|position| BuildingGame {
            game: Game {
                tags,
                moves: Vec::new(),
                positions: vec![position.clone()],
                annotations: vec![Annotations::default()],
                nodes: vec![MoveNode {
                    parent: None,
                    children: Vec::new(),
                    san: None,
                    position: position.clone(),
                    comments: Vec::new(),
                    annotations: Annotations::default(),
                }],
            },
            position,
            ply: 0,
            node: 0,
            variation_stack: Vec::new(),
        }))
    }

    fn san(&mut self, movetext: &mut Self::Movetext, san: SanPlus) -> ControlFlow<Self::Output> {
        if let Ok(building) = movetext {
            let notation = san.to_string();
            match san.san.to_move(&building.position) {
                Ok(mv) => {
                    building.position.play_unchecked(mv);
                    let parent = building.node;
                    let node = building.game.nodes.len();
                    building.game.nodes.push(MoveNode {
                        parent: Some(parent),
                        children: Vec::new(),
                        san: Some(notation.clone()),
                        position: building.position.clone(),
                        comments: Vec::new(),
                        annotations: Annotations::default(),
                    });
                    building.game.nodes[parent].children.push(node);
                    building.node = node;
                    if building.variation_stack.is_empty() {
                        building.game.moves.push(notation);
                        building.game.positions.push(building.position.clone());
                        building.game.annotations.push(Annotations::default());
                        building.ply += 1;
                    }
                }
                Err(error) => *movetext = Err(format!("jugada {notation} ilegal: {error}")),
            }
        }
        ControlFlow::Continue(())
    }

    fn comment(
        &mut self,
        movetext: &mut Self::Movetext,
        comment: RawComment<'_>,
    ) -> ControlFlow<Self::Output> {
        if let Ok(building) = movetext {
            let text = String::from_utf8_lossy(comment.as_bytes());
            let node = &mut building.game.nodes[building.node];
            node.comments.push(text.to_string());
            parse_annotations(&text, &mut node.annotations);
            if building.variation_stack.is_empty() {
                parse_annotations(&text, &mut building.game.annotations[building.ply]);
            }
        }
        ControlFlow::Continue(())
    }

    fn begin_variation(
        &mut self,
        movetext: &mut Self::Movetext,
    ) -> ControlFlow<Self::Output, Skip> {
        if let Ok(building) = movetext {
            let Some(parent) = building.game.nodes[building.node].parent else {
                building.variation_stack.push(None);
                return ControlFlow::Continue(Skip(true));
            };
            building
                .variation_stack
                .push(Some((building.node, building.position.clone())));
            building.node = parent;
            building.position = building.game.nodes[parent].position.clone();
            ControlFlow::Continue(Skip(false))
        } else {
            ControlFlow::Continue(Skip(true))
        }
    }

    fn end_variation(&mut self, movetext: &mut Self::Movetext) -> ControlFlow<Self::Output> {
        if let Ok(building) = movetext
            && let Some(Some((node, position))) = building.variation_stack.pop()
        {
            building.node = node;
            building.position = position;
        }
        ControlFlow::Continue(())
    }

    fn end_game(&mut self, movetext: Self::Movetext) -> Self::Output {
        movetext.map(|building| building.game)
    }
}

fn annotation_color(code: u8) -> Option<AnnotationColor> {
    match code.to_ascii_uppercase() {
        b'G' => Some(AnnotationColor::Green),
        b'R' => Some(AnnotationColor::Red),
        b'Y' => Some(AnnotationColor::Yellow),
        b'B' => Some(AnnotationColor::Blue),
        _ => None,
    }
}

fn parse_square(bytes: &[u8]) -> Option<Square> {
    if bytes.len() != 2 || !(b'a'..=b'h').contains(&bytes[0]) || !(b'1'..=b'8').contains(&bytes[1])
    {
        return None;
    }
    Some(Square::from_coords(
        ChessFile::new(u32::from(bytes[0] - b'a')),
        Rank::new(u32::from(bytes[1] - b'1')),
    ))
}

fn parse_annotations(comment: &str, annotations: &mut Annotations) {
    for directive in ["[%cal ", "[%csl "] {
        let mut remaining = comment;
        while let Some(start) = remaining.find(directive) {
            remaining = &remaining[start + directive.len()..];
            let Some(end) = remaining.find(']') else {
                break;
            };
            let values = &remaining[..end];
            for value in values.split(',').map(str::trim) {
                let bytes = value.as_bytes();
                match directive {
                    "[%cal " if bytes.len() == 5 => {
                        if let (Some(color), Some(from), Some(to)) = (
                            annotation_color(bytes[0]),
                            parse_square(&bytes[1..3]),
                            parse_square(&bytes[3..5]),
                        ) {
                            annotations.arrows.push(Arrow { from, to, color });
                        }
                    }
                    "[%csl " if bytes.len() == 3 => {
                        if let (Some(color), Some(square)) =
                            (annotation_color(bytes[0]), parse_square(&bytes[1..3]))
                        {
                            annotations.squares.push(MarkedSquare { square, color });
                        }
                    }
                    _ => {}
                }
            }
            remaining = &remaining[end + 1..];
        }
    }
}

#[derive(Default, Debug, PartialEq, Eq)]
struct MoveInfo {
    evaluation: Option<String>,
    clock: Option<String>,
    elapsed: Option<String>,
}

fn move_info(comments: &[String]) -> MoveInfo {
    let mut info = MoveInfo::default();
    for comment in comments {
        let mut rest = comment.as_str();
        while let Some(start) = rest.find("[%") {
            rest = &rest[start + 2..];
            let Some(end) = rest.find(']') else { break };
            let directive = &rest[..end];
            if let Some((name, value)) = directive.split_once(char::is_whitespace) {
                let value = value.trim();
                if !value.is_empty() {
                    let target = match name {
                        "eval" => Some(&mut info.evaluation),
                        "clk" => Some(&mut info.clock),
                        "emt" => Some(&mut info.elapsed),
                        _ => None,
                    };
                    if let Some(target) = target {
                        *target = Some(value.to_owned());
                    }
                }
            }
            rest = &rest[end + 1..];
        }
    }
    info
}

fn move_info_line(info: &MoveInfo) -> String {
    let mut parts = Vec::new();
    if let Some(value) = &info.evaluation {
        parts.push(format!("Evaluación: {value}"));
    }
    if let Some(value) = &info.clock {
        parts.push(format!("Reloj: {value}"));
    }
    if let Some(value) = &info.elapsed {
        parts.push(format!("Tiempo empleado: {value}"));
    }
    if parts.is_empty() {
        "Sin evaluación ni tiempos para esta posición".into()
    } else {
        parts.join(" · ")
    }
}

fn load_games(path: &Path) -> Result<Vec<Game>, Box<dyn Error>> {
    parse_games(BufReader::new(File::open(path)?))
}

fn parse_games(input: impl io::Read) -> Result<Vec<Game>, Box<dyn Error>> {
    let mut reader = Reader::new(input);
    let mut visitor = GameVisitor;
    let mut games = Vec::new();
    while let Some(game) = reader.read_game(&mut visitor)? {
        games.push(game.map_err(|message| io::Error::new(io::ErrorKind::InvalidData, message))?);
    }
    if games.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "el archivo no contiene partidas",
        )
        .into());
    }
    Ok(games)
}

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

fn print_usage() {
    eprintln!(
        "chessdb — explorador de bases PGN\n\nUSO:\n  chessdb <archivo.pgn>\n  chessdb tui <archivo.pgn>\n  chessdb list <archivo.pgn> [filtro]\n  chessdb show <archivo.pgn> <número>"
    );
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.as_slice() {
        [path] if path != "-h" && path != "--help" => run_tui(Path::new(path)),
        [command, path] if command == "tui" => run_tui(Path::new(path)),
        [command, path] if command == "list" => {
            list_games(&load_games(Path::new(path))?, "");
            Ok(())
        }
        [command, path, query] if command == "list" => {
            list_games(&load_games(Path::new(path))?, query);
            Ok(())
        }
        [command, path, number] if command == "show" => {
            let games = load_games(Path::new(path))?;
            let index = number
                .parse::<usize>()?
                .checked_sub(1)
                .ok_or("el número comienza en 1")?;
            let game = games.get(index).ok_or("partida fuera de rango")?;
            println!("{}\n{}", game.title(), formatted_moves(game, None));
            Ok(())
        }
        _ => {
            print_usage();
            Ok(())
        }
    }
}

fn list_games(games: &[Game], query: &str) {
    for (index, game) in games
        .iter()
        .enumerate()
        .filter(|(_, game)| game.matches(query))
    {
        println!("{:>5}  {}", index + 1, game.title());
    }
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
            ".chessdb-{}-{nonce}-{attempt}.pgn",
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

fn game_range(text: &str, index: usize) -> Result<std::ops::Range<usize>, Box<dyn Error>> {
    let mut reader = Reader::new(Cursor::new(text.as_bytes()));
    let mut visitor = GameVisitor;
    for current in 0..=index {
        if !reader.has_more()? {
            return Err("partida fuera de rango".into());
        }
        let start = reader.stream_position()? as usize;
        let game = reader.read_game(&mut visitor)?.ok_or("partida ausente")?;
        game.map_err(|message| io::Error::new(io::ErrorKind::InvalidData, message))?;
        let end = reader.stream_position()? as usize;
        if current == index {
            return Ok(start..end);
        }
    }
    Err("partida fuera de rango".into())
}

fn save_draft(app: &mut App) -> Result<(), Box<dyn Error>> {
    if !app.valid {
        return Err("corrige el PGN antes de guardar".into());
    }
    if fs::symlink_metadata(&app.path)?.file_type().is_symlink() {
        return Err("no se puede guardar sobre un enlace simbólico".into());
    }
    if fs::read_to_string(&app.path)? != app.original {
        return Err("el archivo cambió fuera de chessdb; no se sobrescribió".into());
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
        terminal.draw(|frame| draw(frame, app))?;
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
        Paragraph::new(" ♞ CHESSDB  ·  explorador PGN")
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
            details.push(Line::from(comment.clone()));
        }
        let detail_height = (details.len() as u16)
            .min(4)
            .min(pgn_panel.height.saturating_sub(3));
        let panels = Layout::vertical([Constraint::Length(detail_height), Constraint::Min(0)])
            .split(pgn_panel);
        frame.render_widget(Paragraph::new(details), panels[0]);
        let visible_rows = panels[1].height.saturating_sub(2) as usize;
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
            panels[1],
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

fn board_metrics(area: Rect) -> Option<(u16, u16, u16, u16)> {
    let (square_width, square_height) = (5, 3);
    let (width, height) = (square_width * 8, square_height * 8);
    (area.width >= width && area.height >= height).then(|| {
        (
            area.x + (area.width - width) / 2,
            area.y + (area.height - height) / 2,
            square_width,
            square_height,
        )
    })
}

fn square_rect(area: Rect, file: u16, display_rank: u16) -> Option<Rect> {
    let (x0, y0, square_width, square_height) = board_metrics(area)?;
    Some(Rect {
        x: x0 + file * square_width,
        y: y0 + display_rank * square_height,
        width: square_width,
        height: square_height,
    })
}

struct Board<'a> {
    position: &'a Chess,
    annotations: &'a Annotations,
    theme: &'a Theme,
}

impl Widget for Board<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if board_metrics(area).is_none() {
            Paragraph::new("Amplía la terminal para mostrar el tablero").render(area, buf);
            return;
        }

        for display_rank in 0..8u16 {
            let rank = 7 - display_rank as u32;
            for file in 0..8u16 {
                let Some(square_area) = square_rect(area, file, display_rank) else {
                    continue;
                };
                let background = if (rank + file as u32).is_multiple_of(2) {
                    self.theme.dark_square
                } else {
                    self.theme.light_square
                };
                let style = Style::default().bg(background);
                let fill = " ".repeat(square_area.width as usize);
                for row in 0..square_area.height {
                    buf.set_string(square_area.x, square_area.y + row, &fill, style);
                }
            }
        }
        for mark in &self.annotations.squares {
            let (x, y) = square_center(area, mark.square);
            let style = Style::default().fg(self.theme.annotation(mark.color));
            for (dx, dy) in [(-2, -1), (2, -1), (-2, 1), (2, 1)] {
                buf.set_string((x + dx) as u16, (y + dy) as u16, "+", style);
            }
        }
        for arrow in &self.annotations.arrows {
            draw_arrow(buf, area, arrow, self.theme);
        }
        for display_rank in 0..8u16 {
            let rank = 7 - display_rank as u32;
            for file in 0..8u16 {
                let square = Square::from_coords(ChessFile::new(file as u32), Rank::new(rank));
                if let Some(piece) = self.position.board().piece_at(square)
                    && let Some(square_area) = square_rect(area, file, display_rank)
                {
                    draw_piece(buf, square_area, piece.color, piece.role, self.theme);
                }
            }
        }
    }
}

fn square_center(area: Rect, square: Square) -> (i32, i32) {
    let algebraic = square.to_string();
    let bytes = algebraic.as_bytes();
    let file = u16::from(bytes[0] - b'a');
    let rank = u16::from(bytes[1] - b'1');
    let (x, y, width, height) = board_metrics(area).expect("board area was validated");
    (
        i32::from(x + file * width + width / 2),
        i32::from(y + (7 - rank) * height + height / 2),
    )
}

fn draw_arrow(buf: &mut Buffer, area: Rect, arrow: &Arrow, theme: &Theme) {
    if arrow.from == arrow.to {
        return;
    }
    let (start_x, start_y) = square_center(area, arrow.from);
    let (end_x, end_y) = square_center(area, arrow.to);
    let x1 = f64::from(start_x - i32::from(area.x));
    let y1 = f64::from(area.height - 1) - f64::from(start_y - i32::from(area.y));
    let x2 = f64::from(end_x - i32::from(area.x));
    let y2 = f64::from(area.height - 1) - f64::from(end_y - i32::from(area.y));
    // Terminal cells are roughly twice as tall as they are wide.
    let dx = x2 - x1;
    let dy = (y2 - y1) * 2.0;
    let length = dx.hypot(dy);
    let (ux, uy) = (dx / length, dy / length);
    // Stop short of square centers to keep arrowheads visible beside pieces.
    let tip_x = x2 - ux * 1.5;
    let tip_y = y2 - uy * 0.75;
    let base_x = tip_x - ux * 2.0;
    let base_y = tip_y - uy;
    let color = theme.annotation(arrow.color);
    let mut overlay = Buffer::empty(area);
    Canvas::default()
        .marker(Marker::Braille)
        .x_bounds([0.0, f64::from(area.width - 1)])
        .y_bounds([0.0, f64::from(area.height - 1)])
        .paint(|ctx| {
            for (x1, y1, x2, y2) in [
                (x1, y1, tip_x, tip_y),
                (tip_x, tip_y, base_x - uy, base_y + ux * 0.5),
                (tip_x, tip_y, base_x + uy, base_y - ux * 0.5),
            ] {
                ctx.draw(&CanvasLine {
                    x1,
                    y1,
                    x2,
                    y2,
                    color,
                });
            }
        })
        .render(area, &mut overlay);
    // Merge only painted glyphs so the checkerboard's background is preserved.
    for y in area.y..area.y + area.height {
        for x in area.x..area.x + area.width {
            let cell = &overlay[(x, y)];
            if cell.symbol() != " " && cell.symbol() != "\u{2800}" {
                buf.set_string(x, y, cell.symbol(), Style::default().fg(color));
            }
        }
    }
}

fn piece_symbol(color: Color, role: Role) -> char {
    let letter = match role {
        Role::King => 'K',
        Role::Queen => 'Q',
        Role::Rook => 'R',
        Role::Bishop => 'B',
        Role::Knight => 'N',
        Role::Pawn => 'P',
    };
    if color == Color::White {
        letter
    } else {
        letter.to_ascii_lowercase()
    }
}

fn draw_piece(buf: &mut Buffer, area: Rect, color: Color, role: Role, theme: &Theme) {
    let style = if color == Color::White {
        Style::default()
            .fg(theme.white_piece)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(theme.black_piece)
    };
    buf.set_string(
        area.x + area.width / 2,
        area.y + area.height / 2,
        piece_symbol(color, role).to_string(),
        style,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn reads_engine_and_clock_data_for_each_variation() {
        let pgn = "[Result \"*\"]\n\n1. e4 {texto [%eval 0.35,20] [%clk 0:04:59.5]} (1. d4 {[%eval #-3] [%emt 0:00:02]} d5) e5 *";
        let game = parse_games(Cursor::new(pgn)).unwrap().remove(0);
        let main = game.nodes[0].children[0];
        let variation = game.nodes[0].children[1];
        assert_eq!(
            move_info(&game.nodes[main].comments),
            MoveInfo {
                evaluation: Some("0.35,20".into()),
                clock: Some("0:04:59.5".into()),
                elapsed: None,
            }
        );
        assert_eq!(
            move_info(&game.nodes[variation].comments),
            MoveInfo {
                evaluation: Some("#-3".into()),
                clock: None,
                elapsed: Some("0:00:02".into()),
            }
        );
        let round_trip = parse_games(Cursor::new(game.pgn())).unwrap();
        let variation = round_trip[0].nodes[0].children[1];
        assert_eq!(
            move_info(&round_trip[0].nodes[variation].comments)
                .evaluation
                .as_deref(),
            Some("#-3")
        );
    }

    #[test]
    fn ignores_empty_and_incomplete_move_info() {
        let info = move_info(&["[%eval ] [%clk 0:01:00] [%emt ".into()]);
        assert_eq!(info.evaluation, None);
        assert_eq!(info.clock.as_deref(), Some("0:01:00"));
        assert_eq!(info.elapsed, None);
    }

    #[test]
    fn insert_preserves_existing_line_and_round_trips_variations() {
        let pgn = "[Result \"*\"]\n\n1. e4 e5 2. Nf3 *\n";
        let games = parse_games(Cursor::new(pgn)).unwrap();
        let mut app = App::new(games, PathBuf::from("test.pgn"), pgn.into());
        app.add_move("d4").unwrap();
        assert_eq!(app.games[0].nodes[0].children.len(), 2);
        app.add_move("d5").unwrap();
        let parsed = parse_games(Cursor::new(&app.draft)).unwrap();
        assert_eq!(parsed[0].nodes[0].children.len(), 2);
        app.move_ply(-1);
        app.move_ply(-1);
        app.add_move("e4").unwrap();
        assert_eq!(app.games[0].nodes[0].children.len(), 2);
    }

    #[test]
    fn edits_and_deletes_moves_without_destroying_other_branches() {
        let pgn = "[Result \"*\"]\n\n1. e4 (1. d4 d5) e5 *\n";
        let games = parse_games(Cursor::new(pgn)).unwrap();
        let mut app = App::new(games, PathBuf::from("test.pgn"), pgn.into());
        app.move_ply(1);
        assert!(app.edit_move("c4").is_err());
        app.select_variation(1);
        app.move_ply(1);
        app.edit_move("Nf6").unwrap();
        assert!(parse_games(Cursor::new(&app.draft)).is_ok());
        app.move_ply(-1);
        app.delete_move().unwrap();
        let parsed = parse_games(Cursor::new(&app.draft)).unwrap();
        assert_eq!(parsed[0].nodes[0].children.len(), 1);
        assert_eq!(
            parsed[0].nodes[parsed[0].nodes[0].children[0]]
                .san
                .as_deref(),
            Some("e4")
        );
    }

    #[test]
    fn game_tree_displays_and_selects_variations() {
        let games = parse_games(Cursor::new(b"1. e4 (1. d4 d5) e5 *")).unwrap();
        let game = &games[0];
        let variation = game.nodes[0].children[1];
        let (lines, selected) = tree_lines(game, variation, &Theme::default());
        let text: Vec<String> = lines.iter().map(|line| line.to_string()).collect();
        assert!(text.iter().any(|line| line == "1. e4 e5"));
        assert_eq!(text[selected], "└─ 1. d4 d5");
        let black = game.nodes[variation].children[0];
        assert_eq!(tree_lines(game, black, &Theme::default()).1, selected);
    }

    #[test]
    fn black_variations_are_shown_before_main_continuation() {
        let games = parse_games(Cursor::new(b"1. e4 e5 (1... c5 2. Nf3) 2. Nf3 *")).unwrap();
        let (lines, _) = tree_lines(&games[0], 0, &Theme::default());
        let text: Vec<String> = lines.iter().map(|line| line.to_string()).collect();
        assert_eq!(
            &text[1..],
            ["1. e4 e5", "└─ 1... c5", "   2. Nf3", "2. Nf3"]
        );
    }

    #[test]
    fn empty_search_does_not_select_a_game() {
        let games = parse_games(Cursor::new(b"[White \"Alice\"]\n\n1. e4 *")).unwrap();
        let mut app = App::new(games, PathBuf::from("test.pgn"), String::new());
        assert_eq!(app.screen, Screen::Games);
        app.search = "no existe".into();
        app.apply_search();
        assert!(app.filtered.is_empty());
        assert_eq!(app.list.selected(), None);
        app.search.clear();
        app.apply_search();
        assert_eq!(app.list.selected(), Some(0));
    }

    #[test]
    fn theme_parses_defaults_and_rejects_invalid_values() {
        let theme =
            Theme::parse("# tema\nlight_square = 12\nwhite_piece=15\nborder=default\n").unwrap();
        assert_eq!(theme.light_square, UiColor::Indexed(12));
        assert_eq!(theme.dark_square, Theme::default().dark_square);
        assert_eq!(theme.border, UiColor::Reset);
        assert!(Theme::parse("foreground=256").is_err());
        assert!(Theme::parse("desconocido=1").is_err());
        assert!(Theme::parse("foreground").is_err());
    }

    #[test]
    fn bundled_nord_theme_is_valid() {
        let theme = Theme::parse(include_str!("../themes/nord.conf")).unwrap();
        assert_eq!(theme.light_square, UiColor::Indexed(7));
        assert_eq!(theme.dark_square, UiColor::Indexed(8));
        assert_eq!(
            Theme::parse("light_square=#81a1c1").unwrap().light_square,
            UiColor::Rgb(0x81, 0xa1, 0xc1)
        );
        assert_eq!(theme.selection_background, UiColor::Indexed(6));
        assert!(Theme::parse("light_square=#123").is_err());
        assert!(Theme::parse("light_square=#zzzzzz").is_err());
    }

    #[test]
    fn board_uses_configured_colors() {
        let theme = Theme::parse(
            "light_square=21\ndark_square=22\nwhite_piece=23\nblack_piece=24\nannotation_red=25",
        )
        .unwrap();
        let area = Rect::new(0, 0, 40, 24);
        let mut buffer = Buffer::empty(area);
        let annotations = Annotations {
            squares: vec![MarkedSquare {
                square: Square::A4,
                color: AnnotationColor::Red,
            }],
            ..Annotations::default()
        };
        Board {
            position: &Chess::default(),
            annotations: &annotations,
            theme: &theme,
        }
        .render(area, &mut buffer);
        let (x, y) = square_center(area, Square::A1);
        assert_eq!(buffer[(x as u16, y as u16)].fg, UiColor::Indexed(23));
        assert_eq!(buffer[(x as u16, y as u16)].bg, UiColor::Indexed(22));
        let (x, y) = square_center(area, Square::A8);
        assert_eq!(buffer[(x as u16, y as u16)].fg, UiColor::Indexed(24));
        assert_eq!(buffer[(x as u16, y as u16)].bg, UiColor::Indexed(21));
        let (x, y) = square_center(area, Square::A4);
        assert_eq!(
            buffer[((x - 2) as u16, (y - 1) as u16)].fg,
            UiColor::Indexed(25)
        );
    }

    #[test]
    fn board_fits_and_has_equal_squares() {
        for (width, height) in [(40, 24), (55, 30), (80, 40), (120, 70)] {
            let area = Rect::new(3, 4, width, height);
            let (x, y, square_width, square_height) = board_metrics(area).unwrap();
            assert_eq!((square_width, square_height), (5, 3));
            assert!(x >= area.x && x + square_width * 8 <= area.x + width);
            assert!(y >= area.y && y + square_height * 8 <= area.y + height);
            assert_eq!(square_rect(area, 7, 7).unwrap().width, square_width);
        }
        assert!(board_metrics(Rect::new(0, 0, 39, 24)).is_none());
        assert!(board_metrics(Rect::new(0, 0, 40, 23)).is_none());
    }

    #[test]
    fn layout_keeps_board_compact_and_shows_pgn() {
        for area in [Rect::new(0, 0, 80, 34), Rect::new(0, 0, 50, 34)] {
            let (board, pgn) = content_layout(area);
            assert!(board.height >= 26);
            assert!(board.width >= 42);
            assert!(pgn.width > 0 && pgn.height >= 3);
        }
    }

    #[test]
    fn ascii_symbols_distinguish_both_colors() {
        for (role, symbol) in [
            (Role::King, 'K'),
            (Role::Queen, 'Q'),
            (Role::Rook, 'R'),
            (Role::Bishop, 'B'),
            (Role::Knight, 'N'),
            (Role::Pawn, 'P'),
        ] {
            assert_eq!(piece_symbol(Color::White, role), symbol);
            assert_eq!(
                piece_symbol(Color::Black, role),
                symbol.to_ascii_lowercase()
            );
        }
    }

    #[test]
    fn piece_fits_in_square() {
        let area = Rect::new(0, 0, 5, 3);
        let mut buffer = Buffer::empty(area);
        draw_piece(
            &mut buffer,
            area,
            Color::White,
            Role::King,
            &Theme::default(),
        );
        assert_eq!(buffer[(0, 0)].symbol(), " ");
        assert_eq!(buffer[(2, 1)].symbol(), "K");
        assert_eq!(buffer[(1, 1)].symbol(), " ");
        assert_eq!(buffer[(3, 1)].symbol(), " ");
        assert_eq!(buffer[(2, 0)].symbol(), " ");
        assert_eq!(buffer[(2, 2)].symbol(), " ");
        assert_eq!(buffer[(2, 1)].fg, UiColor::Indexed(15));
        let mut black_buffer = Buffer::empty(area);
        draw_piece(
            &mut black_buffer,
            area,
            Color::Black,
            Role::King,
            &Theme::default(),
        );
        assert_eq!(black_buffer[(2, 1)].symbol(), "k");
        assert_eq!(black_buffer[(2, 1)].fg, UiColor::Indexed(0));
    }

    #[test]
    fn board_uses_terminal_palette_and_marks_empty_squares() {
        let area = Rect::new(0, 0, 40, 24);
        let mut buffer = Buffer::empty(area);
        let annotations = Annotations {
            squares: vec![MarkedSquare {
                square: Square::A4,
                color: AnnotationColor::Red,
            }],
            ..Annotations::default()
        };
        Board {
            position: &Chess::default(),
            annotations: &annotations,
            theme: &Theme::default(),
        }
        .render(area, &mut buffer);
        let (x, y) = square_center(area, Square::A4);
        let corner = &buffer[((x - 2) as u16, (y - 1) as u16)];
        assert_eq!(corner.symbol(), "+");
        assert_eq!(corner.fg, UiColor::Indexed(1));
        assert!(matches!(corner.bg, UiColor::Indexed(4 | 6)));
        let (x, y) = square_center(area, Square::A1);
        assert_eq!(buffer[(x as u16, y as u16)].symbol(), "R");
    }

    #[test]
    fn canvas_arrow_preserves_pieces_and_board_background() {
        let area = Rect::new(0, 0, 40, 24);
        let mut buffer = Buffer::empty(area);
        let annotations = Annotations {
            arrows: vec![Arrow {
                from: Square::C1,
                to: Square::F4,
                color: AnnotationColor::Green,
            }],
            ..Annotations::default()
        };
        Board {
            position: &Chess::default(),
            annotations: &annotations,
            theme: &Theme::default(),
        }
        .render(area, &mut buffer);
        let (x, y) = square_center(area, Square::C1);
        assert_eq!(buffer[(x as u16, y as u16)].symbol(), "B");
        assert!(buffer.content.iter().any(|cell| {
            cell.symbol()
                .chars()
                .any(|c| ('\u{2801}'..='\u{28ff}').contains(&c))
                && cell.fg == UiColor::Indexed(2)
                && matches!(cell.bg, UiColor::Indexed(4 | 6))
        }));
    }

    #[test]
    fn parses_games_and_builds_positions() {
        let pgn = b"[White \"Ada\"]\n[Black \"Grace\"]\n[Result \"1-0\"]\n\n1. e4 e5 2. Nf3 1-0";
        let mut reader = Reader::new(Cursor::new(pgn));
        let game = reader
            .read_game(&mut GameVisitor)
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(game.title(), "Ada – Grace  1-0");
        assert_eq!(game.moves, ["e4", "e5", "Nf3"]);
        assert_eq!(game.positions.len(), 4);
    }

    #[test]
    fn parses_standard_arrow_and_square_comment_annotations() {
        let pgn =
            b"[White \"Ada\"]\n[Black \"Grace\"]\n\n1. e4 {[%cal Ge2e4,Rh7h5][%csl Ra1,Yb2]} e5 *";
        let mut reader = Reader::new(Cursor::new(pgn));
        let game = reader
            .read_game(&mut GameVisitor)
            .unwrap()
            .unwrap()
            .unwrap();
        let annotations = &game.annotations[1];
        assert_eq!(annotations.arrows.len(), 2);
        assert_eq!(annotations.arrows[0].from, Square::E2);
        assert_eq!(annotations.arrows[0].to, Square::E4);
        assert_eq!(annotations.squares.len(), 2);
        assert_eq!(annotations.squares[0].square, Square::A1);
        assert_eq!(annotations.squares[1].square, Square::B2);
    }

    #[test]
    fn parses_nested_variations_without_changing_main_line() {
        let pgn = b"[Result \"*\"]\n\n1. e4 {principal} (1. d4 {variante} d5 (1... Nf6)) e5 *";
        let game = parse_games(Cursor::new(pgn)).unwrap().remove(0);
        assert_eq!(game.moves, ["e4", "e5"]);
        let root = &game.nodes[0];
        assert_eq!(root.children.len(), 2);
        let first = &game.nodes[root.children[0]];
        let alternative = &game.nodes[root.children[1]];
        assert_eq!(first.san.as_deref(), Some("e4"));
        assert_eq!(alternative.san.as_deref(), Some("d4"));
        assert_eq!(alternative.comments, ["variante"]);
        assert_eq!(alternative.children.len(), 2);
        assert_eq!(
            game.nodes[alternative.children[1]].san.as_deref(),
            Some("Nf6")
        );
    }

    #[test]
    fn save_preserves_variations_and_rejects_external_changes() {
        let (path, mut file) = temporary_file(&env::temp_dir()).unwrap();
        let original = "[White \"A\"]\n[Black \"B\"]\n[Result \"*\"]\n\n1. e4 *\n";
        file.write_all(original.as_bytes()).unwrap();
        drop(file);
        let games = parse_games(Cursor::new(original.as_bytes())).unwrap();
        let mut app = App::new(games, path.clone(), original.into());
        let draft = "[White \"A\"]\n[Black \"B\"]\n[Result \"*\"]\n\n1. e4 {comentario [%cal Ge2e4]} (1. d4 d5) e5 *\n";
        app.draft = draft.into();
        app.dirty = true;
        save_draft(&mut app).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), draft);
        assert!(!app.dirty);
        fs::write(&path, "cambio externo").unwrap();
        app.draft.push(' ');
        app.dirty = true;
        assert!(save_draft(&mut app).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "cambio externo");
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn game_ranges_preserve_other_games_and_comments() {
        let text = "[Event \"One\"]\n[Result \"*\"]\n\n1. e4 { [Event \"not a game\"] } e5 *\n\n[Event \"Two\"]\n[Result \"*\"]\n\n1. d4 d5 *\n";
        let first = game_range(text, 0).unwrap();
        let second = game_range(text, 1).unwrap();
        assert!(text[first.clone()].contains("not a game"));
        assert!(text[second.clone()].contains("[Event \"Two\"]"));
        let mut modified = text.to_owned();
        modified.replace_range(
            second.clone(),
            "[Event \"Changed\"]\n[Result \"*\"]\n\n1. c4 *",
        );
        assert_eq!(&modified[..second.start], &text[..second.start]);
        assert_eq!(
            parse_games(Cursor::new(modified.as_bytes())).unwrap().len(),
            2
        );
        let mut modified_first = text.to_owned();
        modified_first.replace_range(first, "[Result \"*\"]\n\n1. Nf3 *");
        assert_eq!(
            parse_games(Cursor::new(modified_first.as_bytes()))
                .unwrap()
                .len(),
            2
        );
        assert!(game_range(text, 2).is_err());
    }
}
