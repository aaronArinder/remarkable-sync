use super::*;
use std::fs;
use tempfile::TempDir;

const ID: &str = "11111111-1111-4111-8111-111111111111";

fn local(root: &Path) -> Tablet<'_> {
    Tablet { host: None, key: Path::new(""), local_root: Some(root) }
}

fn args(command: &Command) -> Vec<String> {
    command.get_args().map(|a| a.to_string_lossy().into_owned()).collect()
}

fn names(dir: &Path) -> Vec<String> {
    let mut out: Vec<_> = fs::read_dir(dir).unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    out.sort();
    out
}

#[test]
fn ssh_command_uses_the_key_never_prompts_and_runs_in_the_store() {
    let tablet = Tablet { host: Some("root@tablet"), key: Path::new("/keys/id"), local_root: None };
    let command = tablet.shell("echo hi").unwrap();
    assert_eq!(command.get_program(), "ssh");
    assert_eq!(args(&command), [
        "-i", "/keys/id",
        "-o", "BatchMode=yes",
        "-o", "ConnectTimeout=8",
        "-o", "ServerAliveInterval=10",
        "root@tablet",
        "cd .local/share/remarkable/xochitl && echo hi",
    ]);
}

#[test]
fn needs_a_host_without_a_local_root() {
    let tablet = Tablet { host: None, key: Path::new(""), local_root: None };
    let error = tablet.read("true").unwrap_err();
    assert!(error.to_string().contains("config needs `host`"));
}

#[test]
fn local_root_wins_over_host() {
    let root = TempDir::new().unwrap();
    let tablet = Tablet { host: Some("root@tablet"), ..local(root.path()) };
    assert_eq!(tablet.shell("true").unwrap().get_program(), "sh");
}

#[test]
fn read_returns_stdout_from_inside_the_store() {
    let root = TempDir::new().unwrap();
    fs::write(root.path().join("file"), "contents").unwrap();
    assert_eq!(local(root.path()).read("cat file").unwrap(), b"contents");
}

#[test]
fn read_reports_a_failed_command() {
    let root = TempDir::new().unwrap();
    let error = local(root.path()).read("exit 3").unwrap_err();
    assert!(error.to_string().contains("tablet command failed"));
}

#[test]
fn fetch_unpacks_the_stream() {
    let root = TempDir::new().unwrap();
    let dest = TempDir::new().unwrap();
    fs::create_dir(root.path().join("sub")).unwrap();
    fs::write(root.path().join("sub/a"), "A").unwrap();
    local(root.path()).fetch("tar -cf - sub", dest.path()).unwrap();
    assert_eq!(fs::read_to_string(dest.path().join("sub/a")).unwrap(), "A");
}

#[test]
fn fetch_fails_if_the_source_fails_even_after_a_good_archive() {
    let root = TempDir::new().unwrap();
    let dest = TempDir::new().unwrap();
    fs::write(root.path().join("a"), "A").unwrap();
    let error = local(root.path()).fetch("tar -cf - a; exit 1", dest.path()).unwrap_err();
    assert!(error.to_string().contains("copy from tablet failed"));
}

#[test]
fn send_moves_every_file_into_the_store_and_cleans_up() {
    let root = TempDir::new().unwrap();
    let staging = TempDir::new().unwrap();
    for ext in ["content", "metadata", "pdf"] {
        fs::write(staging.path().join(format!("{ID}.{ext}")), ext).unwrap();
    }
    local(root.path()).send(staging.path(), ID).unwrap();
    assert_eq!(
        names(root.path()),
        [format!("{ID}.content"), format!("{ID}.metadata"), format!("{ID}.pdf")]
    );
    assert_eq!(fs::read_to_string(root.path().join(format!("{ID}.pdf"))).unwrap(), "pdf");
}

#[test]
fn send_without_metadata_fails() {
    let root = TempDir::new().unwrap();
    let staging = TempDir::new().unwrap();
    fs::write(staging.path().join(format!("{ID}.content")), "{}").unwrap();
    let error = local(root.path()).send(staging.path(), ID).unwrap_err();
    assert!(error.to_string().contains("copy to tablet failed"));
}

#[test]
fn send_refuses_to_reuse_an_interrupted_upload() {
    let root = TempDir::new().unwrap();
    let staging = TempDir::new().unwrap();
    fs::create_dir(root.path().join(format!(".incoming-{ID}"))).unwrap();
    fs::write(staging.path().join(format!("{ID}.metadata")), "{}").unwrap();
    assert!(local(root.path()).send(staging.path(), ID).is_err());
    assert!(!root.path().join(format!("{ID}.metadata")).exists());
}

#[test]
fn restarting_a_local_copy_does_nothing() {
    let root = TempDir::new().unwrap();
    local(root.path()).restart_ui().unwrap();
}
