//! A standing `wiki` document per project: what waits on the owner, what is going
//! on, and room to write requests. It exists where the config's `dir` has a
//! `wiki.md`, and is redrawn whenever what it says changes.
use crate::{below, export, expand, find_folder, library, now_ms, save, tablet::Tablet, Config, State};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, path::{Path, PathBuf}, process::Command, time::{Duration, UNIX_EPOCH}};

pub const NAME: &str = "wiki.pdf";
const TEMPLATE: &str = include_str!("wiki.typ");
const STARTER: &str = "## Decisions waiting on you\n\n## Priorities\n\n## Working on\n\n## Recently done\n";

/// What the watcher remembers about one project's wiki.
#[derive(Default, Serialize, Deserialize)]
pub struct Wiki {
    /// Of what the newest drawing says.
    digest: String,
    /// The request read from ink that is still on the tablet.
    #[serde(default)]
    inked: Option<String>,
    /// The ink that may be cleared: all of it has been saved as a request.
    #[serde(default)]
    read: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Request {
    received: String,
    /// "open" or "done"
    status: String,
    #[serde(default)]
    reply: String,
}

fn when(millis: u128) -> String {
    let secs = (millis / 1000).to_string();
    // BSD takes -r SECONDS, GNU takes -d @SECONDS.
    let format = "+%b %-d, %H:%M";
    let run = |args: &[&str]| Command::new("date").args(args).output().ok().filter(|o| o.status.success());
    run(&["-r", &secs, format]).or_else(|| run(&["-d", &format!("@{secs}"), format]))
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

/// `## Heading` sections of `- item` or plain lines.
fn sections(text: &str) -> Vec<(String, Vec<String>)> {
    let mut all: Vec<(String, Vec<String>)> = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(title) = line.strip_prefix('#') {
            all.push((title.trim_start_matches('#').trim().to_string(), Vec::new()));
        } else if let Some((_, items)) = all.last_mut() {
            items.push(line.strip_prefix("- ").unwrap_or(line).to_string());
        }
    }
    all
}

/// The handwriting in a transcription, without its page headings.
fn gist(answer: &str) -> String {
    let words: Vec<&str> = answer.lines().map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .flat_map(str::split_whitespace).collect();
    let text = words.join(" ");
    match text.char_indices().nth(160) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text,
    }
}

/// Requests under `dir`, oldest first: (id, request, what was written).
fn requests(dir: &Path) -> Vec<(String, Request, String)> {
    let mut all: Vec<_> = fs::read_dir(dir.join("requests")).into_iter().flatten().flatten().filter_map(|e| {
        let id = e.file_name().into_string().ok()?;
        let request = serde_json::from_slice(&fs::read(e.path().join("request.json")).ok()?).ok()?;
        let text = fs::read_to_string(e.path().join("answer.md")).map(|a| gist(&a)).unwrap_or_default();
        Some((id, request, text))
    }).collect();
    all.sort_by(|a, b| a.0.cmp(&b.0));
    all
}

fn write_request(dir: &Path, id: &str, request: &Request) -> Result<()> {
    fs::write(dir.join("requests").join(id).join("request.json"), serde_json::to_vec_pretty(request)?)?;
    Ok(())
}

/// Saves the handwriting on the wiki as a request, once it has been still for a while.
fn read_request(tablet: &Tablet, config: &Config, dir: &Path, id: &str, state: &mut State) -> Result<()> {
    if config.quiet_minutes > 0 {
        let recent = format!("[ ! -d {id} ] || find {id} -name '*.rm' -mmin -{}", config.quiet_minutes);
        if !tablet.read(&recent)?.is_empty() {
            return Ok(());
        }
    }
    if !export(tablet, id, "wiki", dir, state)? {
        return Ok(());
    }
    let notes = dir.join("notes").join(id);
    let manifest: Value = serde_json::from_slice(&fs::read(notes.join("manifest.json"))?)?;
    if let Some(hook) = &config.on_notes {
        if !Command::new(expand(hook)).arg(&notes).envs(&config.env).status().is_ok_and(|s| s.success()) {
            state.done.remove(id);
            bail!("on_notes failed on the wiki, will retry");
        }
    }
    // Ink still on the tablet is read again in full, so it is the same request.
    let entry = state.wiki.inked.clone().unwrap_or_else(now_ms);
    let out = dir.join("requests").join(&entry);
    fs::create_dir_all(&out)?;
    for file in fs::read_dir(&notes)? {
        let file = file?;
        fs::copy(file.path(), out.join(file.file_name()))?;
    }
    write_request(dir, &entry, &Request { received: entry.clone(), status: "open".into(), reply: String::new() })?;
    println!("request: {}", out.display());
    state.wiki.inked = Some(entry);
    state.wiki.read = manifest["ink"].as_str().map(String::from);
    save(&dir.join(".state.json"), state)
}

