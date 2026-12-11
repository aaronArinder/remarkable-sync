//! The path to a real tablet, with `ssh` and `systemctl` replaced by fakes
//! that run against a local directory.
mod common;

use common::*;
use std::fs;

const ROOT: &str = ".local/share/remarkable/xochitl";

/// A `World` whose store is only reachable through the fake `ssh`.
fn world() -> World {
    let world = World::new();
    let tablet = world.path("tablet");
    fs::create_dir_all(tablet.join(ROOT).parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(world.store(), tablet.join(ROOT)).unwrap();
    world.script(
        "bin/ssh",
        &format!(
            r#"[ -e '{asleep}' ] && exit 255
printf '%s\n' "$*" >> '{log}'
for command; do :; done
cd '{tablet}' && exec sh -c "$command""#,
            asleep = world.path("asleep").display(),
            log = world.path("ssh.log").display(),
            tablet = tablet.display(),
        ),
    );
    world.script(
        "bin/systemctl",
        &format!(
            r#"[ -e '{broken}' ] && exit 1
echo "$*" >> '{log}'"#,
            broken = world.path("restart-fails").display(),
            log = world.path("restarts.log").display(),
        ),
    );
    world.configure("host: root@tablet.test\nkey: id_test\nquiet_minutes: 0\n");
    world
}

fn restarts(world: &World) -> usize {
    read(&world.path("restarts.log")).lines().count()
}

#[test]
fn full_round_trip_over_ssh() {
    let world = world();
    world.ask("q.pdf");
    world.ok(&["sync"]);
    let id = world.answer_on_tablet("q");
    world.ok(&["sync"]);
    assert!(world.notes(&id).join("page-001.png").exists());

    let log = read(&world.path("ssh.log"));
    let key = world.path("id_test");
    assert!(log.lines().next().unwrap().starts_with(&format!("-i {} -o BatchMode=yes", key.display())));
    assert!(log.contains("root@tablet.test cd .local/share/remarkable/xochitl && "));
}

#[test]
fn interface_restarts_once_per_batch_and_only_when_something_was_added() {
    let world = world();
    world.ask("a.pdf");
    world.ask("b.pdf");
    world.ok(&["sync"]);
    assert_eq!(restarts(&world), 1);
    assert_eq!(read(&world.path("restarts.log")), "restart xochitl\n");
    world.ok(&["sync"]);
    assert_eq!(restarts(&world), 1);
}

#[test]
fn dry_run_never_restarts() {
    let world = world();
    world.ask("q.pdf");
    world.ok(&["sync", "--dry-run"]);
    assert_eq!(restarts(&world), 0);
}

#[test]
fn failed_restart_is_retried_without_resending() {
    let world = world();
    world.ask("q.pdf");
    fs::write(world.path("restart-fails"), "").unwrap();
    assert!(!world.run(&["sync"]).status.success());
    assert_eq!(world.state()["restart_pending"], true);
    let items = world.library().len();

    assert!(!world.run(&["sync"]).status.success());
    fs::remove_file(world.path("restart-fails")).unwrap();
    world.ok(&["sync"]);
    assert_eq!(restarts(&world), 1);
    assert_eq!(world.state()["restart_pending"], false);
    assert_eq!(world.library().len(), items);
}

#[test]
fn earlier_uploads_are_shown_even_if_a_later_one_fails() {
    let world = world();
    world.ok(&["sync"]);
    world.ask("q.pdf");
    // An outbox entry that cannot be read makes `push` fail.
    fs::create_dir(world.path("sync/outbox/unreadable.pdf")).unwrap();
    let before = restarts(&world);
    // Directory order is arbitrary, so allow for either one going first.
    assert!(!world.run(&["sync"]).status.success());
    let sent = usize::from(world.find("q").is_some());
    assert_eq!(restarts(&world), before + sent);
}

#[test]
fn sleeping_tablet_fails_cleanly_and_nothing_is_lost() {
    let world = world();
    world.ask("q.pdf");
    fs::write(world.path("asleep"), "").unwrap();
    let out = world.run(&["sync"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("Is it awake?"));

    fs::remove_file(world.path("asleep")).unwrap();
    world.ok(&["sync"]);
    assert!(world.find("q").is_some());
}
