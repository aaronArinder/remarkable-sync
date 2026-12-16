//! `watch`, `status` and `replace`.
mod common;

use common::*;
use std::fs;

/// A second config on the same fake tablet, plus a watch directory linking both.
fn two_projects(world: &World) -> std::path::PathBuf {
    world.configure("local_root: store\nquiet_minutes: 0\nrestart_gap_minutes: 0\ninterval_seconds: 1\n");
    fs::write(world.path("second.yaml"),
        "folder: other\ndir: sync2\nlocal_root: store\nquiet_minutes: 0\nrestart_gap_minutes: 0\ninterval_seconds: 1\n").unwrap();
    let dir = world.path("watch.d");
    fs::create_dir(&dir).unwrap();
    std::os::unix::fs::symlink(world.path("config.yaml"), dir.join("a.yaml")).unwrap();
    std::os::unix::fs::symlink(world.path("second.yaml"), dir.join("b.yaml")).unwrap();
    dir
}

fn watch(world: &World) -> std::process::Child {
    world.bare_command().args(["watch", "watch.d"]).spawn().unwrap()
}

#[test]
fn one_watcher_serves_every_config_and_survives_a_broken_one() {
    let world = World::new();
    let dir = two_projects(&world);
    fs::write(dir.join("broken.yaml"), "hostt: typo\n").unwrap();
    world.ask("first.pdf");
    fs::write(world.path("second.pdf"), "%PDF-1.4").unwrap();
    assert!(world.bare_command().args(["--config", "second.yaml", "ask", "second.pdf"]).status().unwrap().success());

    let mut child = watch(&world);
    eventually("both documents", || world.find("first").is_some() && world.find("second").is_some());
    eventually("a report", || {
        let out = world.bare_command().arg("status").output().unwrap();
        out.status.success() && stdout(&out).contains("hostt") && stdout(&out).contains("running")
    });
    let again = world.bare_command().args(["watch", "watch.d"]).output().unwrap();
    assert!(stderr(&again).contains("already running"));
    child.kill().unwrap();
    child.wait().unwrap();

    // Paths stay relative to the real config, not the link.
    assert!(world.path("sync2/.state.json").exists());
    assert_eq!(world.bare_command().arg("status").output().unwrap().status.code(), Some(1));
}

#[test]
fn uploads_wait_out_the_restart_gap() {
    let world = World::new();
    world.configure("local_root: store\nquiet_minutes: 0\ninterval_seconds: 1\n");
    fs::create_dir(world.path("watch.d")).unwrap();
    std::os::unix::fs::symlink(world.path("config.yaml"), world.path("watch.d/a.yaml")).unwrap();
    world.ask("first.pdf");
    let mut child = watch(&world);
    eventually("the first document", || world.find("first").is_some());
    world.ask("second.pdf");
    std::thread::sleep(std::time::Duration::from_secs(3));
    let held = world.find("second").is_none();
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(held);
}

#[test]
fn replace_swaps_a_clean_document_and_refuses_one_with_ink() {
    let world = World::new();
    world.ask("doc.pdf");
    world.ok(&["sync"]);
    let (id, _) = world.find("doc").unwrap();
    let new = fixtures::pdf(447, 596, &[(0, 0, 0)]);
    fs::write(world.path("new.pdf"), &new).unwrap();

    world.ok(&["replace", "doc.pdf", "new.pdf"]);
    world.ok(&["sync"]);
    assert_eq!(fs::read(world.store().join(format!("{id}.pdf"))).unwrap(), new);

    world.write_on("doc", &fixtures::rm_with_ink());
    fs::write(world.path("newer.pdf"), "%PDF-newer").unwrap();
    world.ok(&["replace", "doc.pdf", "newer.pdf"]);
    world.ok(&["sync"]);
    assert_eq!(fs::read(world.store().join(format!("{id}.pdf"))).unwrap(), new);
    assert_eq!(read(&world.path("sync/replace/doc.pdf.refused")), "ink");
    assert!(!world.path("sync/replace/doc.pdf").exists());
}

