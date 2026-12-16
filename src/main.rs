mod ink;
mod render;
mod tablet;
mod watch;
mod wiki;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, path::{Path, PathBuf}, process::Command};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tablet::Tablet;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    host: Option<String>,
    #[serde(default)]
    key: String,
    folder: String,
    dir: String,
    on_notes: Option<String>,
    /// Hold uploads until no ink has been saved for this long. 0 never holds.
    #[serde(default = "quiet_minutes")]
    quiet_minutes: u32,
    #[serde(default = "interval_seconds")]
    interval_seconds: u64,
    /// Subfolder of `folder` that marks a document as answered.
    #[serde(default = "done_folder")]
    done_folder: String,
    /// Extra environment variables for `on_notes`.
    #[serde(default)]
    env: BTreeMap<String, String>,
    /// Point at a copy of the store instead of a tablet.
    local_root: Option<String>,
    /// `watch` leaves at least this long between restarts of the tablet's interface.
    #[serde(default = "restart_gap_minutes")]
    restart_gap_minutes: u32,
    /// Collect every document under `folder` where it lies, instead of from
    /// `done_folder`. A document is read once its ink has been quiet.
    #[serde(default)]
    in_place: bool,
    /// The project's git repository; its latest commits are shown on the wiki.
    repo: Option<String>,
    /// Sent documents that stay in `folder`: they are read where they lie, and
    /// sent again if they are moved or deleted.
    #[serde(default)]
    keep: Vec<String>,
    /// What the files and folders in `dir` are for, in the owner's words, for
    /// whoever works there. Printed by `layout`.
    #[serde(default)]
    layout: BTreeMap<String, String>,
}

fn restart_gap_minutes() -> u32 {
    5
}

fn quiet_minutes() -> u32 {
    5
}

fn interval_seconds() -> u64 {
    60
}

fn done_folder() -> String {
    "done".into()
}

#[derive(Default, Serialize, Deserialize)]
struct State {
    /// outbox file name -> document id
    sent: BTreeMap<String, String>,
    /// document id -> hash of the ink last delivered from `done`
    #[serde(default)]
    done: BTreeMap<String, String>,
    /// Something was added that the tablet's interface has not loaded yet.
    #[serde(default)]
    restart_pending: bool,
    #[serde(default)]
    wiki: wiki::Wiki,
}

fn expand(path: &str) -> PathBuf {
    match (path.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => Path::new(&home).join(rest),
        _ => path.into(),
    }
}

fn now_ms() -> String {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis().to_string()
}

/// Every metadata file on the tablet, keyed by document id.
fn library(tablet: &Tablet) -> Result<BTreeMap<String, Value>> {
    let raw = tablet.read(
        // With no matches the pattern stays as written, so check that `f` exists.
        r#"for f in *.metadata; do [ -e "$f" ] || continue; printf '\036%s\037' "${f%.metadata}"; cat "$f" || exit 1; done"#,
    )?;
    let mut docs = BTreeMap::new();
    for record in String::from_utf8(raw)?.split('\u{1e}').skip(1) {
        let (id, body) = record.split_once('\u{1f}').context("bad listing")?;
        // Ids end up in shell commands.
        if uuid::Uuid::parse_str(id).is_err() {
            continue;
        }
        let meta: Value = serde_json::from_str(body).with_context(|| format!("metadata {id}"))?;
        if meta["deleted"] != true {
            docs.insert(id.to_string(), meta);
        }
    }
    Ok(docs)
}

fn find_folder(docs: &BTreeMap<String, Value>, path: &str) -> Result<Option<String>> {
    let mut parent = String::new();
    for name in path.split('/') {
        let hits: Vec<_> = docs.iter()
            .filter(|(_, m)| m["type"] == "CollectionType" && m["parent"] == parent.as_str() && m["visibleName"] == name)
            .collect();
        match hits.as_slice() {
            [] => return Ok(None),
            [(id, _)] => parent = id.to_string(),
            _ => bail!("more than one folder called `{name}`; rename one"),
        }
    }
    Ok(Some(parent))
}

/// The names of the folders from `root` down to `meta`, or None if it is elsewhere.
fn below(docs: &BTreeMap<String, Value>, meta: &Value, root: &str) -> Option<Vec<String>> {
    let mut names = Vec::new();
    let mut parent = meta["parent"].as_str()?;
    // The limit stops a loop of parents.
    for _ in 0..32 {
        if parent == root {
            names.reverse();
            return Some(names);
        }
        let folder = docs.get(parent)?;
        names.push(folder["visibleName"].as_str()?.to_string());
        parent = folder["parent"].as_str()?;
    }
    None
}

