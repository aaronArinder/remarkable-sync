//! One process syncing every config in a directory, restarting each tablet's
//! interface at most once per pass.
use crate::{expand, load, now_ms, writing, Config, Project};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, path::PathBuf, time::Duration};

fn state_dir() -> Result<PathBuf> {
    let dir = expand("~/.local/state/remarkable-sync");
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn lock_file(name: &str) -> Result<fs::File> {
    let path = state_dir()?.join(name);
    Ok(fs::OpenOptions::new().create(true).truncate(false).write(true).open(path)?)
}

/// Waits for the named lock. It is released when the file is dropped.
pub fn lock(name: &str) -> Result<fs::File> {
    let file = lock_file(name)?;
    file.lock()?;
    Ok(file)
}

/// Which physical tablet a config points at.
fn tablet_of(config: &Config) -> String {
    config.local_root.clone().or_else(|| config.host.clone()).unwrap_or_default()
}

fn restart_stamp(config: &Config) -> Result<PathBuf> {
    let hash = format!("{:x}", Sha256::digest(tablet_of(config)));
    Ok(state_dir()?.join(format!("restart-{}", &hash[..16])))
}

pub fn record_restart(config: &Config) -> Result<()> {
    fs::write(restart_stamp(config)?, now_ms())?;
    Ok(())
}

fn restarted_within(config: &Config, minutes: u32) -> Result<bool> {
    let Ok(last) = fs::read_to_string(restart_stamp(config)?) else { return Ok(false) };
    let (last, now): (u128, u128) = (last.trim().parse().unwrap_or(0), now_ms().parse()?);
    Ok(now.saturating_sub(last) < u128::from(minutes) * 60_000)
}

/// The configs in `dir`, by path. Symlinks are followed first, so relative paths
/// start where the real file is.
fn configs(dir: &str) -> Result<Vec<(String, Result<Config>)>> {
    let mut paths: Vec<PathBuf> = fs::read_dir(dir)
        .with_context(|| format!("reading {dir}"))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "yaml" || e == "yml"))
        .collect();
    paths.sort();
    Ok(paths.into_iter().map(|path| {
        let loaded = path.canonicalize()
            .with_context(|| format!("reading {}", path.display()))
            .and_then(|real| load(Some(real.to_string_lossy().into_owned())));
        (path.display().to_string(), loaded)
    }).collect())
}

/// Collects from every project, then delivers to each tablet with one restart.
/// Returns an error message per config that had one.
fn pass(all: &[(String, Result<Config>)]) -> BTreeMap<String, Option<String>> {
    let mut outcome: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut tablets: BTreeMap<String, Vec<(&str, Project)>> = BTreeMap::new();
    let mut dirs = Vec::new();
    for (name, config) in all {
        let opened = match config {
            Ok(config) if dirs.contains(&&config.dir) => Err(anyhow::anyhow!("another config already uses dir {}", config.dir)),
            Ok(config) => {
                dirs.push(&config.dir);
                Project::open(config).and_then(|mut p| p.collect(false).map(|()| p))
            }
            Err(e) => Err(anyhow::anyhow!("{e:#}")),
        };
        match opened {
            Ok(project) => {
                outcome.insert(name.clone(), None);
                tablets.entry(tablet_of(project.config)).or_default().push((name, project));
            }
            Err(e) => {
                outcome.insert(name.clone(), Some(format!("{e:#}")));
            }
        }
    }
    for projects in tablets.values_mut() {
        if let Err(e) = deliver(projects, &mut outcome) {
            for (name, _) in projects.iter() {
                outcome.insert(name.to_string(), Some(format!("{e:#}")));
            }
        }
    }
    outcome
}

fn deliver(projects: &mut [(&str, Project)], outcome: &mut BTreeMap<String, Option<String>>) -> Result<()> {
    let quiet = projects.iter().map(|(_, p)| p.config.quiet_minutes).max().unwrap_or(0);
    let gap = projects.iter().map(|(_, p)| p.config.restart_gap_minutes).max().unwrap_or(0);
    let Some(first) = projects.first_mut() else { return Ok(()) };
    let config = first.1.config;
    // Hold everything that would need a restart until the gap has passed.
    if projects.iter().any(|(_, p)| p.queued()) && restarted_within(config, gap)? {
        return Ok(());
    }
    if writing(&projects[0].1.parts().0, quiet)? {
        println!("tablet in use: holding uploads");
        return Ok(());
    }
    for (name, project) in projects.iter_mut() {
        if let Err(e) = project.deliver(false) {
            outcome.insert(name.to_string(), Some(format!("{e:#}")));
        }
    }
    if let Some((_, pending)) = projects.iter_mut().find(|(_, p)| p.state.restart_pending) {
        pending.parts().0.restart_ui()?;
        record_restart(config)?;
        for (_, project) in projects.iter_mut() {
            project.restarted()?;
        }
    }
    Ok(())
}

/// What the watcher last saw, for `status`.
fn report(outcome: &BTreeMap<String, Option<String>>, previous: &Value) -> Result<Value> {
    let now = now_ms();
    let configs: BTreeMap<&String, Value> = outcome.iter().map(|(name, error)| {
        let reached = match error {
            None => json!(now),
            Some(_) => previous["configs"][name]["reached"].clone(),
        };
        (name, json!({"error": error, "reached": reached}))
    }).collect();
    let report = json!({"updated": now, "configs": configs});
    fs::write(state_dir()?.join("watch.json"), serde_json::to_vec_pretty(&report)?)?;
    Ok(report)
}

pub fn run(dir: Option<&str>) -> Result<()> {
    let dir = expand(dir.unwrap_or("~/.config/remarkable-sync/watch.d")).to_string_lossy().into_owned();
    let only = lock_file("watch.lock")?;
    if only.try_lock().is_err() {
        bail!("`watch` is already running");
    }
    let mut previous = Value::Null;
    loop {
        // Read again each pass, so adding a config needs no restart.
        let all = configs(&dir).unwrap_or_else(|e| {
            eprintln!("{e:#}");
            Vec::new()
        });
        let held = lock("sync.lock")?;
        let outcome = pass(&all);
        drop(held);
        for (name, error) in &outcome {
            if let Some(error) = error {
                eprintln!("{name}: {error}");
            }
        }
        previous = report(&outcome, &previous)?;
        let wait = all.iter().filter_map(|(_, c)| c.as_ref().ok().map(|c| c.interval_seconds)).min().unwrap_or(60);
        std::thread::sleep(Duration::from_secs(wait));
    }
}

fn ago(millis: &Value) -> String {
    let parse = |s: &str| s.parse::<u128>().ok();
    match (millis.as_str().and_then(parse), parse(&now_ms())) {
        (Some(then), Some(now)) => format!("{}s ago", now.saturating_sub(then) / 1000),
        _ => "never".into(),
    }
}

/// Exits 1 if no watcher is running.
pub fn status() -> Result<()> {
    let running = lock_file("watch.lock")?.try_lock().is_err();
    let report: Value = fs::read(state_dir()?.join("watch.json")).ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    println!("watcher: {}, last pass {}", if running { "running" } else { "not running" }, ago(&report["updated"]));
    for (name, config) in report["configs"].as_object().into_iter().flatten() {
        println!("{name}: last reached the tablet {}", ago(&config["reached"]));
        if let Some(error) = config["error"].as_str() {
            println!("  error: {error}");
        }
    }
    if !running {
        std::process::exit(1);
    }
    Ok(())
}
