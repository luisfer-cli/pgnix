use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    error::Error,
    fs::OpenOptions,
    io::{self, Cursor, Read, Write},
    path::Path,
};

use shakmaty::{CastlingMode, Chess, EnPassantMode, fen::Fen};

use crate::{Game, full_analysis, game::parse_games, load_games};

fn print_usage() {
    eprintln!(
        "pgnix — explorador de bases PGN

USO:
  pgnix <archivo.pgn> | tui <archivo.pgn>
  pgnix list <archivo.pgn|-> [filtros...] [--format text|csv|json]
  pgnix search <archivo.pgn|-> <filtros...> [--format text|csv|json]
  pgnix show <archivo.pgn|-> <partida>
  pgnix inspect <archivo.pgn|-> <partida> <ply>
  pgnix validate <archivo.pgn|->
  pgnix convert <archivo.pgn|-> --to pgn|csv|json --output archivo|-
  pgnix find-position <archivo.pgn|-> (--fen FEN | --game N --ply N)
  pgnix openings <archivo.pgn|-> (--fen FEN | --game N --ply N)
  pgnix analyze <archivo.pgn|-> [--engine UCI] [--depth N] [--threads N] [--hash MB] [--output archivo|-]
  pgnix stats <archivo.pgn|-> [--by player|opening|year]
  pgnix export <archivo.pgn|-> [filtros...] --output archivo|-
  pgnix dedupe <archivo.pgn|-> [--dry-run] [--output archivo|-]
  pgnix --help"
    );
}

pub(crate) fn run() -> Result<(), Box<dyn Error>> {
    let args = env::args().skip(1).collect::<Vec<_>>();
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        print_usage();
        return Ok(());
    }
    match args[0].as_str() {
        "tui" if args.len() == 2 => crate::run_tui(Path::new(&args[1])),
        "list" | "search" => list_command(&args[1..]),
        "show" if args.len() == 3 => {
            let games = read_games(&args[1])?;
            let game = get_game(&games, &args[2])?;
            println!("{}\n{}", game.title(), crate::formatted_moves(game, None));
            Ok(())
        }
        "inspect" if args.len() == 4 => inspect_command(&args[1..]),
        "validate" if args.len() == 2 => validate_command(&args[1]),
        "convert" => convert_command(&args[1..]),
        "find-position" | "openings" => position_command(&args[0], &args[1..]),
        "analyze" => analyze_command(&args[1..]),
        "stats" => stats_command(&args[1..]),
        "export" => export_command(&args[1..]),
        "dedupe" => dedupe_command(&args[1..]),
        _ => {
            print_usage();
            Err(format!("uso no válido para '{}'", args[0]).into())
        }
    }
}

fn read_games(source: &str) -> Result<Vec<Game>, Box<dyn Error>> {
    if source != "-" {
        return load_games(Path::new(source));
    }
    let mut input = String::new();
    io::stdin().read_to_string(&mut input)?;
    parse_games(Cursor::new(input))
}

fn get_game<'a>(games: &'a [Game], number: &str) -> Result<&'a Game, Box<dyn Error>> {
    let index = number
        .parse::<usize>()?
        .checked_sub(1)
        .ok_or("el número de partida comienza en 1")?;
    games
        .get(index)
        .ok_or_else(|| "partida fuera de rango".into())
}

fn list_command(args: &[String]) -> Result<(), Box<dyn Error>> {
    if args.is_empty() {
        return Err("indica un archivo PGN o '-' para stdin".into());
    }
    let games = read_games(&args[0])?;
    let (format, filters) = format_and_filters(&args[1..])?;
    let query = filters.join(" ");
    let selected = games
        .iter()
        .enumerate()
        .filter(|(_, game)| query.is_empty() || game.matches(&query))
        .collect::<Vec<_>>();
    print_game_rows(&selected, format);
    Ok(())
}