fn metadata(kind: &str, name: &str, parent: &str) -> Value {
    json!({"createdTime": now_ms(), "lastModified": now_ms(), "parent": parent,
           "pinned": false, "type": kind, "visibleName": name})
}

fn upload(tablet: &Tablet, id: &str, meta: &Value, content: &Value, pdf: Option<&Path>) -> Result<()> {
    let staging = std::env::temp_dir().join(format!("rmsync-{id}"));
    fs::create_dir(&staging)?;
    let result = (|| {
        fs::write(staging.join(format!("{id}.metadata")), meta.to_string())?;
        fs::write(staging.join(format!("{id}.content")), content.to_string())?;
        if let Some(pdf) = pdf {
            fs::copy(pdf, staging.join(format!("{id}.pdf")))?;
        }
        tablet.send(&staging, id)
    })();
    fs::remove_dir_all(&staging)?;
    result
}

fn save(path: &Path, state: &State) -> Result<()> {
    fs::write(path, serde_json::to_vec_pretty(state)?)?;
    Ok(())
}

/// Makes sure the synced folder and its done subfolder exist.
/// Returns the folder's id.
fn ensure_folders(tablet: &Tablet, config: &Config, dir: &Path, state: &mut State, dry: bool) -> Result<String> {
    let docs = library(tablet)?;
    let mut create = |name: &str, parent: &str| -> Result<String> {
        let id = uuid::Uuid::new_v4().to_string();
        println!("create folder {name}");
        if !dry {
            upload(tablet, &id, &metadata("CollectionType", name, parent), &json!({}), None)?;
            state.restart_pending = true;
            save(&dir.join(".state.json"), state)?;
        }
        Ok(id)
    };
    let folder = match find_folder(&docs, &config.folder)? {
        Some(id) => id,
        None if config.folder.contains('/') => bail!("create `{}` on the tablet first", config.folder),
        None => create(&config.folder, "")?,
    };
    if !config.in_place && find_folder(&docs, &format!("{}/{}", config.folder, config.done_folder))?.is_none() {
        create(&config.done_folder, &folder)?;
    }
    Ok(folder)
}

/// Whether ink was saved recently enough that a restart could interrupt writing.
fn writing(tablet: &Tablet, minutes: u32) -> Result<bool> {
    if minutes == 0 {
        return Ok(false);
    }
    let recent = tablet.read(&format!("find . -name '*.rm' -mmin -{minutes}"))?;
    Ok(!recent.is_empty())
}

/// Sends new PDFs from the outbox. Never changes or removes anything already there.
fn push(tablet: &Tablet, folder: &str, dir: &Path, state: &mut State, dry: bool) -> Result<()> {
    let mut new = Vec::new();
    for entry in fs::read_dir(dir.join("outbox"))? {
        let path = entry?.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
        let is_pdf = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
        if is_pdf && !name.starts_with('.') && !state.sent.contains_key(&name) {
            new.push((name, path));
        }
    }
    for (name, path) in new {
        if !fs::read(&path)?.starts_with(b"%PDF") {
            eprintln!("skipping {name}: not a PDF");
            continue;
        }
        println!("send {name}");
        if dry {
            continue;
        }
        let id = uuid::Uuid::new_v4().to_string();
        let title = path.file_stem().and_then(|s| s.to_str()).unwrap_or("untitled");
        upload(tablet, &id, &metadata("DocumentType", title, folder), &json!({"fileType": "pdf"}), Some(&path))?;
        state.sent.insert(name, id);
        state.restart_pending = true;
        save(&dir.join(".state.json"), state)?;
    }
    Ok(())
}

