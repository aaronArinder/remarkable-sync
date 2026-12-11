//! A throwaway world for running the real binary: a home directory, a config,
//! and a fake tablet. Nothing here can reach the user's config or tablet.
#![allow(dead_code)]

pub mod fixtures;

use serde_json::{json, Value};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    time::{Duration, Instant},
};
use tempfile::TempDir;

pub struct World {
    tmp: TempDir,
}

impl World {
    /// A tablet reached through `local_root`, holding one unrelated document.
    pub fn new() -> Self {
        let world = World { tmp: TempDir::new().unwrap() };
        for dir in ["home", "bin", "store"] {
            fs::create_dir(world.path(dir)).unwrap();
        }
        world.put("DocumentType", "unrelated", "");
        world.configure("local_root: store\nquiet_minutes: 0\n");
        world
    }

    pub fn path(&self, relative: &str) -> PathBuf {
        self.tmp.path().join(relative)
    }

    pub fn store(&self) -> PathBuf {
        self.path("store")
    }

    /// Writes config.yaml with `folder`, `dir`, and the given extra lines.
    pub fn configure(&self, extra: &str) {
        fs::write(self.path("config.yaml"), format!("folder: agents\ndir: sync\n{extra}")).unwrap();
    }

    pub fn script(&self, relative: &str, body: &str) -> PathBuf {
        let path = self.path(relative);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    /// The binary with an isolated environment and no `--config`.
    pub fn bare_command(&self) -> Command {
        let path = std::env::join_paths(
            std::iter::once(self.path("bin"))
                .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
        )
        .unwrap();
        let mut c = Command::new(env!("CARGO_BIN_EXE_remarkable-sync"));
        c.env("HOME", self.path("home"))
            .env("PATH", path)
            .env_remove("REMARKABLE_SYNC_CONFIG")
            .current_dir(self.tmp.path());
        c
    }

    pub fn run(&self, args: &[&str]) -> Output {
        self.bare_command()
            .arg("--config")
            .arg(self.path("config.yaml"))
            .args(args)
            .output()
            .unwrap()
    }

    /// Runs and requires success, returning stdout.
    pub fn ok(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(out.status.success(), "{args:?} failed:\n{}{}", stdout(&out), stderr(&out));
        stdout(&out)
    }

    pub fn watch(&self) -> Watcher {
        let child = self
            .bare_command()
            .arg("--config")
            .arg(self.path("config.yaml"))
            .args(["sync", "--watch"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        Watcher(child)
    }

    /// Queues a one-page PDF under `name`.
    pub fn ask(&self, name: &str) {
        fs::write(self.path(name), fixtures::pdf(447, 596, &[(1, 1, 1)])).unwrap();
        self.ok(&["ask", name]);
    }

    /// Adds an item to the store and returns its id.
    pub fn put(&self, kind: &str, name: &str, parent: &str) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        let meta = json!({"type": kind, "visibleName": name, "parent": parent});
        fs::write(self.store().join(format!("{id}.metadata")), meta.to_string()).unwrap();
        id
    }

    /// Every item in the store as (id, metadata).
    pub fn library(&self) -> Vec<(String, Value)> {
        fs::read_dir(self.store())
            .unwrap()
            .filter_map(|e| {
                let path = e.unwrap().path();
                let id = path.file_name()?.to_str()?.strip_suffix(".metadata")?.to_string();
                Some((id, serde_json::from_slice(&fs::read(path).unwrap()).unwrap()))
            })
            .collect()
    }

    pub fn find(&self, name: &str) -> Option<(String, Value)> {
        self.library().into_iter().find(|(_, m)| m["visibleName"] == name)
    }

    /// What a person does: write on the first page, then move it to `done`.
    pub fn answer_on_tablet(&self, title: &str) -> String {
        let id = self.write_on(title, &fixtures::rm_with_ink());
        self.move_to_done(&id);
        id
    }

    pub fn write_on(&self, title: &str, ink: &[u8]) -> String {
        let (id, _) = self.find(title).expect("document on tablet");
        let content = json!({"fileType": "pdf", "cPages": {"pages": [
            {"id": "page-a", "redir": {"value": 0}}
        ]}});
        fs::write(self.store().join(format!("{id}.content")), content.to_string()).unwrap();
        fs::create_dir_all(self.store().join(&id)).unwrap();
        fs::write(self.store().join(&id).join("page-a.rm"), ink).unwrap();
        id
    }

    pub fn move_to_done(&self, id: &str) {
        let (done, _) = self.find("done").expect("done folder");
        let path = self.store().join(format!("{id}.metadata"));
        let mut meta: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        meta["parent"] = done.into();
        fs::write(path, meta.to_string()).unwrap();
    }

    pub fn state(&self) -> Value {
        serde_json::from_slice(&fs::read(self.path("sync/.state.json")).unwrap()).unwrap()
    }

    pub fn notes(&self, id: &str) -> PathBuf {
        self.path("sync/notes").join(id)
    }
}

/// A `sync --watch` process, killed when dropped.
pub struct Watcher(Child);

impl Watcher {
    pub fn is_running(&mut self) -> bool {
        self.0.try_wait().unwrap().is_none()
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub fn eventually(what: &str, mut check: impl FnMut() -> bool) {
    let start = Instant::now();
    while !check() {
        assert!(start.elapsed() < Duration::from_secs(20), "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

pub fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

pub fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

pub fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default()
}