fn format_and_filters(args: &[String]) -> Result<(&str, Vec<String>), Box<dyn Error>> {
    let mut format = "text";
    let mut filters = Vec::new();
    let mut index = 0;
    while index < args.len() {
        if args[index] == "--format" {
            format = args
                .get(index + 1)
                .ok_or("--format requiere text, csv o json")?;
            if !matches!(format, "text" | "csv" | "json") {
                return Err("formato no válido: usa text, csv o json".into());
            }
            index += 2;
        } else if args[index] == "--output" {
            if index + 1 >= args.len() {
                return Err("--output requiere un destino".into());
            }
            index += 2;
        } else {
            filters.push(args[index].clone());
            index += 1;
        }
    }
    Ok((format, filters))
}

fn print_game_rows(games: &[(usize, &Game)], format: &str) {
    match format {
        "json" => {
            println!("[");
            for (offset, (index, game)) in games.iter().enumerate() {
                let comma = if offset + 1 == games.len() { "" } else { "," };
                println!(
                    "  {{\"number\":{},\"white\":\"{}\",\"black\":\"{}\",\"result\":\"{}\",\"event\":\"{}\",\"date\":\"{}\"}}{comma}",
                    index + 1,
                    json_escape(game.tag("White")),
                    json_escape(game.tag("Black")),
                    json_escape(game.tag("Result")),
                    json_escape(game.tag("Event")),
                    json_escape(game.tag("Date")),
                );
            }
            println!("]");
        }
        "csv" => {
            println!("number,white,black,result,event,date");
            for (index, game) in games {
                println!(
                    "{},{},{},{},{},{}",
                    index + 1,
                    csv_escape(game.tag("White")),
                    csv_escape(game.tag("Black")),
                    csv_escape(game.tag("Result")),
                    csv_escape(game.tag("Event")),
                    csv_escape(game.tag("Date"))
                );
            }
        }
        _ => {
            for (index, game) in games {
                println!("{:>5}  {}", index + 1, game.title());
            }
        }
    }
}

fn validate_command(source: &str) -> Result<(), Box<dyn Error>> {
    let games = read_games(source)?;
    println!("PGN válido: {} partidas", games.len());
    Ok(())
}

fn convert_command(args: &[String]) -> Result<(), Box<dyn Error>> {
    let source = args
        .first()
        .ok_or("indica un archivo PGN o '-' para stdin")?;
    let games = read_games(source)?;
    let format = option_value(&args[1..], "--to")?.ok_or("--to requiere pgn, csv o json")?;
    let destination =
        option_value(&args[1..], "--output")?.ok_or("convert requiere --output archivo|-")?;
    let output = match format {
        "pgn" => games.iter().map(Game::pgn).collect::<Vec<_>>().join("\n"),
        "csv" => {
            let mut output = String::from("number,white,black,result,event,date,pgn\n");
            for (index, game) in games.iter().enumerate() {
                output.push_str(&format!(
                    "{},{},{},{},{},{},{}\n",
                    index + 1,
                    csv_escape(game.tag("White")),
                    csv_escape(game.tag("Black")),
                    csv_escape(game.tag("Result")),
                    csv_escape(game.tag("Event")),
                    csv_escape(game.tag("Date")),
                    csv_escape(&game.pgn()),
                ));
            }
            output
        }
        "json" => {
            let records = games
                .iter()
                .enumerate()
                .map(|(index, game)| {
                    format!(
                        "  {{\"number\":{},\"headers\":{{\"white\":\"{}\",\"black\":\"{}\",\"result\":\"{}\",\"event\":\"{}\",\"date\":\"{}\"}},\"pgn\":\"{}\"}}",
                        index + 1,
                        json_escape(game.tag("White")),
                        json_escape(game.tag("Black")),
                        json_escape(game.tag("Result")),
                        json_escape(game.tag("Event")),
                        json_escape(game.tag("Date")),
                        json_escape(&game.pgn()),
                    )
                })
                .collect::<Vec<_>>()
                .join(",\n");
            format!("[\n{records}\n]\n")
        }
        _ => return Err("--to admite pgn, csv o json".into()),
    };
    write_output(destination, output.as_bytes())
}

