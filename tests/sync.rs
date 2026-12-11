//! Whole sync runs against a copy of the document store.
mod common;

use common::{fixtures, *};
use std::fs;

#[test]
fn question_goes_out_and_the_answer_comes_back() {
    let world = World::new();
    world.ask("release-date.pdf");

    let out = world.ok(&["sync"]);
    assert!(out.contains("create folder agents"));
    assert!(out.contains("create folder done"));
    assert!(out.contains("send release-date.pdf"));
    let (agents, _) = world.find("agents").unwrap();
    assert_eq!(world.find("done").unwrap().1["parent"], agents.as_str());
    let (id, meta) = world.find("release-date").unwrap();
    assert_eq!(meta["parent"], agents.as_str());
    assert_eq!(world.state()["sent"]["release-date.pdf"], id.as_str());
    assert_eq!(world.state()["restart_pending"], false);
    assert_eq!(world.run(&["answer", "release-date.pdf"]).status.code(), Some(2));

    // Writing alone does not deliver; moving to `done` does.
    world.write_on("release-date", &fixtures::rm_with_ink());
    world.ok(&["sync"]);
    assert_eq!(world.run(&["answer", "release-date.pdf"]).status.code(), Some(2));

    world.move_to_done(&id);
    assert!(world.ok(&["sync"]).contains("notes: release-date"));
    let notes = world.notes(&id);
    assert!(notes.join("page-001.png").exists());
    assert_eq!(world.ok(&["answer", "release-date.pdf"]).trim(), notes.to_str().unwrap());
}

#[test]
fn repeated_syncs_change_nothing() {
    let world = World::new();
    world.ask("q.pdf");
    world.ok(&["sync"]);
    world.answer_on_tablet("q");
    world.ok(&["sync"]);
    let items = world.library().len();
    assert_eq!(world.ok(&["sync"]), "");
    assert_eq!(world.library().len(), items);
}

#[test]
fn dry_run_lists_what_is_pending_without_doing_it() {
    let world = World::new();
    world.ask("q.pdf");
    let out = world.ok(&["sync", "--dry-run"]);
    assert!(out.contains("folder agents/done is not on the tablet yet"));
    assert!(out.contains("create folder agents"));
    assert!(out.contains("send q.pdf"));
    assert_eq!(world.library().len(), 1);
    assert!(!world.path("sync/.state.json").exists() || world.state()["sent"] == serde_json::json!({}));
}

