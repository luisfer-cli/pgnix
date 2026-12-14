# PGNIX User Guide

PGNIX is a Rust application for browsing, searching, analyzing, and editing chess games stored as PGN. It has an interactive terminal user interface (TUI) and a command-line interface (CLI). It works on local files and does not upload your games.

- [Install and launch](#install-and-launch)
- [CLI reference](#cli-reference)
- [Search filters](#search-filters)
- [Interactive TUI](#interactive-tui)
- [UCI engine setup](#uci-engine-setup)
- [Configuration](#configuration)
- [PGN support and data safety](#pgn-support-and-data-safety)
- [Troubleshooting](#troubleshooting)

## Install and launch

Install Rust and Cargo, then build PGNIX from source:

```sh
git clone https://github.com/luisfer-cli/pgnix.git
cd pgnix
cargo build --release
```

Open a PGN database in the TUI:

```sh
./target/release/pgnix games.pgn
# Equivalent explicit form:
./target/release/pgnix tui games.pgn
```

Use the CLI help for a compact synopsis:

```sh
./target/release/pgnix --help
```

Commands accept a PGN file path or `-` for standard input. Output options that accept a destination use `-` for standard output. A file destination is created exclusively: PGNIX refuses to overwrite an existing file.

## CLI reference

### List and search

```sh
pgnix list games.pgn
pgnix search games.pgn 'white:Carlsen black:Anand date:2020..2024 result:1-0'
pgnix list games.pgn 'eco:C42 elo:2600+' --format json
pgnix list games.pgn 'white:Ada' --format csv
```

`list` and `search` share the same behavior. Each whitespace-separated filter is combined with **AND**. With no filters, all games are listed. Output formats:

- `text` (default): game number, players, and result.
- `csv`: `number,white,black,result,event,date`.
- `json`: an array of objects containing `number`, `white`, `black`, `result`, `event`, and `date`.

### Show and inspect

```sh
pgnix show games.pgn 12
pgnix inspect games.pgn 12 24
```

Game numbers are one-based and refer to the order in the input database. `show` prints the game title and main-line moves. `inspect` prints a position's FEN, the move leading to it (when applicable), comments, and NAG annotations. Ply `0` is the initial position; ply `1` is after the first half-move.

### Validate PGN

```sh
pgnix validate games.pgn
cat games.pgn | pgnix validate -
```

Reports whether the input can be parsed and the number of games read. Invalid input returns an error.

### Find games by position

Select a position by FEN or by a game number and ply:

```sh
pgnix find-position games.pgn --game 12 --ply 24
pgnix find-position games.pgn --fen 'rnbqkbnr/pppp1ppp/8/4p3/4P3/8/PPPP1PPP/RNBQKBNR w KQkq - 0 2'
```

The command lists games that reach the selected chess position. It recognizes matching positions reached through different move orders. `--ply` defaults to `0` when omitted with `--game`.

### Explore opening continuations

```sh
pgnix openings games.pgn --game 12 --ply 24
pgnix openings games.pgn --fen 'FEN'
```

Shows continuations from a position, the number of games containing each move, and the percentage of white wins, draws, and black wins among games with a decisive/drawn result. Unknown or unfinished results are not included in the percentage denominator.

### Analyze games with a UCI engine

```sh
pgnix analyze games.pgn \
  --engine /usr/bin/stockfish \
  --depth 18 --threads 2 --hash 256 \
  --output analyzed.pgn
```

The engine is run locally and is not included with PGNIX. Analysis covers the positions in each game's main line. Progress is written to stderr; the resulting PGN with `[%eval ...]` annotations is written to the selected destination (stdout by default).

Options:

| Option | Meaning | Range/default |
| --- | --- | --- |
| `--engine PATH` | UCI engine executable or executable name on `PATH` | Configured engine path; required if none is configured |
| `--depth N` | Search depth | 1–64; configured default is 18 |
| `--threads N` | Engine threads | 1–64; configured default is 1 |
| `--hash MB` | Engine hash table size | 16–4096 MB; configured default is 64 |
| `--output FILE|-` | Output PGN path or stdout | `-` |

### Statistics

```sh
pgnix stats games.pgn
pgnix stats games.pgn --by player
pgnix stats games.pgn --by opening
pgnix stats games.pgn --by year
```

Groups games by player (default), ECO/opening, or year. The table reports played games, wins, draws, and losses. Games with unknown or unfinished results count as played but not as wins, draws, or losses.

### Export filtered games

```sh
pgnix export games.pgn 'event:Candidates date:2020..2024' --output selected.pgn
cat games.pgn | pgnix export - 'white:Carlsen' --output -
```

Exports matching games as PGN. Filters use the same syntax as `list` and `search`. `--output` is required; use `-` for stdout.

### Convert a database

```sh
pgnix convert games.pgn --to pgn --output normalized.pgn
pgnix convert games.pgn --to csv --output games.csv
pgnix convert games.pgn --to json --output games.json
```

`--to` accepts `pgn`, `csv`, or `json`. CSV and JSON include the game number and common headers; they also include the serialized PGN for each game. `--output` is required and accepts a path or `-`.

### Deduplicate

```sh
pgnix dedupe games.pgn --dry-run
pgnix dedupe games.pgn --output unique-games.pgn
```

The first occurrence is retained. Games are considered duplicates when their White, Black, Date, Event, Round, and main-line move sequence match. `--dry-run` prints counts without writing output; otherwise `--output` is required.

## Search filters

Filters are case-insensitive substring matches unless noted. Separate terms with spaces; all terms must match.

| Filter | Matches |
| --- | --- |
| `white:NAME` / `black:NAME` | White or Black player |
| `event:TEXT`, `site:TEXT`, `round:TEXT` | Event, site, or round headers |
| `date:YYYY..YYYY` | Inclusive date range; either bound may be empty |
| `result:1-0` | Result header |
| `eco:C42`, `opening:TEXT` | ECO or opening header |
| `elo:2600+` | Either player's Elo at least the threshold |
| `whiteelo:2600+`, `blackelo:2600+` | A particular player's Elo at least the threshold |
| `TEXT` | Substring search across all PGN header values |

Examples:

```sh
pgnix search games.pgn 'white:Carlsen date:2020..2024'
pgnix search games.pgn 'eco:C42 elo:2600+ result:1-0'
pgnix search games.pgn 'opening:Sicilian blackelo:2500+'
```

Common aliases are accepted: `blancas`, `negras`, `evento`, `lugar`, `fecha`, `resultado`, `ronda`, and `apertura`; `elo_blancas` and `elo_negras` can be used for player-specific Elo.

## Interactive TUI

### Game list

| Key | Action |
| --- | --- |
| `↑` / `↓`, `j` / `k` | Select a game |
| `Enter` | Open selected game |
| `a` | Add a game |
| `e` | Edit PGN headers |
| `d` | Delete selected game (confirmation required) |
| `o` | Cycle list sort order |
| `Space` | Mark/unmark a game for export |
| `[` / `]` | Scroll PGN details |
| `PageUp` / `PageDown` | Move through the list quickly |
| `/` | Search/filter games by PGN headers |
| `p` | Find games reaching the current position |
| `b` | Explore opening moves from the current position |
| `A` | Analyze the selected game's main line |
| `x` | Jump between detected inaccuracies/errors after analysis |
| `M` | Open the engine preferences form |
| `u` / `U` | Undo / redo |
| `s` | Save |
| `?` | Show key help |

In the header editor, use `Tab` or arrow keys to move between fields, `Enter` to confirm, and `Esc` to cancel. `:export PATH.pgn` writes marked games, or the selected game if none are marked, to a new file. `:motor configurar` opens engine setup. `:posicion borrar` clears a position filter.

### Game board and move tree

| Key | Action |
| --- | --- |
| `←` / `→`, `h` / `l` | Previous / next move |
| `[` / `]` | Switch between the current move and alternative variations |
| `g` / `G` | Go to initial / final position |
| `r` | Rotate the board |
| `i` | Enter INSERT mode |
| `c` | Add a comment |
| `C` | Edit the most recent comment |
| `n` / `N` | Jump between commented/annotated positions |
| `Esc` | Return to the game list |
| `q` | Quit |

In INSERT mode:

- Type a SAN move (`e4`, `Nf3`, `O-O`) and press `Enter` to add/select a continuation.
- With an empty input, arrows navigate moves and variations.
- `/comentario TEXT` adds a comment; `/cabecera NAME=VALUE` changes a PGN header.
- `/nag !`, `/nag ?`, `/nag !!`, `/nag ??`, `/nag !?`, and `/nag ?!` add standard move annotations.
- `/borrar-comentario` removes the current comment.
- `/editar SAN` changes a selected move only when it has no continuations.
- `/borrar!` deletes the selected move and all of its continuations; confirm with `Enter`.
- `Esc` returns to NORMAL mode. Save changes using `:w`.

The editor validates new moves against the current position. `:w` saves, `:wq` saves and quits, `:q` quits only if there are no unsaved changes, and `:q!` discards the current draft.

### Engine preview in the TUI

After analysis, select candidate lines with `1`–`8`; use `v` to browse a candidate without changing the game, `Enter` to add the line to the move tree, or `Esc` to leave the preview. The engine panel evaluates positions from White's perspective; `#` denotes mate. `A` analyzes the selected game's main line and adds evaluations to the in-memory PGN; save with `:w`. `Esc` cancels a running analysis.

`x` traverses inaccuracies, mistakes, and blunders using approximate evaluation-loss thresholds of 0.5, 1, and 2 pawns. These are study aids, not chess judgments.

## UCI engine setup

Install a UCI-compatible engine separately, then configure its executable path or command name (if available on `PATH`) in the TUI. PGNIX does not download, bundle, or verify third-party engine binaries; only run software you trust.

The engine setup form (`M`) and `:motor` commands support:

- Executable path (`:motor ruta PATH`)
- Search depth (`:motor profundidad N`, 1–64)
- Enable/disable live analysis (`:motor on`, `:motor off`)
- Threads (`:motor hilos N`, 1–64)
- Hash memory in MB (`:motor memoria N`, 16–4096)
- Number of candidate lines (`:motor variantes N`, 1–8)

Live analysis is disabled by default. Settings persist in `config.conf`. The standalone `analyze` CLI command uses the same configured depth, threads, hash size, and engine path as defaults; explicit flags override these values.

## Configuration

### Engine preferences

Location:

- `$XDG_CONFIG_HOME/pgnix/config.conf` when `XDG_CONFIG_HOME` is an absolute path.
- Otherwise, `~/.config/pgnix/config.conf`.

Example:

```ini
engine_path=stockfish
engine_depth=18
engine_enabled=false
engine_threads=1
engine_hash_mb=64
engine_multipv=3
```

Ranges: depth 1–64, threads 1–64, hash 16–4096 MB, MultiPV 1–8. The application reports invalid known values at startup. Unknown settings and comments are preserved when preferences are saved.

### Terminal colors

Create `colors.conf` in the same `pgnix` configuration directory. If `XDG_CONFIG_HOME` is set, use `$XDG_CONFIG_HOME/pgnix/colors.conf`. For compatibility, PGNIX reads an older `chessdb/colors.conf` when the new file does not exist.

```ini
foreground = default
background = default
border = default
title = default
status = default
selection_foreground = default
selection_background = default

light_square = 6
dark_square = 4
white_piece = 15
black_piece = 0

annotation_green = 2
annotation_red = 1
annotation_yellow = 3
annotation_blue = 4
```

Color values are ANSI indices `0`–`255`, RGB hex such as `#81a1c1` (requires truecolor), `default`, or `transparent`. Omitted keys keep their defaults. A Nord palette example is [`themes/nord.conf`](../themes/nord.conf). The board uses ASCII piece letters and needs a terminal interior of approximately 40 × 24 cells to show at full size; narrow layouts are rearranged.

PGN board annotations are supported: `[%cal Ge2e4]` draws an arrow and `[%csl Ra1,Yb2]` marks squares. Colors `G`, `R`, `Y`, and `B` correspond to green, red, yellow, and blue. `[%eval]`, `[%clk]`, and `[%emt]` are preserved and shown as comments.

## PGN support and data safety

- Reads multi-game PGN files, main lines, variations, comments, NAGs, and standard FEN starting positions.
- Search operates on PGN headers; position search compares chess positions reached in the game tree.
- Edits are held in memory until saved. The TUI save operation is atomic and refuses external modifications or symbolic-link targets.
- CLI file outputs are created without overwriting an existing path. Use stdout (`-`) when composing a pipeline.
- Analysis output contains evaluations along the main line; the input file is not modified unless you explicitly choose it as an output (which is refused if it already exists).

## Troubleshooting

**The TUI does not fit:** enlarge the terminal. A complete board requires about 40 × 24 interior cells; the rest of the panels need additional space.

**An engine cannot start:** verify the executable path, execute permission, and that the program implements the UCI protocol. Test it independently and ensure it is trusted.

**A command refuses to write:** the target file already exists. Choose a new destination or pipe to `--output -`.

**A game number or ply is out of range:** game numbers start at 1, while ply starts at 0 for the initial position.

**A configuration error appears:** check spelling and allowed numeric ranges. `XDG_CONFIG_HOME` must be an absolute path to be used.

## Development checks

```sh
cargo fmt -- --check
cargo test
cargo clippy --all-targets --all-features -- -D warnings
```
