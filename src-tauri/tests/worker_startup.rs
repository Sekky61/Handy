use std::process::Command;

#[test]
fn worker_starts_before_cli_parsing_and_exits_on_eof() {
    // A closed input pipe simulates the parent exiting before its first request.
    let output = Command::new(env!("CARGO_BIN_EXE_handy"))
        .args(["--transcribe-worker", "--cpu-only"])
        .output()
        .expect("launch the Handy worker");
    assert!(
        output.status.success(),
        "worker exited with {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
}
