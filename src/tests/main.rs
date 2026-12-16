use super::*;
use crate::fixtures::{erased_line, line, rm_file, rm_with_ink};
use tempfile::TempDir;

/// A fake document store plus a sync directory.
struct Env {
    root: TempDir,
    dir: TempDir,
}

impl Env {
    fn new() -> Self {
        let env = Env { root: TempDir::new().unwrap(), dir: TempDir::new().unwrap() };
        fs::create_dir(env.dir.path().join("outbox")).unwrap();
        env
    }

    fn tablet(&self) -> Tablet<'_> {
        Tablet { host: None, key: Path::new(""), local_root: Some(self.root.path()) }
    }

    fn config(&self) -> Config {
        Config {
            host: None,
            key: String::new(),
            folder: "agents".into(),
            dir: self.dir.path().to_string_lossy().into_owned(),
            on_notes: None,
            quiet_minutes: 0,
            interval_seconds: 1,
            done_folder: "done".into(),
            restart_gap_minutes: 0,
            in_place: false,
            repo: None,
            keep: Vec::new(),
            layout: BTreeMap::new(),
            env: BTreeMap::new(),
            local_root: Some(self.root.path().to_string_lossy().into_owned()),
        }
    }

    fn put(&self, kind: &str, name: &str, parent: &str) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        self.write(&format!("{id}.metadata"), metadata(kind, name, parent).to_string());
        id
    }

    fn write(&self, path: &str, data: impl AsRef<[u8]>) {
        let path = self.root.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }

    /// A document with one blank page per entry of `ink`.
    fn document(&self, parent: &str, ink: &[Option<Vec<u8>>]) -> String {
        let id = self.put("DocumentType", "question", parent);
        let page_ids: Vec<String> = (0..ink.len()).map(|i| format!("p{i}")).collect();
        let content = json!({"pages": page_ids, "redirectionPageMap": vec![-1; ink.len()]});
        self.write(&format!("{id}.content"), content.to_string());
        for (i, data) in ink.iter().enumerate() {
            if let Some(data) = data {
                self.write(&format!("{id}/p{i}.rm"), data);
            }
        }
        id
    }

    fn export(&self, id: &str, state: &mut State) -> Result<bool> {
        export(&self.tablet(), id, "question", self.dir.path(), state)
    }

    fn manifest(&self, id: &str) -> Value {
        let path = self.dir.path().join("notes").join(id).join("manifest.json");
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    }
}

fn docs(entries: &[(&str, &str, &str, &str)]) -> BTreeMap<String, Value> {
    entries.iter()
        .map(|&(id, kind, name, parent)| (id.to_string(), metadata(kind, name, parent)))
        .collect()
}

// Config

#[test]
fn config_defaults() {
    let config: Config = serde_yaml_ng::from_str("folder: agents\ndir: d").unwrap();
    assert_eq!(config.quiet_minutes, 5);
    assert_eq!(config.interval_seconds, 60);
    assert_eq!(config.done_folder, "done");
    assert!(config.key.is_empty() && config.env.is_empty());
    assert!(config.host.is_none() && config.on_notes.is_none() && config.local_root.is_none());
}

#[test]
fn config_rejects_unknown_and_missing_keys() {
    for bad in ["folder: a\ndir: d\nquiet_minuets: 1", "dir: d", "folder: a"] {
        assert!(serde_yaml_ng::from_str::<Config>(bad).is_err(), "{bad}");
    }
}

#[test]
fn example_config_is_valid() {
    let config: Config = serde_yaml_ng::from_str(include_str!("../../sync.example.yaml")).unwrap();
    assert_eq!(config.folder, "agents");
    assert!(config.host.is_some());
}

