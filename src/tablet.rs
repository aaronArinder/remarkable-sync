//! The tablet's document store, reached over SSH or as a local copy for testing.
use anyhow::{bail, Context, Result};
use std::{path::Path, process::{Command, Stdio}};

const ROOT: &str = ".local/share/remarkable/xochitl";

pub struct Tablet<'a> {
    pub host: Option<&'a str>,
    pub key: &'a Path,
    pub local_root: Option<&'a Path>,
}

impl Tablet<'_> {
    /// A shell running `script` inside the document store.
    /// Scripts may only interpolate UUIDs, never user-supplied names.
    fn shell(&self, script: &str) -> Result<Command> {
        if let Some(root) = self.local_root {
            let mut c = Command::new("sh");
            c.args(["-c", script]).current_dir(root);
            return Ok(c);
        }
        let host = self.host.context("config needs `host`")?;
        let mut c = Command::new("ssh");
        c.arg("-i").arg(self.key);
        c.args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=8", "-o", "ServerAliveInterval=10"]);
        c.arg(host).arg(format!("cd {ROOT} && {script}"));
        Ok(c)
    }

    pub fn read(&self, script: &str) -> Result<Vec<u8>> {
        let out = self.shell(script)?.stderr(Stdio::inherit()).output()?;
        if !out.status.success() {
            bail!("tablet command failed ({}). Is it awake?", out.status);
        }
        Ok(out.stdout)
    }

    /// Runs `script` with `input` on stdin and returns what it printed.
    pub fn pipe(&self, script: &str, input: &Path) -> Result<String> {
        let out = self.shell(script)?.stdin(std::fs::File::open(input)?).stderr(Stdio::inherit()).output()?;
        if !out.status.success() {
            bail!("tablet command failed ({}). Is it awake?", out.status);
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    /// Streams a tar from the tablet into `dest`.
    pub fn fetch(&self, script: &str, dest: &Path) -> Result<()> {
        let mut src = self.shell(script)?.stdout(Stdio::piped()).spawn()?;
        let tar = Command::new("tar").args(["-xf", "-", "-C"]).arg(dest)
            .stdin(src.stdout.take().context("pipe")?).status()?;
        if !src.wait()?.success() || !tar.success() {
            bail!("copy from tablet failed");
        }
        Ok(())
    }

    /// Copies the files in `staging` into the store, `.metadata` last so a
    /// half-copied document is never visible.
    pub fn send(&self, staging: &Path, id: &str) -> Result<()> {
        let mut tar = Command::new("tar").env("COPYFILE_DISABLE", "1")
            .args(["-cf", "-", "-C"]).arg(staging).arg(".").stdout(Stdio::piped()).spawn()?;
        let tmp = format!(".incoming-{id}");
        let script = format!(
            "mkdir {tmp} && tar -xf - -C {tmp} && \
             for f in {tmp}/*; do case $f in *.metadata) ;; *) mv \"$f\" . ;; esac; done && \
             mv {tmp}/{id}.metadata . && rmdir {tmp}"
        );
        let dst = self.shell(&script)?.stdin(tar.stdout.take().context("pipe")?).status()?;
        if !tar.wait()?.success() || !dst.success() {
            bail!("copy to tablet failed");
        }
        Ok(())
    }

    pub fn restart_ui(&self) -> Result<()> {
        if self.local_root.is_none() {
            self.read("systemctl restart xochitl")?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "tests/tablet.rs"]
mod tests;