/// Swaps the PDF under documents that were sent earlier and have no handwriting.
/// A refusal is left in `replace/NAME.refused` for whoever asked.
fn replace(tablet: &Tablet, dir: &Path, state: &mut State, dry: bool) -> Result<()> {
    let Ok(entries) = fs::read_dir(dir.join("replace")) else { return Ok(()) };
    for entry in entries {
        let path = entry?.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
        if name.starts_with('.') || !name.to_ascii_lowercase().ends_with(".pdf") {
            continue;
        }
        // Not delivered yet: the first copy goes out, then this one replaces it.
        let Some(id) = state.sent.get(&name) else { continue };
        let id = uuid::Uuid::parse_str(id)?.to_string();
        println!("replace {name}");
        if dry {
            continue;
        }
        let size = fs::metadata(&path)?.len();
        // Ink may be cleared only if it is exactly what the caller has read.
        let flag = dir.join("replace").join(format!("{name}.clear"));
        let mut aside = String::new();
        if let Ok(read) = fs::read_to_string(&flag) {
            if let Some(current) = ink_hash(tablet, &id)? {
                if current != read.trim() {
                    // Newer writing: wait for the caller to read it and ask again.
                    continue;
                }
                let kept = format!("../cleared-ink/{id}-{}", now_ms());
                aside = format!("mkdir -p {kept} && mv {id}/*.rm {kept}/ && ");
            }
        }
        let blocked = if aside.is_empty() { "true" } else { "false" };
        let script = format!(
            "if [ ! -f {id}.metadata ] || grep -Eq '\"parent\": *\"trash\"|\"deleted\": *true' {id}.metadata; then echo gone; \
             elif {blocked} && ls {id}/*.rm >/dev/null 2>&1; then echo ink; \
             else cat > {id}.pdf.part && [ $(wc -c < {id}.pdf.part) -eq {size} ] && {aside}mv {id}.pdf.part {id}.pdf && rm -rf {id}.thumbnails && echo replaced; fi"
        );
        match tablet.pipe(&script, &path)?.as_str() {
            "replaced" => {
                state.restart_pending = true;
                save(&dir.join(".state.json"), state)?;
            }
            reason @ ("gone" | "ink") => {
                println!("cannot replace {name}: {reason}");
                fs::write(dir.join("replace").join(format!("{name}.refused")), reason)?;
            }
            other => bail!("replacing {name}: unexpected reply `{other}`"),
        }
        fs::remove_file(&path)?;
        let _ = fs::remove_file(&flag);
    }
    Ok(())
}

/// (page id, index of the PDF page underneath, if any)
fn pages(content: &Value) -> Vec<(String, Option<usize>)> {
    if let Some(list) = content["cPages"]["pages"].as_array() {
        list.iter()
            .filter(|p| p.get("deleted").is_none())
            .filter_map(|p| Some((p["id"].as_str()?.to_string(), p["redir"]["value"].as_u64().map(|n| n as usize))))
            .collect()
    } else {
        let map = content["redirectionPageMap"].as_array();
        content["pages"].as_array().into_iter().flatten().enumerate()
            .filter_map(|(i, p)| {
                let under = match map {
                    Some(m) => m.get(i).and_then(Value::as_i64).and_then(|n| usize::try_from(n).ok()),
                    None => Some(i),
                };
                Some((p.as_str()?.to_string(), under))
            })
            .collect()
    }
}

/// A fingerprint of the handwriting on a document, or None if it has none.
fn ink_hash(tablet: &Tablet, id: &str) -> Result<Option<String>> {
    let listing = tablet.read(&format!("[ ! -d {id} ] || find {id} -name '*.rm' -exec md5sum {{}} + 2>/dev/null || find {id} -name '*.rm' -exec md5 -r {{}} +"))?;
    let mut lines: Vec<&[u8]> = listing.split(|&b| b == b'\n').filter(|l| !l.is_empty()).collect();
    lines.sort();
    Ok((!lines.is_empty()).then(|| format!("{:x}", Sha256::digest(lines.join(&b'\n')))))
}