#[test]
fn load_resolves_relative_paths_against_the_config_directory() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("config.yaml");
    fs::write(&path, "folder: a\ndir: data\non_notes: ./hook.sh\nlocal_root: store\nkey: id").unwrap();
    let config = load(Some(path.to_string_lossy().into_owned())).unwrap();
    let at = |p: &str| dir.path().join(p);
    assert_eq!(Path::new(&config.dir), at("data"));
    assert_eq!(Path::new(&config.on_notes.unwrap()), at("hook.sh"));
    assert_eq!(Path::new(&config.local_root.unwrap()), at("store"));
    assert_eq!(Path::new(&config.key), at("id"));
}

#[test]
fn load_keeps_absolute_paths_and_an_empty_key() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("config.yaml");
    fs::write(&path, "folder: a\ndir: /abs/data").unwrap();
    let config = load(Some(path.to_string_lossy().into_owned())).unwrap();
    assert_eq!(config.dir, "/abs/data");
    assert!(config.key.is_empty());
}

#[test]
fn load_names_the_missing_file() {
    let Err(error) = load(Some("/no/such/config.yaml".into())) else { panic!() };
    assert!(format!("{error:#}").contains("/no/such/config.yaml"));
}

#[test]
fn expand_only_replaces_a_leading_tilde_slash() {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    assert_eq!(expand("~/x/y"), home.join("x/y"));
    for unchanged in ["~", "~user/x", "/a/~/b", "relative"] {
        assert_eq!(expand(unchanged), Path::new(unchanged));
    }
}

// State

#[test]
fn state_from_an_older_version_still_loads() {
    let state: State = serde_json::from_str(r#"{"sent": {"a.pdf": "x"}}"#).unwrap();
    assert_eq!(state.sent["a.pdf"], "x");
    assert!(state.done.is_empty() && !state.restart_pending);
}

#[test]
fn state_round_trips() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("state.json");
    let mut state = State { restart_pending: true, ..State::default() };
    state.sent.insert("a.pdf".into(), "id".into());
    state.done.insert("id".into(), "hash".into());
    save(&path, &state).unwrap();
    let loaded: State = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!((loaded.sent, loaded.done, loaded.restart_pending), (state.sent, state.done, true));
}

// Pages

#[test]
fn pages_in_the_current_format() {
    let content = json!({"cPages": {"pages": [
        {"id": "a", "redir": {"value": 0}},
        {"id": "gone", "redir": {"value": 1}, "deleted": {"value": 1}},
        {"id": "inserted"},
        {"redir": {"value": 2}},
        {"id": "b", "redir": {"value": 2}},
    ]}});
    assert_eq!(pages(&content), [
        ("a".into(), Some(0)),
        ("inserted".into(), None),
        ("b".into(), Some(2)),
    ]);
}

#[test]
fn pages_in_the_old_format_follow_the_redirection_map() {
    let content = json!({"pages": ["a", "inserted", "b", "past-the-end"], "redirectionPageMap": [0, -1, 1]});
    assert_eq!(pages(&content), [
        ("a".into(), Some(0)),
        ("inserted".into(), None),
        ("b".into(), Some(1)),
        ("past-the-end".into(), None),
    ]);
}

#[test]
fn pages_without_a_redirection_map_match_the_pdf_in_order() {
    let content = json!({"pages": ["a", "b"]});
    assert_eq!(pages(&content), [("a".into(), Some(0)), ("b".into(), Some(1))]);
}

#[test]
fn content_without_pages_has_none() {
    assert!(pages(&json!({})).is_empty());
    assert!(pages(&json!({"fileType": "pdf"})).is_empty());
}

// Library and folders