fn position_command(command: &str, args: &[String]) -> Result<(), Box<dyn Error>> {
    if args.is_empty() {
        return Err("indica un archivo PGN o '-' para stdin".into());
    }
    let games = read_games(&args[0])?;
    let position = parse_position(&games, &args[1..])?;
    match command {
        "find-position" => {
            let mut found = 0;
            for (index, game) in games.iter().enumerate() {
                let plies = game
                    .nodes
                    .iter()
                    .filter(|node| node.position == position)
                    .map(|node| node_depth(game, node))
                    .collect::<BTreeSet<_>>();
                if !plies.is_empty() {
                    found += 1;
                    let plies = plies
                        .iter()
                        .map(usize::to_string)
                        .collect::<Vec<_>>()
                        .join(",");
                    println!("{:>5}  {}  [ply: {plies}]", index + 1, game.title());
                }
            }
            eprintln!("{found} partidas alcanzan la posición");
        }
        "openings" => print_opening_stats(&games, &position),
        _ => unreachable!(),
    }
    Ok(())
}

fn parse_position(games: &[Game], args: &[String]) -> Result<Chess, Box<dyn Error>> {
    if let Some(index) = args.iter().position(|arg| arg == "--fen") {
        let fen = args
            .get(index + 1)
            .ok_or("--fen requiere un FEN entre comillas")?;
        return Fen::from_ascii(fen.as_bytes())?
            .into_position(CastlingMode::Standard)
            .map_err(Into::into);
    }
    let game_index = option_value(args, "--game")?
        .ok_or("indica --fen FEN o --game N --ply N")?
        .parse::<usize>()?
        .checked_sub(1)
        .ok_or("el número de partida comienza en 1")?;
    let ply = option_value(args, "--ply")?
        .unwrap_or("0")
        .parse::<usize>()?;
    games
        .get(game_index)
        .and_then(|game| game.positions.get(ply))
        .cloned()
        .ok_or_else(|| "partida o ply fuera de rango".into())
}

fn print_opening_stats(games: &[Game], position: &Chess) {
    #[derive(Default)]
    struct Row {
        games: usize,
        wins: usize,
        draws: usize,
        losses: usize,
    }
    let mut rows = BTreeMap::<String, Row>::new();
    for game in games {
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
                row.games += 1;
                match game.tag("Result") {
                    "1-0" => row.wins += 1,
                    "1/2-1/2" => row.draws += 1,
                    "0-1" => row.losses += 1,
                    _ => {}
                }
            }
        }
    }
    println!("Jugada  Partidas  Blancas  Tablas  Negras");
    for (san, row) in rows {
        let scored = row.wins + row.draws + row.losses;
        let percent = |value: usize| {
            (value * 100)
                .checked_div(scored)
                .map_or_else(|| "  —".into(), |n| format!("{n:>3}%"))
        };
        println!(
            "{san:<7} {:>8}  {:>7}  {:>6}  {:>6}",
            row.games,
            percent(row.wins),
            percent(row.draws),
            percent(row.losses)
        );
    }
}

fn analyze_command(args: &[String]) -> Result<(), Box<dyn Error>> {
    let source = args
        .first()
        .ok_or("indica un archivo PGN o '-' para stdin")?;
    let mut games = read_games(source)?;
    let defaults = crate::config::load()?;
    let engine = option_value(args, "--engine")?.unwrap_or(&defaults.engine_path);
    if engine.is_empty() {
        return Err("indica --engine UCI o configura el motor en la TUI".into());
    }
    let depth = parse_bounded(
        option_value(args, "--depth")?,
        defaults.engine_depth,
        1,
        64,
        "depth",
    )?;
    let threads = parse_bounded(
        option_value(args, "--threads")?,
        defaults.engine_threads,
        1,
        64,
        "threads",
    )?;
    let hash_mb = parse_bounded(
        option_value(args, "--hash")?,
        defaults.engine_hash_mb,
        16,
        4096,
        "hash",
    )?;
    let game_count = games.len();
    for (index, game) in games.iter_mut().enumerate() {
        eprintln!(
            "Analizando partida {}/{}: {}",
            index + 1,
            game_count,
            game.title()
        );
        let evaluations = full_analysis::analyze_sync_with_progress(
            engine,
            &game.positions,
            depth,
            threads,
            hash_mb,
            |completed, total| {
                eprintln!("  posición {completed}/{total}");
            },
        )
        .map_err(|error| format!("partida {}: {error}", index + 1))?;
        crate::apply_game_evaluations(game, evaluations);
    }
    let output = games.iter().map(Game::pgn).collect::<Vec<_>>().join("\n");
    write_output(
        option_value(args, "--output")?.unwrap_or("-"),
        output.as_bytes(),
    )
}

