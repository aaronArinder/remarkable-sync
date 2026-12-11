//! Argument handling, config discovery, `ask` and `answer`.
mod common;

use common::*;
use std::fs;

#[test]
fn help_prints_usage_and_the_agent_guide_without_a_config() {
    let world = World::new();
    let cases: [&[&str]; 6] = [&[], &["help"], &["--help"], &["-h"], &["ask", "--help"], &["sync", "-h"]];
    for args in cases {
        let out = world.bare_command().args(args).output().unwrap();
        assert!(out.status.success(), "{args:?}");
        assert!(stdout(&out).starts_with("usage: remarkable-sync"), "{args:?}");
        assert!(stdout(&out).contains("# Asking a person through their reMarkable"), "{args:?}");
    }
}

#[test]
fn unknown_commands_fail_with_usage() {
    let world = World::new();
    let cases: [&[&str]; 5] = [&["frobnicate"], &["ask"], &["answer"], &["sync", "--wat"], &["ask", "a", "b"]];
    for args in cases {
        let out = world.run(args);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert!(stderr(&out).contains("unrecognised command"), "{args:?}");
    }
}

#[test]
fn config_flag_needs_a_value() {
    let out = World::new().bare_command().arg("--config").output().unwrap();
    assert!(!out.status.success());
    assert!(stderr(&out).contains("--config needs a path"));
}

#[test]
fn config_is_found_by_flag_then_environment_then_home() {
    let world = World::new();
    let write = |relative: &str, dir: &str| {
        let path = world.path(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, format!("folder: agents\ndir: {}", world.path(dir).display())).unwrap();
    };
    write("home/.config/remarkable-sync/config.yaml", "from-home");
    write("env.yaml", "from-env");
    write("flag.yaml", "from-flag");
    fs::write(world.path("q.pdf"), "%PDF").unwrap();
    let queued = |dir: &str| world.path(dir).join("outbox/q.pdf").exists();

    assert!(world.bare_command().args(["ask", "q.pdf"]).status().unwrap().success());
    assert!(queued("from-home"));

    let env = world.path("env.yaml");
    let mut command = world.bare_command();
    command.env("REMARKABLE_SYNC_CONFIG", &env).args(["ask", "q.pdf"]);
    assert!(command.status().unwrap().success());
    assert!(queued("from-env"));

    let mut command = world.bare_command();
    command.env("REMARKABLE_SYNC_CONFIG", &env).args(["--config", "flag.yaml", "ask", "q.pdf"]);
    assert!(command.status().unwrap().success());
    assert!(queued("from-flag"));
}

#[test]
fn tilde_in_the_config_means_home() {
    let world = World::new();
    fs::write(world.path("config.yaml"), "folder: agents\ndir: ~/questions").unwrap();
    world.ask("q.pdf");
    assert!(world.path("home/questions/outbox/q.pdf").exists());
}

#[test]
fn bad_config_is_reported() {
    let world = World::new();
    world.configure("hostt: typo\n");
    let out = world.run(&["sync"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("hostt"), "{}", stderr(&out));
}

#[test]
fn ask_queues_and_refuses_reuse() {
    let world = World::new();
    world.ask("q.pdf");
    assert!(world.path("sync/outbox/q.pdf").exists());
    let out = world.run(&["ask", "q.pdf"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("a name can only be used once"));
}

#[test]
fn answer_exits_2_while_unanswered_and_1_if_never_asked() {
    let world = World::new();
    let never = world.run(&["answer", "q.pdf"]);
    assert_eq!(never.status.code(), Some(1));
    assert!(stderr(&never).contains("nothing called q.pdf was asked"));

    world.ask("q.pdf");
    let pending = world.run(&["answer", "q.pdf"]);
    assert_eq!(pending.status.code(), Some(2));
    assert!(stderr(&pending).contains("no answer yet"));
    assert!(stdout(&pending).is_empty());
}

#[test]
fn answer_prints_the_directory_then_the_transcription() {
    let world = World::new();
    world.ask("q.pdf");
    let notes = world.path("sync/notes/some-id");
    fs::create_dir_all(&notes).unwrap();
    fs::write(notes.join("manifest.json"), r#"{"source": "q.pdf"}"#).unwrap();
    let directory = format!("{}\n", notes.display());
    assert_eq!(world.ok(&["answer", "q.pdf"]), directory);

    fs::write(notes.join("answer.md"), "ship it").unwrap();
    assert_eq!(world.ok(&["answer", "q.pdf"]), format!("{directory}\nship it\n"));
    assert_eq!(world.ok(&["answer", "q.pdf", "--wait"]), format!("{directory}\nship it\n"));
}