#[test]
fn library_lists_documents_and_skips_deleted_ones() {
    let env = Env::new();
    let kept = env.put("DocumentType", "kept", "");
    let gone = uuid::Uuid::new_v4().to_string();
    env.write(&format!("{gone}.metadata"), r#"{"deleted": true}"#);
    let docs = library(&env.tablet()).unwrap();
    assert_eq!(docs.keys().collect::<Vec<_>>(), [&kept]);
    assert_eq!(docs[&kept]["visibleName"], "kept");
}

#[test]
fn library_ignores_ids_that_are_not_uuids() {
    let env = Env::new();
    let kept = env.put("DocumentType", "kept", "");
    // These would be dangerous or meaningless inside a shell command.
    env.write("$(touch pwned).metadata", "{}");
    env.write("notes; rm -rf x.metadata", "not even json");
    let docs = library(&env.tablet()).unwrap();
    assert_eq!(docs.keys().collect::<Vec<_>>(), [&kept]);
    assert!(!env.root.path().join("pwned").exists());
}

#[test]
fn library_names_the_document_with_bad_metadata() {
    let env = Env::new();
    let id = uuid::Uuid::new_v4().to_string();
    env.write(&format!("{id}.metadata"), "{ truncated");
    let error = library(&env.tablet()).unwrap_err();
    assert!(format!("{error:#}").contains(&id));
}

#[test]
fn library_of_an_empty_store_is_empty() {
    let env = Env::new();
    assert!(library(&env.tablet()).unwrap().is_empty());
}

#[test]
fn library_fails_if_any_metadata_cannot_be_read() {
    let env = Env::new();
    // `cat` fails on a directory. It sorts first, so a later success must not hide it.
    fs::create_dir(env.root.path().join("00000000-0000-4000-8000-000000000000.metadata")).unwrap();
    env.write("ffffffff-ffff-4fff-8fff-ffffffffffff.metadata", "{}");
    let error = library(&env.tablet()).unwrap_err();
    assert!(error.to_string().contains("tablet command failed"));
}

#[test]
fn library_of_a_missing_store_is_an_error() {
    let env = Env::new();
    let missing = env.root.path().join("missing");
    let tablet = Tablet { local_root: Some(&missing), ..env.tablet() };
    assert!(library(&tablet).is_err());
}

#[test]
fn find_folder_walks_nested_paths() {
    let docs = docs(&[
        ("1", "CollectionType", "work", ""),
        ("2", "CollectionType", "agents", "1"),
        ("3", "CollectionType", "agents", ""),
    ]);
    assert_eq!(find_folder(&docs, "agents").unwrap().as_deref(), Some("3"));
    assert_eq!(find_folder(&docs, "work/agents").unwrap().as_deref(), Some("2"));
    assert_eq!(find_folder(&docs, "work/missing").unwrap(), None);
    assert_eq!(find_folder(&docs, "missing/agents").unwrap(), None);
}

#[test]
fn find_folder_ignores_documents_trash_and_other_case() {
    let docs = docs(&[
        ("1", "DocumentType", "agents", ""),
        ("2", "CollectionType", "agents", "trash"),
        ("3", "CollectionType", "Agents", ""),
    ]);
    assert_eq!(find_folder(&docs, "agents").unwrap(), None);
}

#[test]
fn find_folder_refuses_to_guess_between_duplicates() {
    let docs = docs(&[("1", "CollectionType", "agents", ""), ("2", "CollectionType", "agents", "")]);
    let error = find_folder(&docs, "agents").unwrap_err();
    assert!(error.to_string().contains("more than one folder called `agents`"));
}

#[test]
fn ensure_folders_creates_both_once() {
    let env = Env::new();
    env.put("DocumentType", "unrelated", "");
    let mut state = State::default();
    let ensure = |state: &mut State| {
        ensure_folders(&env.tablet(), &env.config(), env.dir.path(), state, false).unwrap()
    };
    let first = ensure(&mut state);
    assert!(state.restart_pending);
    let docs = library(&env.tablet()).unwrap();
    assert_eq!(docs.len(), 3);
    assert_eq!(find_folder(&docs, "agents").unwrap(), Some(first.clone()));
    assert!(find_folder(&docs, "agents/done").unwrap().is_some());

    state.restart_pending = false;
    assert_eq!(ensure(&mut state), first);
    assert!(!state.restart_pending);
    assert_eq!(library(&env.tablet()).unwrap().len(), 3);
}

#[test]
fn ensure_folders_does_not_create_missing_parents() {
    let env = Env::new();
    env.put("DocumentType", "unrelated", "");
    let config = Config { folder: "work/agents".into(), ..env.config() };
    let error = ensure_folders(&env.tablet(), &config, env.dir.path(), &mut State::default(), false).unwrap_err();
    assert!(error.to_string().contains("create `work/agents` on the tablet first"));
    assert_eq!(library(&env.tablet()).unwrap().len(), 1);
}

#[test]
fn ensure_folders_dry_run_changes_nothing() {
    let env = Env::new();
    env.put("DocumentType", "unrelated", "");
    let mut state = State::default();
    ensure_folders(&env.tablet(), &env.config(), env.dir.path(), &mut state, true).unwrap();
    assert_eq!(library(&env.tablet()).unwrap().len(), 1);
    assert!(!state.restart_pending);
    assert!(!env.dir.path().join(".state.json").exists());
}

// Holding uploads

#[test]
fn writing_looks_for_recently_saved_ink() {
    let env = Env::new();
    assert!(!writing(&env.tablet(), 5).unwrap());
    env.write("doc/page.rm", "ink");
    assert!(writing(&env.tablet(), 5).unwrap());
    assert!(!writing(&env.tablet(), 0).unwrap(), "0 never holds");
}

#[test]
fn writing_ignores_old_ink_and_other_files() {
    let env = Env::new();
    env.write("doc/page.rm", "ink");
    env.write("doc.metadata", "{}");
    let old = SystemTime::now() - Duration::from_secs(3600);
    fs::File::options().write(true).open(env.root.path().join("doc/page.rm")).unwrap()
        .set_modified(old).unwrap();
    assert!(!writing(&env.tablet(), 5).unwrap());
}

// Push

fn outbox(env: &Env, name: &str, data: &[u8]) {
    fs::write(env.dir.path().join("outbox").join(name), data).unwrap();
}

#[test]
fn push_sends_each_new_pdf_once() {
    let env = Env::new();
    env.put("DocumentType", "unrelated", "");
    outbox(&env, "My Question.PDF", b"%PDF-1.4 body");
    let mut state = State::default();
    push(&env.tablet(), "parent-id", env.dir.path(), &mut state, false).unwrap();
    assert!(state.restart_pending);
    let id = state.sent["My Question.PDF"].clone();

    let docs = library(&env.tablet()).unwrap();
    assert_eq!(docs[&id]["visibleName"], "My Question");
    assert_eq!(docs[&id]["parent"], "parent-id");
    assert_eq!(docs[&id]["type"], "DocumentType");
    assert_eq!(fs::read(env.root.path().join(format!("{id}.pdf"))).unwrap(), b"%PDF-1.4 body");
    let content = fs::read_to_string(env.root.path().join(format!("{id}.content"))).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&content).unwrap(), json!({"fileType": "pdf"}));

    // Even if the file changes afterwards.
    outbox(&env, "My Question.PDF", b"%PDF-1.4 revised");
    state.restart_pending = false;
    push(&env.tablet(), "parent-id", env.dir.path(), &mut state, false).unwrap();
    assert!(!state.restart_pending);
    assert_eq!(library(&env.tablet()).unwrap().len(), 2);
}

