use std::{
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
        Arc,
    },
    thread,
};

use shakmaty::{fen::Fen, Chess, Color, EnPassantMode, Position};

pub(crate) enum Event {
    Progress { completed: usize, total: usize },
    Finished(Result<Vec<Option<String>>, String>),
}

pub(crate) fn start(
    path: String,
    positions: Vec<Chess>,
    depth: u8,
    threads: u8,
    hash_mb: u16,
) -> (Receiver<Event>, Arc<AtomicBool>) {
    let (sender, receiver) = mpsc::channel();
    let canceled = Arc::new(AtomicBool::new(false));
    let worker_cancel = Arc::clone(&canceled);
    thread::spawn(move || {
        let result = analyze(
            &path,
            &positions,
            depth,
            threads,
            hash_mb,
            &worker_cancel,
            &sender,
        );
        let _ = sender.send(Event::Finished(result));
    });
    (receiver, canceled)
}

pub(crate) fn analyze_sync_with_progress(
    path: &str,
    positions: &[Chess],
    depth: u8,
    threads: u8,
    hash_mb: u16,
    mut progress: impl FnMut(usize, usize),
) -> Result<Vec<Option<String>>, String> {
    let (receiver, _canceled) = start(path.to_owned(), positions.to_vec(), depth, threads, hash_mb);
    loop {
        match receiver
            .recv()
            .map_err(|_| "analysis ended without a result")?
        {
            Event::Progress { completed, total } => progress(completed, total),
            Event::Finished(result) => return result,
        }
    }
}

fn analyze(
    path: &str,
    positions: &[Chess],
    depth: u8,
    threads: u8,
    hash_mb: u16,
    canceled: &AtomicBool,
    sender: &Sender<Event>,
) -> Result<Vec<Option<String>>, String> {
    let mut child = Command::new(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("could not start the engine: {error}"))?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or("stdin of the engine unavailable")?;
    let stdout = child
        .stdout
        .take()
        .ok_or("stdout of the engine unavailable")?;
    let mut reader = BufReader::new(stdout);

    writeln!(stdin, "uci").map_err(|error| error.to_string())?;
    wait_for(&mut reader, "uciok", canceled, &mut stdin)?;
    writeln!(
        stdin,
        "setoption name Threads value {threads}\nsetoption name Hash value {hash_mb}\nsetoption name MultiPV value 1\nisready"
    )
    .map_err(|error| error.to_string())?;
    wait_for(&mut reader, "readyok", canceled, &mut stdin)?;

    let total = positions.len();
    let mut evaluations = Vec::with_capacity(total);
    for (index, position) in positions.iter().enumerate() {
        if canceled.load(Ordering::Relaxed) {
            let _ = writeln!(stdin, "quit");
            let _ = child.kill();
            let _ = child.wait();
            return Err("analysis cancelado".into());
        }
        let fen = Fen::from_position(position, EnPassantMode::Legal).to_string();
        writeln!(stdin, "position fen {fen}\ngo depth {depth}")
            .map_err(|error| error.to_string())?;
        let mut evaluation = None;
        loop {
            if canceled.load(Ordering::Relaxed) {
                writeln!(stdin, "stop").map_err(|error| error.to_string())?;
            }
            let mut line = String::new();
            let read = reader
                .read_line(&mut line)
                .map_err(|error| error.to_string())?;
            if read == 0 {
                return Err("the engine terminated during analysis".into());
            }
            let line = line.trim();
            if line.starts_with("info ") {
                if let Some(score) =
                    crate::engine::parse_score(line, position.turn() == Color::White)
                {
                    evaluation = display_score_to_pgn(&score);
                }
            } else if line.starts_with("bestmove ") {
                break;
            }
        }
        if canceled.load(Ordering::Relaxed) {
            let _ = writeln!(stdin, "quit");
            let _ = child.kill();
            let _ = child.wait();
            return Err("analysis cancelado".into());
        }
        evaluations.push(evaluation);
        let _ = sender.send(Event::Progress {
            completed: index + 1,
            total,
        });
    }
    let _ = writeln!(stdin, "quit");
    let _ = child.wait();
    Ok(evaluations)
}

fn wait_for(
    reader: &mut BufReader<std::process::ChildStdout>,
    expected: &str,
    canceled: &AtomicBool,
    stdin: &mut std::process::ChildStdin,
) -> Result<(), String> {
    loop {
        if canceled.load(Ordering::Relaxed) {
            let _ = writeln!(stdin, "quit");
            return Err("analysis cancelado".into());
        }
        let mut line = String::new();
        if reader
            .read_line(&mut line)
            .map_err(|error| error.to_string())?
            == 0
        {
            return Err(format!("the engine did not respond {expected}"));
        }
        if line.trim() == expected {
            return Ok(());
        }
    }
}

fn display_score_to_pgn(display: &str) -> Option<String> {
    let (score, depth) = display.split_once(" · depth ")?;
    let score = score.trim_start_matches(['+', '≤', '≥']);
    Some(format!("{score},{depth}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_scores_become_pgn_eval_directives() {
        assert_eq!(
            display_score_to_pgn("+0.42 · depth 12").as_deref(),
            Some("0.42,12")
        );
        assert_eq!(
            display_score_to_pgn("#-3 · depth 8").as_deref(),
            Some("#-3,8")
        );
        assert_eq!(
            display_score_to_pgn("≥+1.50 · depth 20").as_deref(),
            Some("1.50,20")
        );
    }

    #[cfg(unix)]
    #[test]
    fn synchronous_analysis_returns_pgn_eval_values() {
        use std::{fs, os::unix::fs::PermissionsExt};
        let path = std::env::temp_dir().join(format!("pgnix-cli-uci-test-{}", std::process::id()));
        fs::write(
            &path,
            "#!/bin/sh\nwhile IFS= read -r line; do\ncase \"$line\" in\nuci) echo uciok;;\nisready) echo readyok;;\n'go depth '*) echo 'info depth 5 score cp 42'; echo 'bestmove e2e4';;\nquit) exit;;\nesac\ndone\n",
        )
        .unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        let scores = analyze_sync_with_progress(
            path.to_str().unwrap(),
            &[Chess::default()],
            5,
            1,
            64,
            |_, _| {},
        )
        .unwrap();
        assert_eq!(scores, [Some("0.42,5".into())]);
        fs::remove_file(path).unwrap();
    }
}