/// Renders annotated pages of one document. Returns false if there is nothing
/// new to deliver: the ink is unchanged, or there is no handwriting. Notes from
/// an earlier delivery are removed once the handwriting is gone.
fn export(tablet: &Tablet, id: &str, title: &str, dir: &Path, state: &mut State) -> Result<bool> {
    let hash = ink_hash(tablet, id)?;
    let out = dir.join("notes").join(id);
    let Some(hash) = hash else {
        if out.exists() {
            fs::remove_dir_all(&out)?;
        }
        state.done.remove(id);
        return Ok(false);
    };
    if state.done.get(id) == Some(&hash) {
        return Ok(false);
    }
    let raw = dir.join(".raw").join(id);
    if raw.exists() {
        fs::remove_dir_all(&raw)?;
    }
    fs::create_dir_all(&raw)?;
    tablet.fetch(&format!("tar -cf - {id} {id}.content $(ls {id}.pdf 2>/dev/null)"), &raw)?;
    let content: Value = serde_json::from_slice(&fs::read(raw.join(format!("{id}.content")))?)?;
    let pdf = raw.join(format!("{id}.pdf"));

    if out.exists() {
        fs::remove_dir_all(&out)?;
    }
    fs::create_dir_all(&out)?;
    let mut annotated = Vec::new();
    for (index, (page, under)) in pages(&content).into_iter().enumerate() {
        let Ok(data) = fs::read(raw.join(id).join(format!("{page}.rm"))) else { continue };
        let strokes = ink::parse(&data).with_context(|| format!("{title} page {}", index + 1))?;
        // Eraser strokes and strokes without points leave no mark.
        if strokes.iter().all(|s| matches!(s.tool, 6 | 8) || s.points.is_empty()) {
            continue;
        }
        let file = format!("page-{:03}.png", index + 1);
        let under = under.filter(|_| pdf.exists()).map(|n| (pdf.as_path(), n));
        render::page(&strokes, under, &out.join(&file))?;
        annotated.push(file);
    }
    if annotated.is_empty() {
        fs::remove_dir_all(&out)?;
        state.done.insert(id.to_string(), hash);
        return Ok(false);
    }
    let source = state.sent.iter().find(|(_, v)| *v == id).map(|(k, _)| k.clone());
    // Written last: its presence means the pages are complete.
    fs::write(out.join("manifest.json"), serde_json::to_vec_pretty(
        &json!({"title": title, "source": source, "pages": annotated, "updated": now_ms(), "ink": hash}))?)?;
    state.done.insert(id.to_string(), hash);
    Ok(true)
}

/// Delivers one document's handwriting, if any is new. `inside` is where an
/// in-place document lies.
fn take(tablet: &Tablet, config: &Config, dir: &Path, state: &mut State, id: &str, title: &str, inside: Option<Vec<String>>) -> Result<()> {
    // Half-written pages wait for the writer to stop.
    let kept = state.sent.iter().any(|(name, sent)| sent == id && config.keep.contains(name));
    if (inside.is_some() || kept) && config.quiet_minutes > 0 {
        let recent = format!("[ ! -d {id} ] || find {id} -name '*.rm' -mmin -{}", config.quiet_minutes);
        if !tablet.read(&recent)?.is_empty() {
            return Ok(());
        }
    }
    match export(tablet, id, title, dir, state) {
        Ok(false) => {}
        Ok(true) => {
            let out = dir.join("notes").join(id);
            println!("notes: {title} -> {}", out.display());
            if let Some(inside) = inside {
                let path = out.join("manifest.json");
                let mut manifest: Value = serde_json::from_slice(&fs::read(&path)?)?;
                manifest["folder"] = inside.join("/").into();
                fs::write(&path, serde_json::to_vec_pretty(&manifest)?)?;
            }
            if let Some(hook) = &config.on_notes {
                // Forget the delivery if the hook fails, so it runs again.
                match Command::new(expand(hook)).arg(&out).envs(&config.env).status() {
                    Ok(status) if status.success() => {}
                    other => {
                        eprintln!("on_notes failed, will retry: {other:?}");
                        state.done.remove(id);
                    }
                }
            }
            save(&dir.join(".state.json"), state)?;
        }
        Err(e) => eprintln!("{title}: {e:#}"),
    }
    Ok(())
}

/// Reads the kept documents, and forgets any that left the folder so that the
/// next delivery sends it again.
fn kept(tablet: &Tablet, config: &Config, dir: &Path, state: &mut State) -> Result<()> {
    if config.keep.is_empty() {
        return Ok(());
    }
    let docs = library(tablet)?;
    let Some(folder) = find_folder(&docs, &config.folder)? else { return Ok(()) };
    for name in &config.keep {
        let Some(id) = state.sent.get(name).cloned() else { continue };
        match docs.get(&id) {
            Some(meta) if meta["parent"] == folder.as_str() => {
                let title = meta["visibleName"].as_str().unwrap_or("untitled");
                take(tablet, config, dir, state, &id, title, None)?;
            }
            _ => {
                state.sent.remove(name);
                let _ = fs::remove_file(dir.join("replace").join(name));
                let _ = fs::remove_file(dir.join("replace").join(format!("{name}.clear")));
                save(&dir.join(".state.json"), state)?;
            }
        }
    }
    Ok(())
}