#[test]
fn push_skips_hidden_files_other_types_and_fake_pdfs() {
    let env = Env::new();
    env.put("DocumentType", "unrelated", "");
    outbox(&env, ".half-written.pdf", b"%PDF");
    outbox(&env, "notes.txt", b"%PDF");
    outbox(&env, "no-extension", b"%PDF");
    outbox(&env, "fake.pdf", b"<html>");
    outbox(&env, "empty.pdf", b"");
    let mut state = State::default();
    push(&env.tablet(), "", env.dir.path(), &mut state, false).unwrap();
    assert!(state.sent.is_empty() && !state.restart_pending);
    assert_eq!(library(&env.tablet()).unwrap().len(), 1);
}

#[test]
fn push_dry_run_sends_nothing() {
    let env = Env::new();
    env.put("DocumentType", "unrelated", "");
    outbox(&env, "q.pdf", b"%PDF");
    let mut state = State::default();
    push(&env.tablet(), "", env.dir.path(), &mut state, true).unwrap();
    assert!(state.sent.is_empty() && !state.restart_pending);
    assert_eq!(library(&env.tablet()).unwrap().len(), 1);
}

#[test]
fn failed_upload_is_not_recorded_as_sent() {
    let env = Env::new();
    outbox(&env, "q.pdf", b"%PDF");
    let missing = env.root.path().join("unreachable");
    let tablet = Tablet { local_root: Some(&missing), ..env.tablet() };
    let mut state = State::default();
    assert!(push(&tablet, "", env.dir.path(), &mut state, false).is_err());
    assert!(state.sent.is_empty() && !state.restart_pending);
}