fn stats_command(args: &[String]) -> Result<(), Box<dyn Error>> {
    let source = args
        .first()
        .ok_or("indica un archivo PGN o '-' para stdin")?;
    let games = read_games(source)?;
    let group = option_value(&args[1..], "--by")?.unwrap_or("player");
    let mut rows = BTreeMap::<String, (usize, usize, usize, usize)>::new();
    for game in &games {
        let key = match group {
            "player" => continue,
            "opening" => format!("{} {}", game.tag("ECO"), game.tag("Opening")),
            "year" => game.tag("Date").split('.').next().unwrap_or("?").to_owned(),
            _ => return Err("--by admite player, opening o year".into()),
        };
        let row = rows.entry(key).or_default();
        row.0 += 1;
        match game.tag("Result") {
            "1-0" => row.1 += 1,
            "1/2-1/2" => row.2 += 1,
            "0-1" => row.3 += 1,
            _ => {}
        }
    }
    if group == "player" {
        for game in &games {
            for (name, result) in [
                (game.tag("White"), game.tag("Result")),
                (
                    game.tag("Black"),
                    match game.tag("Result") {
                        "1-0" => "0-1",
                        "0-1" => "1-0",
                        other => other,
                    },
                ),
            ] {
                let row = rows.entry(name.to_owned()).or_default();
                row.0 += 1;
                match result {
                    "1-0" => row.1 += 1,
                    "1/2-1/2" => row.2 += 1,
                    "0-1" => row.3 += 1,
                    _ => {}
                }
            }
        }
    }
    println!("Grupo\tPartidas\tVictorias\tTablas\tDerrotas");
    for (key, (played, wins, draws, losses)) in rows {
        println!("{key}\t{played}\t{wins}\t{draws}\t{losses}");
    }
    Ok(())
}

fn export_command(args: &[String]) -> Result<(), Box<dyn Error>> {
    let source = args
        .first()
        .ok_or("indica un archivo PGN o '-' para stdin")?;
    let games = read_games(source)?;
    let output_path =
        option_value(&args[1..], "--output")?.ok_or("export requiere --output archivo.pgn|-")?;
    let (_, filters) = format_and_filters(&args[1..])?;
    let query = filters.join(" ");
    let output = games
        .iter()
        .filter(|game| query.is_empty() || game.matches(&query))
        .map(Game::pgn)
        .collect::<Vec<_>>()
        .join("\n");
    write_output(output_path, output.as_bytes())
}

fn dedupe_command(args: &[String]) -> Result<(), Box<dyn Error>> {
    let source = args
        .first()
        .ok_or("indica un archivo PGN o '-' para stdin")?;
    let dry_run = args.iter().any(|arg| arg == "--dry-run");
    let output_path = option_value(&args[1..], "--output")?;
    if !dry_run && output_path.is_none() {
        return Err("dedupe requiere --output archivo|- o --dry-run".into());
    }
    let games = read_games(source)?;
    let mut seen = BTreeSet::new();
    let total = games.len();
    let mut kept = Vec::new();
    for game in games {
        let moves = game.moves.join(" ");
        let fingerprint = [
            game.tag("White"),
            game.tag("Black"),
            game.tag("Date"),
            game.tag("Event"),
            game.tag("Round"),
            &moves,
        ]
        .join("\0");
        if seen.insert(fingerprint) {
            kept.push(game);
        }
    }
    let removed = total.saturating_sub(kept.len());
    if dry_run {
        println!(
            "Vista previa: {} partidas únicas; {} duplicadas (no se modificó ningún archivo)",
            kept.len(),
            removed
        );
        return Ok(());
    }
    eprintln!(
        "Conservadas {} partidas; eliminadas {} duplicadas",
        kept.len(),
        removed
    );
    let output = kept.iter().map(Game::pgn).collect::<Vec<_>>().join("\n");
    write_output(output_path.unwrap(), output.as_bytes())
}