fn pull(tablet: &Tablet, config: &Config, dir: &Path, state: &mut State, dry: bool) -> Result<()> {
    let docs = library(tablet)?;
    let path = match config.in_place {
        true => config.folder.clone(),
        false => format!("{}/{}", config.folder, config.done_folder),
    };
    let Some(folder) = find_folder(&docs, &path)? else {
        println!("folder {path} is not on the tablet yet");
        return Ok(());
    };
    for (id, meta) in &docs {
        // The wiki is read by its own rules.
        if meta["type"] != "DocumentType" || state.sent.get(wiki::NAME) == Some(id) {
            continue;
        }
        // The folders between `folder` and the document.
        let Some(inside) = below(&docs, meta, &folder) else { continue };
        if !config.in_place && !inside.is_empty() {
            continue;
        }
        let title = meta["visibleName"].as_str().unwrap_or("untitled");
        if dry {
            println!("done: {title}");
            continue;
        }
        // Half-written pages wait for the writer to stop.
        take(tablet, config, dir, state, id, title, config.in_place.then_some(inside))?;
    }
    save(&dir.join(".state.json"), state)
}

/// One config's directory, key and state, loaded for a pass.
struct Project<'a> {
    config: &'a Config,
    dir: PathBuf,
    key: PathBuf,
    local: Option<PathBuf>,
    state: State,
}

impl<'a> Project<'a> {
    fn open(config: &'a Config) -> Result<Self> {
        let dir = expand(&config.dir);
        fs::create_dir_all(dir.join("outbox"))?;
        let state = match fs::read(dir.join(".state.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => State::default(),
            Err(e) => return Err(e.into()),
        };
        let key = expand(&config.key);
        let local = config.local_root.as_deref().map(expand);
        Ok(Project { config, dir, key, local, state })
    }

    fn parts(&mut self) -> (Tablet<'_>, &Config, &Path, &mut State) {
        let tablet = Tablet { host: self.config.host.as_deref(), key: &self.key, local_root: self.local.as_deref() };
        (tablet, self.config, &self.dir, &mut self.state)
    }

    fn collect(&mut self, dry: bool) -> Result<()> {
        let (tablet, config, dir, state) = self.parts();
        pull(&tablet, config, dir, state, dry)?;
        if !dry {
            kept(&tablet, config, dir, state)?;
        }
        // A broken wiki must not stop the project's documents.
        if !dry {
            if let Err(e) = wiki::refresh(&tablet, config, dir, state) {
                eprintln!("wiki: {e:#}");
            }
        }
        Ok(())
    }

    /// Sends and replaces. The caller restarts the interface.
    fn deliver(&mut self, dry: bool) -> Result<()> {
        let (tablet, config, dir, state) = self.parts();
        let folder = ensure_folders(&tablet, config, dir, state, dry)?;
        push(&tablet, &folder, dir, state, dry)?;
        replace(&tablet, dir, state, dry)
    }

    /// Whether anything is waiting to reach the tablet.
    fn queued(&self) -> bool {
        let has = |sub: &str, wanted: &dyn Fn(&str) -> bool| {
            fs::read_dir(self.dir.join(sub)).into_iter().flatten().flatten()
                .filter_map(|e| e.file_name().into_string().ok())
                .any(|n| !n.starts_with('.') && n.to_ascii_lowercase().ends_with(".pdf") && wanted(&n))
        };
        self.state.restart_pending
            || has("outbox", &|n| !self.state.sent.contains_key(n))
            || has("replace", &|n| self.state.sent.contains_key(n))
    }

    /// Call only after a successful restart, or none was needed.
    fn restarted(&mut self) -> Result<()> {
        self.state.restart_pending = false;
        save(&self.dir.join(".state.json"), &self.state)
    }
}

fn sync(config: &Config, dry: bool) -> Result<()> {
    let mut project = Project::open(config)?;
    // Pull first: creating or sending restarts the tablet's interface.
    project.collect(dry)?;
    // A dry run says what is pending, then whether it would wait.
    let busy = writing(&project.parts().0, config.quiet_minutes)?;
    if busy && !dry {
        println!("tablet in use: holding uploads");
        return Ok(());
    }
    if busy {
        println!("tablet in use: a real run would hold uploads");
    }
    let delivered = project.deliver(dry);
    // Even if a later upload failed, so earlier ones show up. Stays pending
    // until it succeeds, in case the tablet drops off first.
    if !dry && project.state.restart_pending {
        project.parts().0.restart_ui()?;
        project.restarted()?;
        watch::record_restart(config)?;
    }
    delivered
}

const USAGE: &str = "usage: remarkable-sync [--config FILE] COMMAND