// Export

#[test]
fn export_without_ink_does_nothing() {
    let env = Env::new();
    let id = env.document("", &[None]);
    let mut state = State::default();
    assert!(!env.export(&id, &mut state).unwrap());
    assert!(state.done.is_empty());
    assert!(!env.dir.path().join("notes").exists());
}

#[test]
fn export_renders_only_annotated_pages_numbered_by_position() {
    let env = Env::new();
    let id = env.document("", &[None, Some(rm_with_ink()), Some(rm_file(&[erased_line()])), Some(rm_with_ink())]);
    let mut state = State::default();
    state.sent.insert("question.pdf".into(), id.clone());
    assert!(env.export(&id, &mut state).unwrap());

    let manifest = env.manifest(&id);
    assert_eq!(manifest["pages"], json!(["page-002.png", "page-004.png"]));
    assert_eq!(manifest["title"], "question");
    assert_eq!(manifest["source"], "question.pdf");
    assert!(manifest["updated"].as_str().unwrap().parse::<u128>().unwrap() > 0);
    let out = env.dir.path().join("notes").join(&id);
    assert!(out.join("page-002.png").exists() && out.join("page-004.png").exists());
    assert!(!out.join("page-003.png").exists());
}

#[test]
fn export_of_a_document_not_sent_by_us_has_no_source() {
    let env = Env::new();
    let id = env.document("", &[Some(rm_with_ink())]);
    env.export(&id, &mut State::default()).unwrap();
    assert_eq!(env.manifest(&id)["source"], Value::Null);
}

#[test]
fn export_repeats_only_when_the_ink_changes_and_replaces_old_output() {
    let env = Env::new();
    let id = env.document("", &[Some(rm_with_ink()), Some(rm_with_ink())]);
    let mut state = State::default();
    assert!(env.export(&id, &mut state).unwrap());
    let out = env.dir.path().join("notes").join(&id);
    fs::write(out.join("answer.md"), "stale transcription").unwrap();

    assert!(!env.export(&id, &mut state).unwrap());
    assert!(out.join("answer.md").exists());

    fs::remove_file(env.root.path().join(&id).join("p1.rm")).unwrap();
    assert!(env.export(&id, &mut state).unwrap());
    assert!(!out.join("answer.md").exists());
    assert!(!out.join("page-002.png").exists());
    assert_eq!(env.manifest(&id)["pages"], json!(["page-001.png"]));
}

#[test]
fn export_of_corrupt_ink_fails_without_a_manifest_and_is_retried() {
    let env = Env::new();
    let id = env.document("", &[Some(b"garbage".to_vec())]);
    let mut state = State::default();
    let error = env.export(&id, &mut state).unwrap_err();
    assert!(format!("{error:#}").contains("question page 1"));
    assert!(state.done.is_empty());
    assert!(!env.dir.path().join("notes").join(&id).join("manifest.json").exists());
}

// Pull

fn done_tree(env: &Env) -> (String, String) {
    let top = env.put("CollectionType", "agents", "");
    let done = env.put("CollectionType", "done", &top);
    (top, done)
}

