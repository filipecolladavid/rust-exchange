//! Runs the real binary: `rust-exchange <log_dir> [SYMBOL...]`, commands on stdin

use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

struct Run {
    success: bool,
    stdout: String,
    stderr: String,
}

fn run(dir: &Path, symbols: &[&str], stdin: &str) -> Run {
    let mut child = Command::new(env!("CARGO_BIN_EXE_rust-exchange"))
        .arg(dir)
        .args(symbols)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();

    Run {
        success: out.status.success(),
        stdout: String::from_utf8(out.stdout).unwrap(),
        stderr: String::from_utf8(out.stderr).unwrap(),
    }
}

#[test]
fn listed_symbols_are_registered_on_a_fresh_start() {
    let dir = tempfile::tempdir().unwrap();

    let out = run(dir.path(), &["AAPL", "GOOG"], "");

    assert!(out.success);
    assert!(out.stdout.contains("fresh start"));
    assert!(out.stdout.contains("registered: AAPL"));
    assert!(out.stdout.contains("registered: GOOG"));
    assert!(dir.path().join("AAPL.log").exists());
    assert!(dir.path().join("GOOG.log").exists());
}

#[test]
fn a_symbol_that_was_not_listed_is_unknown() {
    let dir = tempfile::tempdir().unwrap();

    let out = run(dir.path(), &["AAPL"], "UNKN buy 1500 10 alice\n");

    assert!(out.success);
    assert!(out.stdout.contains("error: UnknownSymbol UNKN"));
    assert!(!dir.path().join("UNKN.log").exists());
}

#[test]
fn a_restart_recovers_listed_symbols_and_registers_only_the_new_ones() {
    let dir = tempfile::tempdir().unwrap();
    run(dir.path(), &["AAPL"], "AAPL buy 1500 10 alice\n");

    let out = run(
        dir.path(),
        &["AAPL", "GOOG"],
        "AAPL sell 1500 10 bob\nGOOG buy 100 1 carol\n",
    );

    assert!(out.success);
    assert!(out.stdout.contains("recovered: AAPL"));
    assert!(out.stdout.contains("registered: GOOG"));
    assert!(!out.stdout.contains("registered: AAPL"));
    // AAPL continued where the first run stopped, GOOG started from 1
    assert!(out.stdout.contains("AAPL #2 Accepted"));
    assert!(out.stdout.contains("AAPL #3 Trade"));
    assert!(out.stdout.contains("GOOG #1 Accepted"));
}

#[test]
fn a_symbol_left_out_of_the_arguments_is_still_recovered() {
    let dir = tempfile::tempdir().unwrap();
    run(dir.path(), &["AAPL", "GOOG"], "");

    let out = run(dir.path(), &[], "GOOG buy 100 1 carol\n");

    assert!(out.stdout.contains("recovered: AAPL, GOOG"));
    assert!(out.stdout.contains("GOOG #1 Accepted"));
}

#[test]
fn an_invalid_symbol_argument_stops_the_boot() {
    let dir = tempfile::tempdir().unwrap();

    let out = run(dir.path(), &["AAPL", "../evil"], "");

    assert!(!out.success);
    assert!(out.stderr.contains("cannot register ../evil"));
    assert!(!dir.path().join("../evil.log").exists());
}
