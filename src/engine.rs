use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant},
};

use shakmaty::{Chess, Color, EnPassantMode, Position, fen::Fen, san::San, uci::UciMove};

#[derive(Default)]
pub(crate) struct Engine {
    pub path: String,
    pub depth: u8,
    pub threads: u8,
    pub hash_mb: u16,
    pub multipv: u8,
    pub enabled: bool,
    pub status: String,
    pub evaluation: Option<String>,
    pub principal_variation: Vec<String>,
    pub variations: Vec<String>,
    pub candidate_variations: Vec<Vec<String>>,
    pub selected_line: usize,
    session: Option<Session>,
    position: Option<String>,
    analysis_position: Option<Chess>,
}

struct Session {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    stage: Stage,
    started: Instant,
    white_to_move: bool,
}

#[derive(PartialEq)]
enum Stage {
    Uci,
    Ready,
    Searching,
    Done,
}

impl Engine {
    pub fn new() -> Self {
        Self {
            path: String::new(),
            depth: 18,
            threads: 1,
            hash_mb: 64,
            multipv: 3,
            enabled: false,
            status: "Desactivado".into(),
            evaluation: None,
            principal_variation: Vec::new(),
            variations: Vec::new(),
            candidate_variations: Vec::new(),
            selected_line: 0,
            session: None,
            position: None,
            analysis_position: None,
        }
    }

    pub fn stop(&mut self) {
        if let Some(mut session) = self.session.take() {
            let _ = writeln!(session.stdin, "quit");
            let _ = session.child.kill();
            let _ = session.child.wait();
        }
        self.position = None;
        self.analysis_position = None;
        self.evaluation = None;
        self.principal_variation.clear();
        self.variations.clear();
        self.candidate_variations.clear();
        self.selected_line = 0;
    }

    pub fn sync(&mut self, position: Option<&Chess>) {
        if !self.enabled || position.is_none() {
            self.stop();
            return;
        }
        let position = position.expect("checked above");
        let fen = Fen::from_position(position, EnPassantMode::Legal).to_string();
        if self.position.as_ref() == Some(&fen) {
            return;
        }
        self.stop();
        self.evaluation = None;
        self.principal_variation.clear();
        self.variations.clear();
        self.candidate_variations.clear();
        self.selected_line = 0;
        self.analysis_position = Some(position.clone());
        // Remember failed starts as well, so an invalid path is not retried every frame.
        self.position = Some(fen.clone());
        let result = (|| -> std::io::Result<Session> {
            let mut child = Command::new(&self.path)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()?;
            let mut stdin = child.stdin.take().expect("piped stdin");
            let stdout = child.stdout.take().expect("piped stdout");
            let (tx, lines) = mpsc::sync_channel(1024);
            thread::spawn(move || {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    if tx.send(line).is_err() {
                        break;
                    }
                }
            });
            if let Err(error) = writeln!(stdin, "uci") {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
            Ok(Session {
                child,
                stdin,
                lines,
                stage: Stage::Uci,
                started: Instant::now(),
                white_to_move: position.turn() == Color::White,
            })
        })();
        match result {
            Ok(session) => {
                self.session = Some(session);
                self.status = "Iniciando motor…".into();
            }
            Err(error) => self.status = format!("Error al iniciar motor: {error}"),
        }
    }

    pub fn update(&mut self) {
        let Some(session) = &mut self.session else {
            return;
        };
        let mut failure = None;
        for _ in 0..256 {
            let line = match session.lines.try_recv() {
                Ok(line) => line,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if session.stage != Stage::Done {
                        failure = Some("El motor terminó inesperadamente".to_owned());
                    }
                    break;
                }
            };
            if line.trim() == "uciok" && session.stage == Stage::Uci {
                if let Err(error) = writeln!(
                    session.stdin,
                    "setoption name Threads value {}\nsetoption name Hash value {}",
                    self.threads, self.hash_mb
                ) {
                    failure = Some(error.to_string());
                    break;
                }
                if let Err(error) = writeln!(
                    session.stdin,
                    "setoption name MultiPV value {}",
                    self.multipv
                ) {
                    failure = Some(error.to_string());
                    break;
                }
                if let Err(error) = writeln!(session.stdin, "isready") {
                    failure = Some(error.to_string());
                    break;
                }
                session.stage = Stage::Ready;
                session.started = Instant::now();
            } else if line.trim() == "readyok" && session.stage == Stage::Ready {
                let fen = self.position.as_deref().unwrap_or_default();
                if let Err(error) =
                    writeln!(session.stdin, "position fen {fen}\ngo depth {}", self.depth)
                {
                    failure = Some(error.to_string());
                    break;
                }
                session.stage = Stage::Searching;
                self.status = "Analizando…".into();
            } else if session.stage == Stage::Searching && line.starts_with("info ") {
                let variation_index = parse_multipv_index(&line);
                if variation_index == 1
                    && let Some(score) = parse_score(&line, session.white_to_move)
                {
                    self.evaluation = Some(score);
                }
                if let Some(pv) = parse_principal_variation(&line) {
                    let pv = self
                        .analysis_position
                        .as_ref()
                        .map(|position| pv_to_san(position, &pv))
                        .unwrap_or(pv);
                    if variation_index == self.selected_line + 1 {
                        self.principal_variation = pv.clone();
                    }
                    let slot = variation_index.saturating_sub(1);
                    self.candidate_variations.resize(slot + 1, Vec::new());
                    self.candidate_variations[slot] = pv.clone();
                    if let Some(score) = parse_score(&line, session.white_to_move) {
                        let item = format!("{variation_index}. {} · {}", score, pv.join(" "));
                        self.variations.resize(slot + 1, String::new());
                        self.variations[slot] = item;
                    }
                }
            } else if session.stage == Stage::Searching && line.starts_with("bestmove ") {
                session.stage = Stage::Done;
                self.status = "Análisis completado".into();
            }
        }
        if matches!(session.stage, Stage::Uci | Stage::Ready)
            && session.started.elapsed() > Duration::from_secs(10)
        {
            failure = Some("El motor no respondió al protocolo UCI".into());
        }
        if let Some(error) = failure {
            self.stop();
            self.enabled = false;
            self.status = error;
        }
    }

    pub fn select_candidate(&mut self, index: usize) -> bool {
        let Some(variation) = self.candidate_variations.get(index) else {
            return false;
        };
        self.selected_line = index;
        self.principal_variation.clone_from(variation);
        true
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop();
    }
}