#[test]
fn pull_takes_documents_only_from_the_done_folder() {
    let env = Env::new();
    let (top, done) = done_tree(&env);
    let finished = env.document(&done, &[Some(rm_with_ink())]);
    let unfinished = env.document(&top, &[Some(rm_with_ink())]);
    let mut state = State::default();
    pull(&env.tablet(), &env.config(), env.dir.path(), &mut state, false).unwrap();
    assert_eq!(state.done.keys().collect::<Vec<_>>(), [&finished]);
    assert!(!env.dir.path().join("notes").join(unfinished).exists());
}

#[test]
fn pull_continues_past_a_broken_document() {
    let env = Env::new();
    let (_, done) = done_tree(&env);
    let broken: Vec<_> = (0..3).map(|_| env.document(&done, &[Some(b"garbage".to_vec())])).collect();
    let good: Vec<_> = (0..3).map(|_| env.document(&done, &[Some(rm_with_ink())])).collect();
    let mut state = State::default();
    pull(&env.tablet(), &env.config(), env.dir.path(), &mut state, false).unwrap();
    assert!(good.iter().all(|id| state.done.contains_key(id)));
    assert!(broken.iter().all(|id| !state.done.contains_key(id)));
}

#[test]
fn pull_dry_run_exports_nothing() {
    let env = Env::new();
    let (_, done) = done_tree(&env);
    env.document(&done, &[Some(rm_with_ink())]);
    let mut state = State::default();
    pull(&env.tablet(), &env.config(), env.dir.path(), &mut state, true).unwrap();
    assert!(state.done.is_empty());
    assert!(!env.dir.path().join("notes").exists());
}

// Ask and answer

#[test]
fn ask_copies_the_pdf_into_the_outbox() {
    let env = Env::new();
    let source = env.root.path().join("q.pdf");
    fs::write(&source, "%PDF original").unwrap();
    ask(&env.config(), &source).unwrap();
    let queued: Vec<_> = fs::read_dir(env.dir.path().join("outbox")).unwrap()
        .map(|e| e.unwrap().file_name()).collect();
    assert_eq!(queued, ["q.pdf"], "no temporary file left behind");
    assert!(source.exists());
}

#[test]
fn ask_never_replaces_an_earlier_question() {
    let env = Env::new();
    let source = env.root.path().join("q.pdf");
    fs::write(&source, "%PDF original").unwrap();
    ask(&env.config(), &source).unwrap();
    fs::write(&source, "%PDF revised").unwrap();
    let error = ask(&env.config(), &source).unwrap_err();
    assert!(format!("{error:#}").contains("a name can only be used once"));
    let outbox = env.dir.path().join("outbox");
    assert_eq!(fs::read_to_string(outbox.join("q.pdf")).unwrap(), "%PDF original");
    assert_eq!(fs::read_dir(outbox).unwrap().count(), 1);
}

#[test]
fn ask_rejects_unsuitable_files() {
    let env = Env::new();
    for (name, data) in [("q.txt", "%PDF"), (".q.pdf", "%PDF"), ("q", "%PDF"), ("q.pdf", "<html>")] {
        let source = env.root.path().join(name);
        fs::write(&source, data).unwrap();
        assert!(ask(&env.config(), &source).is_err(), "{name}");
    }
    assert!(ask(&env.config(), &env.root.path().join("missing.pdf")).is_err());
    assert_eq!(fs::read_dir(env.dir.path().join("outbox")).unwrap().count(), 0);
}

fn notes(env: &Env, id: &str, manifest: &str) -> PathBuf {
    let path = env.dir.path().join("notes").join(id);
    fs::create_dir_all(&path).unwrap();
    fs::write(path.join("manifest.json"), manifest).unwrap();
    path
}

#[test]
fn find_answer_rejects_a_question_never_asked() {
    let env = Env::new();
    let error = find_answer(&env.config(), "q.pdf").unwrap_err();
    assert!(error.to_string().contains("nothing called q.pdf was asked"));
}