#[test]
fn in_place_collects_nested_documents_without_a_done_folder() {
    let world = World::new();
    world.configure("local_root: store\nquiet_minutes: 0\nin_place: true\n");
    let agents = world.put("CollectionType", "agents", "");
    let money = world.put("CollectionType", "Money", &agents);
    world.put("DocumentType", "plan", &money);
    let id = world.write_on("plan", &fixtures::rm_with_ink());
    world.ok(&["sync"]);
    assert!(read(&world.notes(&id).join("manifest.json")).contains("\"folder\": \"Money\""));
    assert!(world.find("done").is_none());
}

#[test]
fn replace_clear_takes_off_only_the_ink_that_was_read() {
    let world = World::new();
    world.ask("doc.pdf");
    world.ok(&["sync"]);
    let id = world.answer_on_tablet("doc");
    world.ok(&["sync"]);
    let manifest: serde_json::Value = serde_json::from_str(&read(&world.notes(&id).join("manifest.json"))).unwrap();
    fs::write(world.path("new.pdf"), "%PDF-new").unwrap();
    let ink = world.store().join(&id).join("page-a.rm");

    world.ok(&["replace", "--clear", "stale", "doc.pdf", "new.pdf"]);
    world.ok(&["sync"]);
    assert!(ink.exists() && world.path("sync/replace/doc.pdf").exists());

    world.ok(&["replace", "--clear", manifest["ink"].as_str().unwrap(), "doc.pdf", "new.pdf"]);
    world.ok(&["sync"]);
    assert!(!ink.exists());
    assert_eq!(read(&world.store().join(format!("{id}.pdf"))), "%PDF-new");
    assert_eq!(fs::read_dir(world.path("cleared-ink")).unwrap().count(), 1);
}

#[test]
fn the_wiki_is_drawn_takes_requests_and_follows_the_folder() {
    let world = World::new();
    world.configure("local_root: store\nquiet_minutes: 0\nlayout:\n  notes/: what was written\n");
    world.ok(&["wiki"]);
    world.ask("question.pdf");
    world.ok(&["sync"]);
    world.ok(&["sync"]);
    let (id, _) = world.find("wiki").unwrap();
    let pdf = world.store().join(format!("{id}.pdf"));
    let first = fs::read(&pdf).unwrap();

    // Nothing new to say: nothing is redrawn.
    world.ok(&["sync"]);
    assert!(!world.path("sync/replace/wiki.pdf").exists());
    assert_eq!(fs::read(&pdf).unwrap(), first);

    world.write_on("wiki", &fixtures::rm_with_ink());
    world.ok(&["sync"]);
    let listed = stdout(&world.bare_command().args(["--config", "config.yaml", "requests"]).output().unwrap());
    let request = listed.split_whitespace().nth(1).expect("an open request").to_string();
    // The ink is cleared and the request is listed on a new drawing.
    assert!(!world.store().join(&id).join("page-a.rm").exists());
    assert_ne!(fs::read(&pdf).unwrap(), first);

    world.ok(&["requests", "done", &request, "did it"]);
    assert_eq!(world.bare_command().args(["--config", "config.yaml", "requests"]).status().unwrap().code(), Some(2));

    fs::remove_file(world.store().join(format!("{id}.metadata"))).unwrap();
    world.ok(&["sync"]);
    assert_ne!(world.find("wiki").unwrap().0, id);
}

#[test]
fn a_kept_document_is_read_in_place_and_sent_again_when_it_leaves() {
    let world = World::new();
    world.configure("local_root: store\nquiet_minutes: 0\nkeep: [page.pdf]\n");
    world.ask("page.pdf");
    world.ok(&["sync"]);
    let id = world.write_on("page", &fixtures::rm_with_ink());
    world.ok(&["sync"]);
    assert!(read(&world.notes(&id).join("manifest.json")).contains("page.pdf"));

    world.move_to_done(&id);
    world.ok(&["sync"]);
    let copies = world.library().into_iter().filter(|(_, m)| m["visibleName"] == "page").count();
    assert_eq!(copies, 2);
}

#[test]
fn layout_says_what_the_config_says() {
    let world = World::new();
    world.configure("local_root: store\nlayout:\n  wiki.md: keep it current\n");
    assert!(world.ok(&["layout"]).contains("wiki.md  keep it current"));
}