pub(crate) fn parse_score(line: &str, white_to_move: bool) -> Option<String> {
    let words: Vec<_> = line.split_whitespace().collect();
    let i = words.iter().position(|&word| word == "score")?;
    let value: i32 = words.get(i + 2)?.parse().ok()?;
    let value = if white_to_move {
        value
    } else {
        value.saturating_neg()
    };
    let bound = match words.get(i + 3).copied() {
        Some("lowerbound") if white_to_move => "≥",
        Some("lowerbound") => "≤",
        Some("upperbound") if white_to_move => "≤",
        Some("upperbound") => "≥",
        _ => "",
    };
    let score = match *words.get(i + 1)? {
        "cp" => format!("{bound}{:+.2}", f64::from(value) / 100.0),
        "mate" => format!("{bound}#{value:+}"),
        _ => return None,
    };
    let depth = words
        .iter()
        .position(|&w| w == "depth")
        .and_then(|i| words.get(i + 1))
        .copied()
        .unwrap_or("?");
    Some(format!("{score} · profundidad {depth}"))
}

fn parse_multipv_index(line: &str) -> usize {
    line.split_whitespace()
        .position(|word| word == "multipv")
        .and_then(|index| line.split_whitespace().nth(index + 1))
        .and_then(|value| value.parse().ok())
        .unwrap_or(1)
}

fn parse_principal_variation(line: &str) -> Option<Vec<String>> {
    let start = line.split_whitespace().position(|word| word == "pv")?;
    let variation: Vec<_> = line
        .split_whitespace()
        .skip(start + 1)
        .take(12)
        .map(str::to_owned)
        .collect();
    (!variation.is_empty()).then_some(variation)
}

fn pv_to_san(position: &Chess, pv: &[String]) -> Vec<String> {
    let mut position = position.clone();
    pv.iter()
        .map(|uci| {
            let Ok(uci_move) = UciMove::from_ascii(uci.as_bytes()) else {
                return uci.clone();
            };
            let Ok(mv) = uci_move.to_move(&position) else {
                return uci.clone();
            };
            let san = San::from_move(&position, mv);
            position.play_unchecked(mv);
            san.to_string()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scores_are_from_whites_perspective() {
        assert_eq!(
            parse_score("info depth 12 score cp 34", true).as_deref(),
            Some("+0.34 · profundidad 12")
        );
        assert_eq!(
            parse_score("info depth 7 score mate -3", false).as_deref(),
            Some("#+3 · profundidad 7")
        );
    }

    #[test]
    fn keeps_the_engine_principal_variation() {
        assert_eq!(
            parse_principal_variation("info depth 12 score cp 34 pv e2e4 e7e5 g1f3"),
            Some(vec!["e2e4".into(), "e7e5".into(), "g1f3".into()])
        );
        assert_eq!(parse_principal_variation("info depth 12 score cp 34"), None);
        assert_eq!(
            parse_multipv_index("info depth 12 multipv 3 score cp 34 pv e2e4"),
            3
        );
        assert_eq!(parse_multipv_index("info depth 12 score cp 34"), 1);
    }

    #[test]
    fn converts_principal_variation_to_san() {
        assert_eq!(
            pv_to_san(
                &Chess::default(),
                &["e2e4".into(), "e7e5".into(), "g1f3".into()]
            ),
            ["e4", "e5", "Nf3"]
        );
    }

    #[test]
    fn selected_candidate_becomes_the_preview_line() {
        let mut engine = Engine::new();
        engine.candidate_variations = vec![
            vec!["e4".into(), "e5".into()],
            vec!["d4".into(), "d5".into()],
        ];
        assert!(engine.select_candidate(1));
        assert_eq!(engine.principal_variation, ["d4", "d5"]);
        assert!(!engine.select_candidate(2));
    }

    #[cfg(unix)]
    #[test]
    fn engine_handshake_and_analysis() {
        use std::{fs, os::unix::fs::PermissionsExt};
        let path = std::env::temp_dir().join(format!("pgnix-uci-test-{}", std::process::id()));
        fs::write(&path, "#!/bin/sh\nwhile IFS= read -r line; do\ncase \"$line\" in\nuci) echo 'id name Test'; echo uciok;;\nisready) echo readyok;;\n'go depth '*) echo 'info depth 5 score cp 42'; echo 'bestmove e2e4';;\nquit) exit;;\nesac\ndone\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        let mut engine = Engine::new();
        engine.path = path.to_string_lossy().into_owned();
        engine.enabled = true;
        engine.sync(Some(&Chess::default()));
        let deadline = Instant::now() + Duration::from_secs(3);
        while engine.status != "Análisis completado" && Instant::now() < deadline {
            engine.update();
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(engine.status, "Análisis completado");
        assert_eq!(engine.evaluation.as_deref(), Some("+0.42 · profundidad 5"));
        engine.stop();
        fs::remove_file(path).unwrap();
    }
}
