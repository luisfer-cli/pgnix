use std::{env, error::Error, path::Path};

use crate::{Game, formatted_moves, load_games, run_tui};

fn print_usage() {
    eprintln!(
        "chessdb — explorador de bases PGN\n\nUSO:\n  chessdb <archivo.pgn>\n  chessdb tui <archivo.pgn>\n  chessdb list <archivo.pgn> [filtro]\n  chessdb show <archivo.pgn> <número>"
    );
}

pub(crate) fn run() -> Result<(), Box<dyn Error>> {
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