#[test]
fn nested_folder_must_already_exist() {
    let world = World::new();
    fs::write(world.path("config.yaml"), "folder: work/agents\ndir: sync\nlocal_root: store\nquiet_minutes: 0").unwrap();
    let out = world.run(&["sync"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("create `work/agents` on the tablet first"));

    let work = world.put("CollectionType", "work", "");
    let agents = world.put("CollectionType", "agents", &work);
    world.ask("q.pdf");
    world.ok(&["sync"]);
    assert_eq!(world.find("q").unwrap().1["parent"], agents.as_str());
    assert_eq!(world.find("done").unwrap().1["parent"], agents.as_str());
}

#[test]
fn custom_done_folder() {
    let world = World::new();
    world.configure("local_root: store\nquiet_minutes: 0\ndone_folder: answered\n");
    world.ok(&["sync"]);
    assert!(world.find("answered").is_some());
    assert!(world.find("done").is_none());
}

#[test]
fn uploads_wait_while_ink_is_recent_but_answers_still_arrive() {
    let world = World::new();
    world.ask("first.pdf");
    world.ok(&["sync"]);
    let id = world.answer_on_tablet("first");
    world.configure("local_root: store\nquiet_minutes: 5\n");
    world.ask("second.pdf");

    let dry = world.ok(&["sync", "--dry-run"]);
    assert!(dry.contains("a real run would hold uploads"));
    assert!(dry.contains("send second.pdf"));

    let out = world.ok(&["sync"]);
    assert!(out.contains("tablet in use: holding uploads"));
    assert!(world.notes(&id).join("manifest.json").exists());
    assert!(world.find("second").is_none());

    world.configure("local_root: store\nquiet_minutes: 0\n");
    world.ok(&["sync"]);
    assert!(world.find("second").is_some());
}

#[test]
fn hook_receives_the_notes_directory_and_configured_environment() {
    let world = World::new();
    world.script("hook.sh", r#"printf '%s' "$GREETING from $1" > "$1/answer.md""#);
    world.configure("local_root: store\nquiet_minutes: 0\non_notes: ./hook.sh\nenv:\n  GREETING: hello\n");
    world.ask("q.pdf");
    world.ok(&["sync"]);
    let id = world.answer_on_tablet("q");
    world.ok(&["sync"]);
    let notes = world.notes(&id);
    assert_eq!(read(&notes.join("answer.md")), format!("hello from {}", notes.display()));
    assert!(world.ok(&["answer", "q.pdf"]).contains("hello from"));
}

#[test]
fn failed_hook_runs_again_until_it_succeeds() {
    let world = World::new();
    let log = world.path("hook.log");
    let ready = world.path("ready");
    world.script(
        "hook.sh",
        &format!("echo run >> '{}'\n[ -e '{}' ] || exit 1\necho ok > \"$1/answer.md\"", log.display(), ready.display()),
    );
    world.configure("local_root: store\nquiet_minutes: 0\non_notes: ./hook.sh\n");
    world.ask("q.pdf");
    world.ok(&["sync"]);
    world.answer_on_tablet("q");

    for _ in 0..2 {
        let out = world.run(&["sync"]);
        assert!(out.status.success());
        assert!(stderr(&out).contains("on_notes failed, will retry"));
        assert_eq!(world.run(&["answer", "q.pdf"]).status.code(), Some(2));
    }
    fs::write(&ready, "").unwrap();
    world.ok(&["sync"]);
    world.ok(&["sync"]);
    assert_eq!(read(&log).lines().count(), 3);
    world.ok(&["answer", "q.pdf"]);
}

#[test]
fn missing_hook_is_retried_rather_than_fatal() {
    let world = World::new();
    world.configure("local_root: store\nquiet_minutes: 0\non_notes: ./nope.sh\n");
    world.ask("q.pdf");
    world.ok(&["sync"]);
    let id = world.answer_on_tablet("q");
    let out = world.run(&["sync"]);
    assert!(out.status.success());
    assert!(stderr(&out).contains("on_notes failed"));
    assert!(world.state()["done"].get(&id).is_none());
}

#[test]
fn edited_answer_is_delivered_again() {
    let world = World::new();
    world.ask("q.pdf");
    world.ok(&["sync"]);
    let id = world.answer_on_tablet("q");
    world.ok(&["sync"]);
    let first = world.state()["done"][&id].clone();

    let more = fixtures::rm_file(&[fixtures::line(2, 15, 0, &[(0.0, 0.0, 2.0), (50.0, 90.0, 2.0)])]);
    world.write_on("q", &more);
    assert!(world.ok(&["sync"]).contains("notes: q"));
    assert_ne!(world.state()["done"][&id], first);
}

#[test]
fn a_broken_document_does_not_block_uploads() {
    let world = World::new();
    world.ask("bad.pdf");
    world.ok(&["sync"]);
    let id = world.write_on("bad", b"not ink");
    world.move_to_done(&id);
    world.ask("next.pdf");
    let out = world.run(&["sync"]);
    assert!(out.status.success());
    assert!(stderr(&out).contains("bad page 1"));
    assert!(world.find("next").is_some());
}

#[test]
fn corrupt_state_stops_the_sync_instead_of_resending_everything() {
    let world = World::new();
    world.ask("q.pdf");
    fs::write(world.path("sync/.state.json"), "{ not json").unwrap();
    assert!(!world.run(&["sync"]).status.success());
    assert_eq!(world.library().len(), 1);
}

#[test]
fn watch_picks_up_new_questions() {
    let world = World::new();
    world.configure("local_root: store\nquiet_minutes: 0\ninterval_seconds: 1\n");
    let _watcher = world.watch();
    eventually("folders", || world.find("done").is_some());
    world.ask("later.pdf");
    eventually("upload", || world.find("later").is_some());
}

#[test]
fn watch_survives_a_failing_sync() {
    let world = World::new();
    world.configure("local_root: missing\nquiet_minutes: 0\ninterval_seconds: 1\n");
    let mut watcher = world.watch();
    std::thread::sleep(std::time::Duration::from_millis(1500));
    assert!(watcher.is_running());

    fs::rename(world.store(), world.path("missing")).unwrap();
    eventually("recovery", || world.path("sync/.state.json").exists());
    assert!(watcher.is_running());
}

#[test]
fn first_sync_to_an_empty_store() {
    let world = World::new();
    for (id, _) in world.library() {
        fs::remove_file(world.store().join(format!("{id}.metadata"))).unwrap();
    }
    world.ask("q.pdf");
    world.ok(&["sync"]);
    assert!(world.find("done").is_some());
    assert!(world.find("q").is_some());
}
