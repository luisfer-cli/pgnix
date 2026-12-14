use super::*;
use crate::game::GameVisitor;
use pgn_reader::Reader;
use ratatui::{buffer::Buffer, widgets::Widget};
use shakmaty::{Chess, Color, Role, Square};
use std::env;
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
        flipped: false,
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
fn hides_visual_annotation_directives_but_keeps_comment_text() {
    assert_eq!(visible_comment("[%cal Ge2e4]"), None);
    assert_eq!(
        visible_comment("Buena jugada [%cal Ge2e4]"),
        Some("Buena jugada".into())
    );
    assert_eq!(visible_comment("[%csl Ra1] [%cal Gc1c2]"), None);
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
        flipped: false,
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
        flipped: false,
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
