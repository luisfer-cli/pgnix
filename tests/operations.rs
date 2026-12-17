use std::{
    fs,
    path::PathBuf,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

fn temp_dir() -> PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!("pgnix-operations-{nonce}"));
    fs::create_dir(&path).unwrap();
    path
}

fn write_pgn(path: &PathBuf, white: &str) {
    fs::write(
        path,
        format!("[White \"{white}\"]\n[Result \"*\"]\n\n1. e4 *\n"),
    )
    .unwrap();
}

#[test]
fn merge_reports_duplicates_in_dry_run() {
    let directory = temp_dir();
    let first = directory.join("first.pgn");
    let second = directory.join("second.pgn");
    write_pgn(&first, "Ada");
    write_pgn(&second, "Ada");

    let output = Command::new(env!("CARGO_BIN_EXE_pgnix"))
        .args([
            "merge",
            directory.join("merged.pgn").to_str().unwrap(),
            first.to_str().unwrap(),
            second.to_str().unwrap(),
            "--duplicates",
            "skip",
            "--dry-run",
        ])
        .output()
        .unwrap();

    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("duplicadas: 1"));
    assert!(!directory.join("merged.pgn").exists());
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn split_creates_grouped_databases() {
    let directory = temp_dir();
    let source = directory.join("games.pgn");
    let output_directory = directory.join("split");
    write_pgn(&source, "Ada");

    let output = Command::new(env!("CARGO_BIN_EXE_pgnix"))
        .args([
            "split",
            source.to_str().unwrap(),
            "--output",
            output_directory.to_str().unwrap(),
            "--by",
            "player",
        ])
        .output()
        .unwrap();

    assert!(output.status.success());
    assert!(output_directory.join("Ada.pgn").exists());
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn remove_file_requires_explicit_confirmation() {
    let directory = temp_dir();
    let source = directory.join("delete-me.pgn");
    write_pgn(&source, "Ada");

    let output = Command::new(env!("CARGO_BIN_EXE_pgnix"))
        .args(["remove-file", source.to_str().unwrap()])
        .output()
        .unwrap();

    assert!(!output.status.success());
    assert!(source.exists());
    fs::remove_dir_all(directory).unwrap();
}
