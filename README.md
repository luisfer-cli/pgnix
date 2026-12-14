# PGNIX

**A local-first PGN chess database explorer for the terminal.** Browse games in an interactive TUI, search and transform collections from the CLI, explore positions and openings, and annotate games with a locally installed UCI engine.

[Website](https://luisfer-cli.github.io/pgnix/) · [User guide](docs/USER_GUIDE.md) · [Issues](https://github.com/luisfer-cli/pgnix/issues)

```text
Rust · TUI + CLI · PGN · UCI engines · CSV/JSON
```

## Features

- Interactive terminal interface for game lists, boards, move trees, comments, variations, and PGN annotations.
- Search PGN headers with combined, case-insensitive filters, including date ranges and Elo thresholds.
- Find games that reach a position, including transpositions; inspect FEN and explore opening continuations.
- Analyze complete games with an installed UCI chess engine and write evaluations to PGN.
- Validate, export, convert, summarize, and deduplicate PGN databases.
- Read PGN from standard input and write command output to standard output for shell pipelines.
- Keep databases and engine analysis local. PGNIX does not bundle or download a chess engine.

## Requirements

- Rust and Cargo (edition 2024 toolchain).
- A terminal with keyboard input and ANSI color support for the TUI.
- Optional: a UCI-compatible engine such as Stockfish for analysis.

## Build and run

```sh
git clone https://github.com/luisfer-cli/pgnix.git
cd pgnix
cargo build --release

# Open a PGN database in the TUI
./target/release/pgnix games.pgn

# Or run a CLI command
./target/release/pgnix --help
```

`pgnix <file.pgn>` opens the TUI. `pgnix tui <file.pgn>` is an explicit equivalent.

## CLI quick reference

```sh
pgnix list games.pgn
pgnix search games.pgn 'white:Carlsen date:2020..2024 elo:2600+'
pgnix show games.pgn 12
pgnix inspect games.pgn 12 24
pgnix find-position games.pgn --game 12 --ply 24
pgnix openings games.pgn --fen 'FEN'
pgnix analyze games.pgn --engine stockfish --depth 18 --output analyzed.pgn
pgnix stats games.pgn --by player
pgnix validate games.pgn
pgnix export games.pgn 'eco:C42' --output sicilian.pgn
pgnix convert games.pgn --to json --output games.json
pgnix dedupe games.pgn --dry-run
```

Use `-` as an input file to read PGN from stdin. Commands with `--output` accept `-` for stdout. File outputs are created without replacing an existing file.

Run `pgnix --help` for the command synopsis. See the [complete user guide](docs/USER_GUIDE.md) for command options, filter syntax, TUI key bindings, engine setup, configuration, and examples.

## Configuration

Engine preferences are stored in `~/.config/pgnix/config.conf`, or `$XDG_CONFIG_HOME/pgnix/config.conf` when `XDG_CONFIG_HOME` is an absolute path. TUI colors can be customized in `colors.conf`; a Nord palette example is in [`themes/nord.conf`](themes/nord.conf). Full settings and examples are documented in the [user guide](docs/USER_GUIDE.md#configuration).

## Development

```sh
cargo fmt -- --check
cargo test
cargo clippy --all-targets --all-features -- -D warnings
```

## License

See the repository and bundled asset license files for applicable licensing terms.