#[test]
fn find_answer_matches_on_source() {
    let env = Env::new();
    outbox(&env, "q.pdf", b"%PDF");
    assert_eq!(find_answer(&env.config(), "q.pdf").unwrap(), None);
    notes(&env, "other", r#"{"source": "other.pdf"}"#);
    notes(&env, "unsourced", r#"{"source": null}"#);
    assert_eq!(find_answer(&env.config(), "q.pdf").unwrap(), None);
    let expected = notes(&env, "mine", r#"{"source": "q.pdf"}"#);
    assert_eq!(find_answer(&env.config(), "q.pdf").unwrap(), Some(expected));
}

#[test]
fn find_answer_ignores_incomplete_notes() {
    let env = Env::new();
    outbox(&env, "q.pdf", b"%PDF");
    notes(&env, "half-written", r#"{"source": "q.p"#);
    fs::create_dir_all(env.dir.path().join("notes/no-manifest")).unwrap();
    assert_eq!(find_answer(&env.config(), "q.pdf").unwrap(), None);
}

#[test]
fn find_answer_waits_for_the_transcription_when_there_is_a_hook() {
    let env = Env::new();
    outbox(&env, "q.pdf", b"%PDF");
    let path = notes(&env, "mine", r#"{"source": "q.pdf"}"#);
    let config = Config { on_notes: Some("hook".into()), ..env.config() };
    assert_eq!(find_answer(&config, "q.pdf").unwrap(), None);
    fs::write(path.join("answer.md"), "yes").unwrap();
    assert_eq!(find_answer(&config, "q.pdf").unwrap(), Some(path));
}

#[test]
fn a_document_returned_with_everything_erased_is_not_an_answer() {
    let env = Env::new();
    outbox(&env, "q.pdf", b"%PDF");
    let id = env.document("", &[Some(rm_file(&[erased_line()]))]);
    let mut state = State::default();
    state.sent.insert("q.pdf".into(), id.clone());
    env.export(&id, &mut state).unwrap();
    assert_eq!(find_answer(&env.config(), "q.pdf").unwrap(), None);
}

#[test]
fn strokes_that_leave_no_mark_are_not_an_answer() {
    let env = Env::new();
    let eraser = rm_file(&[line(2, 6, 0, &[(0.0, 0.0, 4.0)])]);
    let pointless = rm_file(&[line(2, 15, 0, &[])]);
    let id = env.document("", &[Some(eraser), Some(pointless), Some(rm_file(&[]))]);
    let mut state = State::default();
    assert!(!env.export(&id, &mut state).unwrap());
    assert!(!env.dir.path().join("notes").join(&id).exists());
    assert!(state.done.contains_key(&id), "not fetched again until the ink changes");
}

#[test]
fn erasing_a_delivered_answer_withdraws_it() {
    // Erasing can leave an empty stroke block behind, or no ink file at all.
    for remove_file in [false, true] {
        let env = Env::new();
        outbox(&env, "q.pdf", b"%PDF");
        let id = env.document("", &[Some(rm_with_ink())]);
        let mut state = State::default();
        state.sent.insert("q.pdf".into(), id.clone());
        assert!(env.export(&id, &mut state).unwrap());
        assert!(find_answer(&env.config(), "q.pdf").unwrap().is_some());

        let page = format!("{id}/p0.rm");
        if remove_file {
            fs::remove_file(env.root.path().join(page)).unwrap();
        } else {
            env.write(&page, rm_file(&[erased_line()]));
        }
        assert!(!env.export(&id, &mut state).unwrap());
        assert_eq!(find_answer(&env.config(), "q.pdf").unwrap(), None, "remove_file: {remove_file}");

        // Writing again delivers again, even the same ink as before.
        env.write(&format!("{id}/p0.rm"), rm_with_ink());
        assert!(env.export(&id, &mut state).unwrap());
        assert!(find_answer(&env.config(), "q.pdf").unwrap().is_some());
    }
}