fn inspect_command(args: &[String]) -> Result<(), Box<dyn Error>> {
    let games = read_games(&args[0])?;
    let game = get_game(&games, &args[1])?;
    let ply = args[2].parse::<usize>()?;
    let position = game
        .positions
        .get(ply)
        .ok_or("ply fuera de rango; la posición inicial es ply 0")?;
    let fen = Fen::from_position(position, EnPassantMode::Legal);
    println!("{}\nply: {ply}\nFEN: {fen}", game.title());
    if ply > 0 {
        println!("Jugada: {}", game.moves[ply - 1]);
    }
    if let Some(node) = mainline_node(game, ply) {
        for comment in &node.comments {
            println!("Comentario: {comment}");
        }
        if !node.nags.is_empty() {
            println!(
                "NAG: {}",
                node.nags
                    .iter()
                    .map(u8::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            );
        }
    }
    Ok(())
}

fn mainline_node(game: &Game, ply: usize) -> Option<&crate::MoveNode> {
    let mut node = 0;
    for _ in 0..ply {
        node = *game.nodes.get(node)?.children.first()?;
    }
    game.nodes.get(node)
}

fn option_value<'a>(args: &'a [String], option: &str) -> Result<Option<&'a str>, Box<dyn Error>> {
    let Some(index) = args.iter().position(|arg| arg == option) else {
        return Ok(None);
    };
    args.get(index + 1)
        .map(|value| Some(value.as_str()))
        .ok_or_else(|| format!("{option} requiere un valor").into())
}

fn parse_bounded<T>(
    value: Option<&str>,
    default: T,
    minimum: T,
    maximum: T,
    label: &str,
) -> Result<T, Box<dyn Error>>
where
    T: std::str::FromStr + PartialOrd + Copy,
    T: std::fmt::Display,
    T::Err: Error + 'static,
{
    let value = value.map(str::parse).transpose()?.unwrap_or(default);
    if value < minimum || value > maximum {
        return Err(format!("{label} debe estar entre {minimum} y {maximum}").into());
    }
    Ok(value)
}

fn write_output(destination: &str, bytes: &[u8]) -> Result<(), Box<dyn Error>> {
    if destination == "-" {
        io::stdout().lock().write_all(bytes)?;
        return Ok(());
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

fn node_depth<'a>(game: &'a Game, mut node: &'a crate::MoveNode) -> usize {
    let mut depth = 0;
    while let Some(parent) = node.parent {
        depth += 1;
        node = &game.nodes[parent];
    }
    depth
}

fn csv_escape(value: &str) -> String {
    if value.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_owned()
    }
}

fn json_escape(value: &str) -> String {
    value
        .chars()
        .flat_map(|character| match character {
            '"' => "\\\"".chars().collect::<Vec<_>>(),
            '\\' => "\\\\".chars().collect(),
            '\n' => "\\n".chars().collect(),
            '\r' => "\\r".chars().collect(),
            '\t' => "\\t".chars().collect(),
            character if character.is_control() => {
                format!("\\u{:04x}", character as u32).chars().collect()
            }
            character => vec![character],
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_options_do_not_become_search_filters() {
        let args = vec![
            "white:Ada".into(),
            "--output".into(),
            "filtered.pgn".into(),
            "date:2020..2024".into(),
            "--format".into(),
            "json".into(),
        ];
        let (format, filters) = format_and_filters(&args).unwrap();
        assert_eq!(format, "json");
        assert_eq!(filters, ["white:Ada", "date:2020..2024"]);
    }

    #[test]
    fn json_and_csv_escape_control_characters_and_delimiters() {
        assert_eq!(json_escape("A\"B\\C\n"), "A\\\"B\\\\C\\n");
        assert_eq!(csv_escape("A,\"B\""), "\"A,\"\"B\"\"\"");
        assert_eq!(csv_escape("plain"), "plain");
    }

    #[test]
    fn cli_position_can_be_selected_by_game_and_ply() {
        let games = parse_games(Cursor::new("[Result \"*\"]\n\n1. e4 e5 *")).unwrap();
        let args = vec!["--game".into(), "1".into(), "--ply".into(), "2".into()];
        let target = parse_position(&games, &args).unwrap();
        assert_eq!(target, games[0].positions[2]);
    }
}