  ask FILE.pdf          queue a PDF for the tablet
  answer NAME [--wait]  print the answer to NAME; exit 2 if there is none yet
  sync [--dry-run]      sync with the tablet once
  sync --watch          sync repeatedly
  watch [DIR]           sync every config in DIR repeatedly, as one process
  status                show whether `watch` is running and what it last reached
  replace NAME FILE.pdf queue a new PDF for a sent document with no handwriting
  replace --clear INK NAME FILE.pdf
                        same, also setting aside handwriting whose manifest `ink` is INK
  layout                print what the config's directory holds
  wiki                  give this project a wiki: prints the wiki.md to keep up to date
  requests [--wait]     print requests written on the wiki; exit 2 if none are open
  requests done ID TEXT close one; TEXT is shown beside it on the wiki
  help                  show this help and the guide for agents

The config is --config, else $REMARKABLE_SYNC_CONFIG, else
~/.config/remarkable-sync/config.yaml. Relative paths in it start at its directory.
";

const GUIDE: &str = include_str!("../AGENT_GUIDE.md");

fn load(path: Option<String>) -> Result<Config> {
    let path = path
        .or_else(|| std::env::var("REMARKABLE_SYNC_CONFIG").ok())
        .unwrap_or_else(|| "~/.config/remarkable-sync/config.yaml".into());
    let path = std::path::absolute(expand(&path))?;
    let bytes = fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
    let mut config: Config = serde_yaml_ng::from_slice(&bytes)?;
    let base = path.parent().context("config has no directory")?;
    let resolve = |p: &str| base.join(expand(p)).to_string_lossy().into_owned();
    config.dir = resolve(&config.dir);
    config.on_notes = config.on_notes.as_deref().map(resolve);
    config.local_root = config.local_root.as_deref().map(resolve);
    config.repo = config.repo.as_deref().map(resolve);
    if !config.key.is_empty() {
        config.key = resolve(&config.key);
    }
    Ok(config)
}

/// What a config's directory holds: the parts this tool makes, then the owner's.
fn layout(config: &Config) {
    println!("tablet folder: {}\ndirectory: {}", config.folder, config.dir);
    println!("  outbox/  PDFs queued for the tablet\n  notes/   what was written on them");
    for (path, purpose) in &config.layout {
        println!("  {path}  {}", purpose.trim().replace('\n', "\n      "));
    }
}

/// Copies a PDF into the outbox under its own name.
fn ask(config: &Config, file: &Path) -> Result<()> {
    let name = file.file_name().and_then(|n| n.to_str()).context("not a file name")?;
    if name.starts_with('.') || !file.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
        bail!("{name}: the name must end in .pdf and not start with a dot");
    }
    let data = fs::read(file).with_context(|| format!("reading {}", file.display()))?;
    if !data.starts_with(b"%PDF") {
        bail!("{name}: not a PDF");
    }
    let outbox = Path::new(&config.dir).join("outbox");
    fs::create_dir_all(&outbox)?;
    let part = outbox.join(format!(".{name}.{}", std::process::id()));
    fs::write(&part, data)?;
    // A hard link, unlike a rename, refuses to replace an earlier question.
    let linked = fs::hard_link(&part, outbox.join(name));
    fs::remove_file(&part)?;
    linked.with_context(|| format!("queueing {name} (a name can only be used once)"))?;
    println!("queued {name}");
    if !config.layout.is_empty() {
        println!("this directory has a described layout: see `remarkable-sync layout` with the same config");
    }
    Ok(())
}