/// Everything the wiki says, apart from when it was drawn.
fn content(config: &Config, dir: &Path, state: &State, docs: &BTreeMap<String, Value>, folder: &str) -> Result<Value> {
    let notes = dir.join("wiki.md");
    let changed = fs::metadata(&notes)?.modified()?.duration_since(UNIX_EPOCH)?.as_millis();
    let text = fs::read_to_string(&notes)?;
    // Documents still sitting in the folder have not been answered. Read in place,
    // they never leave, so nothing can be said to be waiting.
    let mut waiting: Vec<(u128, &str)> = docs.iter()
        .filter(|_| !config.in_place)
        .filter(|(id, m)| m["type"] == "DocumentType" && state.sent.values().any(|v| v == *id))
        // The wiki and kept documents are not questions.
        .filter(|(id, _)| !config.keep.iter().map(String::as_str).chain([NAME])
            .any(|name| state.sent.get(name) == Some(*id)))
        .filter(|(_, m)| below(docs, m, folder).is_some_and(|inside| inside.is_empty()))
        .map(|(_, m)| {
            let sent = m["createdTime"].as_str().or(m["lastModified"].as_str()).and_then(|s| s.parse().ok()).unwrap_or(0);
            (sent, m["visibleName"].as_str().unwrap_or("untitled"))
        }).collect();
    waiting.sort();
    let commits: Vec<String> = config.repo.as_deref().and_then(|repo| {
        let out = Command::new("git").arg("-C").arg(expand(repo)).args(["log", "-6", "--format=%s"]).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).lines().map(String::from).collect())
    }).unwrap_or_default();
    let requests: Vec<Value> = requests(dir).into_iter().rev().take(8).map(|(_, r, text)| {
        let at = r.received.parse().map(when).unwrap_or_default();
        json!({"when": at, "done": r.status == "done", "reply": r.reply,
               "text": if text.is_empty() { "(handwritten)".into() } else { text }})
    }).collect();
    Ok(json!({
        "project": config.folder.rsplit('/').next().unwrap_or_default(),
        "waiting": waiting.iter().map(|(t, name)| json!({"name": name, "sent": when(*t)})).collect::<Vec<_>>(),
        "sections": sections(&text).into_iter().filter(|(_, items)| !items.is_empty())
            .map(|(title, items)| json!({"title": title, "items": items})).collect::<Vec<_>>(),
        "notes_updated": when(changed),
        "commits": commits,
        "requests": requests,
        "layout": config.layout.iter()
            .map(|(path, purpose)| json!({"path": path, "purpose": purpose.trim()})).collect::<Vec<_>>(),
    }))
}

