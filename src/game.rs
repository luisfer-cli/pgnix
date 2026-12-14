use std::{
    collections::BTreeMap,
    error::Error,
    fs::File,
    io::{self, BufReader, Cursor, Seek},
    ops::ControlFlow,
    path::Path,
};

use pgn_reader::{Nag, RawComment, RawTag, Reader, SanPlus, Skip, Visitor};
use shakmaty::{CastlingMode, Chess, File as ChessFile, Position, Rank, Square, fen::Fen};

#[derive(Clone)]
pub(crate) struct Game {
    pub(crate) tags: BTreeMap<String, String>,
    pub(crate) moves: Vec<String>,
    pub(crate) positions: Vec<Chess>,
    pub(crate) annotations: Vec<Annotations>,
    pub(crate) nodes: Vec<MoveNode>,
}

#[derive(Clone)]
pub(crate) struct MoveNode {
    pub(crate) parent: Option<usize>,
    pub(crate) children: Vec<usize>,
    pub(crate) san: Option<String>,
    pub(crate) position: Chess,
    pub(crate) comments: Vec<String>,
    pub(crate) annotations: Annotations,
    pub(crate) nags: Vec<u8>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Annotations {
    pub(crate) arrows: Vec<Arrow>,
    pub(crate) squares: Vec<MarkedSquare>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Arrow {
    pub(crate) from: Square,
    pub(crate) to: Square,
    pub(crate) color: AnnotationColor,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MarkedSquare {
    pub(crate) square: Square,
    pub(crate) color: AnnotationColor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AnnotationColor {
    Green,
    Red,
    Yellow,
    Blue,
}

impl Game {
    pub(crate) fn tag(&self, name: &str) -> &str {
        self.tags.get(name).map(String::as_str).unwrap_or("?")
    }

    pub(crate) fn title(&self) -> String {
        format!(
            "{} – {}  {}",
            self.tag("White"),
            self.tag("Black"),
            self.tag("Result")
        )
    }

    pub(crate) fn matches(&self, query: &str) -> bool {
        query.split_whitespace().all(|term| self.matches_term(term))
    }

    fn matches_term(&self, term: &str) -> bool {
        let Some((field, value)) = term.split_once(':') else {
            let value = term.to_lowercase();
            return self
                .tags
                .values()
                .any(|tag| tag.to_lowercase().contains(&value));
        };
        let field = field.trim().to_ascii_lowercase();
        let value = value.trim().to_ascii_lowercase();
        let tag_name = match field.as_str() {
            "white" | "blancas" => "White",
            "black" | "negras" => "Black",
            "event" | "evento" => "Event",
            "site" | "lugar" => "Site",
            "date" | "fecha" => "Date",
            "result" | "resultado" => "Result",
            "round" | "ronda" => "Round",
            "eco" => "ECO",
            "opening" | "apertura" => "Opening",
            "elo" => {
                if let Some(minimum) = value.strip_suffix('+').and_then(|n| n.parse::<u32>().ok()) {
                    return ["WhiteElo", "BlackElo"]
                        .iter()
                        .any(|key| self.tag(key).parse::<u32>().is_ok_and(|elo| elo >= minimum));
                }
                return ["WhiteElo", "BlackElo"]
                    .iter()
                    .any(|key| self.tag_matches(key, &value));
            }
            "whiteelo" | "elo_blancas" => "WhiteElo",
            "blackelo" | "elo_negras" => "BlackElo",
            _ => return self.tag_matches(field.as_str(), &value),
        };
        if (field == "date" || field == "fecha")
            && let Some((start, end)) = value.split_once("..")
        {
            let date = self.tag(tag_name).to_ascii_lowercase();
            return (start.is_empty() || date.as_str() >= start)
                && (end.is_empty() || date.as_str() <= end || date.starts_with(end));
        }
        if matches!(
            field.as_str(),
            "elo" | "whiteelo" | "blackelo" | "elo_blancas" | "elo_negras"
        ) && let Some(minimum) = value.strip_suffix('+').and_then(|n| n.parse::<u32>().ok())
        {
            return self
                .tag(tag_name)
                .parse::<u32>()
                .is_ok_and(|elo| elo >= minimum);
        }
        self.tag_matches(tag_name, &value)
    }

    fn tag_matches(&self, key: &str, value: &str) -> bool {
        self.tags
            .iter()
            .any(|(name, tag)| name.eq_ignore_ascii_case(key) && tag.to_lowercase().contains(value))
    }

    pub(crate) fn pgn(&self) -> String {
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
        for nag in &current.nags {
            output.push_str(&format!(" ${nag}"));
        }
        for comment in &current.comments {
            output.push_str(" {");
            output.push_str(comment);
            output.push('}');
        }
    }
    output.push(' ');
}

pub(crate) struct BuildingGame {
    game: Game,
    position: Chess,
    ply: usize,
    node: usize,
    variation_stack: Vec<Option<(usize, Chess)>>,
}

pub(crate) struct GameVisitor;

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
                    nags: Vec::new(),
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
                        nags: Vec::new(),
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

    fn nag(&mut self, movetext: &mut Self::Movetext, nag: Nag) -> ControlFlow<Self::Output> {
        if let Ok(building) = movetext {
            building.game.nodes[building.node].nags.push(nag.0);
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

pub(crate) fn parse_annotations(comment: &str, annotations: &mut Annotations) {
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

#[cfg(test)]
#[derive(Default, Debug, PartialEq, Eq)]
pub(crate) struct MoveInfo {
    pub(crate) evaluation: Option<String>,
    pub(crate) clock: Option<String>,
    pub(crate) elapsed: Option<String>,
}

#[cfg(test)]
pub(crate) fn move_info(comments: &[String]) -> MoveInfo {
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

pub(crate) fn load_games(path: &Path) -> Result<Vec<Game>, Box<dyn Error>> {
    parse_games(BufReader::new(File::open(path)?))
}

pub(crate) fn parse_games(input: impl io::Read) -> Result<Vec<Game>, Box<dyn Error>> {
    let mut reader = Reader::new(input);
    let mut visitor = GameVisitor;
    let mut games = Vec::new();
    while let Some(game) = reader.read_game(&mut visitor)? {
        games.push(game.map_err(|message| io::Error::new(io::ErrorKind::InvalidData, message))?);
    }
    Ok(games)
}

pub(crate) fn game_range(
    text: &str,
    index: usize,
) -> Result<std::ops::Range<usize>, Box<dyn Error>> {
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