/// Queues `file` to replace the PDF sent as `name`. The latest request wins.
/// The page count must match the original's.
fn queue_replacement(config: &Config, name: &str, file: &Path, clear: Option<&str>) -> Result<()> {
    let dir = Path::new(&config.dir);
    if Path::new(name).file_name().and_then(|n| n.to_str()) != Some(name) || !dir.join("outbox").join(name).exists() {
        bail!("nothing called {name} was asked");
    }
    let data = fs::read(file).with_context(|| format!("reading {}", file.display()))?;
    if !data.starts_with(b"%PDF") {
        bail!("{}: not a PDF", file.display());
    }
    let queue = dir.join("replace");
    fs::create_dir_all(&queue)?;
    let part = queue.join(format!(".{name}.{}", std::process::id()));
    fs::write(&part, data)?;
    let _ = fs::remove_file(queue.join(format!("{name}.refused")));
    match clear {
        Some(ink) => fs::write(queue.join(format!("{name}.clear")), ink)?,
        None => drop(fs::remove_file(queue.join(format!("{name}.clear")))),
    }
    fs::rename(&part, queue.join(name))?;
    println!("queued replacement for {name}");
    Ok(())
}

/// The notes directory answering `name`, once it is complete.
fn find_answer(config: &Config, name: &str) -> Result<Option<PathBuf>> {
    let dir = Path::new(&config.dir);
    if !dir.join("outbox").join(name).exists() {
        bail!("nothing called {name} was asked");
    }
    let Ok(entries) = fs::read_dir(dir.join("notes")) else { return Ok(None) };
    for entry in entries {
        let notes = entry?.path();
        // A manifest still being written is not an answer yet.
        let Ok(bytes) = fs::read(notes.join("manifest.json")) else { continue };
        let Ok(manifest) = serde_json::from_slice::<Value>(&bytes) else { continue };
        let ready = config.on_notes.is_none() || notes.join("answer.md").exists();
        if manifest["source"] == name && ready {
            return Ok(Some(notes));
        }
    }
    Ok(None)
}

fn answer(config: &Config, name: &str, wait: bool) -> Result<()> {
    loop {
        if let Some(notes) = find_answer(config, name)? {
            println!("{}", notes.display());
            if let Ok(text) = fs::read_to_string(notes.join("answer.md")) {
                println!("\n{text}");
            }
            return Ok(());
        }
        if !wait {
            eprintln!("no answer yet");
            std::process::exit(2);
        }
        std::thread::sleep(Duration::from_secs(30));
    }
}

fn run_sync(config: &Config, dry: bool, watch: bool) -> Result<()> {
    loop {
        let pass = watch::lock("sync.lock")?;
        let result = sync(config, dry);
        drop(pass);
        match result {
            Err(e) if watch => eprintln!("{e:#}"),
            other => other?,
        }
        if !watch {
            return Ok(());
        }
        std::thread::sleep(Duration::from_secs(config.interval_seconds));
    }
}

fn main() -> Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut path = None;
    if args.first().is_some_and(|a| a == "--config") {
        if args.len() < 2 {
            bail!("--config needs a path");
        }
        path = args.drain(..2).nth(1);
    }
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        [] | ["help" | "--help" | "-h"] | [_, "--help" | "-h"] => print!("{USAGE}\n{GUIDE}"),
        ["ask", file] => ask(&load(path)?, Path::new(file))?,
        ["answer", name] => answer(&load(path)?, name, false)?,
        ["answer", name, "--wait"] => answer(&load(path)?, name, true)?,
        ["sync"] => run_sync(&load(path)?, false, false)?,
        ["sync", "--dry-run"] => run_sync(&load(path)?, true, false)?,
        ["sync", "--watch"] => run_sync(&load(path)?, false, true)?,
        ["replace", name, file] => queue_replacement(&load(path)?, name, Path::new(file), None)?,
        ["replace", "--clear", ink, name, file] => queue_replacement(&load(path)?, name, Path::new(file), Some(ink))?,
        ["layout"] => layout(&load(path)?),
        ["wiki"] => wiki::init(&load(path)?)?,
        ["requests"] => wiki::open_requests(&load(path)?, false)?,
        ["requests", "--wait"] => wiki::open_requests(&load(path)?, true)?,
        ["requests", "done", id, reply] => wiki::close(&load(path)?, id, reply)?,
        ["watch"] => watch::run(None)?,
        ["watch", dir] => watch::run(Some(dir))?,
        ["status"] => watch::status()?,
        _ => bail!("unrecognised command\n\n{USAGE}"),
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/main.rs"]
mod tests;

#[cfg(test)]
#[path = "../tests/common/fixtures.rs"]
mod fixtures;
