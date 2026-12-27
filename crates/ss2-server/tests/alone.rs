//! The real program without the game beside it.

use std::process::Command;

#[test]
fn a_server_without_the_game_beside_it_says_what_is_missing() {
    let folder = tempfile::tempdir().unwrap();
    let alone = folder
        .path()
        .join(format!("ss2-server{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(env!("CARGO_BIN_EXE_ss2-server"), &alone).unwrap();
    let out = Command::new(&alone).args(["--host", "1"]).output().unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{said}");
    assert!(
        said.contains("ss2-app") && said.contains("one folder"),
        "{said}"
    );
}