fn draw(content: &Value, out: &Path) -> Result<()> {
    let work = std::env::temp_dir().join(format!("rmsync-wiki-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&work)?;
    let result = (|| {
        let mut data = content.clone();
        data["drawn"] = when(now_ms().parse()?).into();
        fs::write(work.join("data.json"), data.to_string())?;
        fs::write(work.join("wiki.typ"), TEMPLATE)?;
        let status = Command::new("typst").arg("compile").arg(work.join("wiki.typ")).arg(work.join("out.pdf"))
            .status().context("running typst")?;
        if !status.success() {
            bail!("typst failed");
        }
        fs::create_dir_all(out.parent().context("no parent")?)?;
        fs::copy(work.join("out.pdf"), out)?;
        Ok(())
    })();
    fs::remove_dir_all(&work)?;
    result
}

/// Reads requests off the wiki, then queues a new drawing if what it says changed.
pub fn refresh(tablet: &Tablet, config: &Config, dir: &Path, state: &mut State) -> Result<()> {
    if !dir.join("wiki.md").exists() {
        return Ok(());
    }
    let docs = library(tablet)?;
    let Some(folder) = find_folder(&docs, &config.folder)? else { return Ok(()) };
    let sent = state.sent.get(NAME).cloned();
    // Deleted or moved out of the folder: forget it and send a fresh one.
    let gone = sent.as_ref().is_some_and(|id| {
        docs.get(id).is_none_or(|m| m["parent"] != folder.as_str())
    });
    if gone {
        state.sent.remove(NAME);
        let _ = fs::remove_file(dir.join("replace").join(NAME));
        let _ = fs::remove_file(dir.join("replace").join(format!("{NAME}.clear")));
        state.wiki = Wiki::default();
        let _ = fs::remove_file(dir.join("outbox").join(NAME));
    } else if let Some(id) = &sent {
        read_request(tablet, config, dir, id, state)?;
    }
    let outbox = dir.join("outbox").join(NAME);
    // Not delivered yet.
    if !state.sent.contains_key(NAME) && outbox.exists() {
        return Ok(());
    }
    // The replacement that was queued has landed, taking the ink with it.
    let queued = dir.join("replace").join(NAME);
    if state.wiki.read.is_none() && !queued.exists() {
        state.wiki.inked = None;
    }
    // Refused for having ink: clear what has been dealt with (say, writing that was
    // then erased) and draw again. Ink that has not been read does not match, and waits.
    let refused = dir.join("replace").join(format!("{NAME}.refused"));
    if refused.exists() {
        fs::remove_file(&refused)?;
        state.wiki.digest.clear();
        state.wiki.read = state.sent.get(NAME).and_then(|id| state.done.get(id)).cloned();
    }
    let content = content(config, dir, state, &docs, &folder)?;
    // The layout of the page counts too, so a new drawing of it is sent.
    let digest = format!("{:x}", Sha256::digest(format!("{content}{TEMPLATE}")));
    if digest == state.wiki.digest && state.wiki.read.is_none() {
        return Ok(());
    }
    if state.sent.contains_key(NAME) {
        let part = dir.join("replace").join(format!(".{NAME}"));
        draw(&content, &part)?;
        if let Some(ink) = state.wiki.read.take() {
            fs::write(dir.join("replace").join(format!("{NAME}.clear")), ink)?;
        }
        fs::rename(&part, &queued)?;
    } else {
        draw(&content, &outbox)?;
    }
    state.wiki.digest = digest;
    save(&dir.join(".state.json"), state)
}

/// Turns the wiki on for a project by writing a `wiki.md` to fill in.
pub fn init(config: &Config) -> Result<()> {
    let dir = PathBuf::from(&config.dir);
    fs::create_dir_all(&dir)?;
    let path = dir.join("wiki.md");
    if !path.exists() {
        fs::write(&path, STARTER)?;
    }
    println!("{}", path.display());
    Ok(())
}

/// Prints open requests. With `wait`, blocks until there is one.
pub fn open_requests(config: &Config, wait: bool) -> Result<()> {
    let dir = Path::new(&config.dir);
    loop {
        let open: Vec<_> = requests(dir).into_iter().filter(|(_, r, _)| r.status == "open").collect();
        if !open.is_empty() {
            for (id, _, _) in &open {
                let out = dir.join("requests").join(id);
                println!("request {id} {}", out.display());
                if let Ok(text) = fs::read_to_string(out.join("answer.md")) {
                    println!("{text}");
                }
            }
            return Ok(());
        }
        if !wait {
            eprintln!("no open requests");
            std::process::exit(2);
        }
        std::thread::sleep(Duration::from_secs(30));
    }
}

/// Marks a request done; `reply` is shown beside it on the wiki.
pub fn close(config: &Config, id: &str, reply: &str) -> Result<()> {
    let dir = Path::new(&config.dir);
    let Some((_, mut request, _)) = requests(dir).into_iter().find(|r| r.0 == id) else { bail!("no request {id}") };
    request.status = "done".into();
    request.reply = reply.to_string();
    write_request(dir, id, &request)
}
