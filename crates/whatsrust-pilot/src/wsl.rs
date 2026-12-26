//! Projects that live in WSL (`wsl = true`): the job worktree is made by the distro's own git
//! under `jobs.wsl_worktree_dir`, and the agent CLI runs inside the distro through `wsl.exe`,
//! with the owner's Linux login shell (PATH, tools, the CLI's own login).
//!
//! The pilot itself stays on Windows: it writes the prompt file and reads the answer file
//! through the `\\wsl.localhost\<distro>\...` path of the same folder.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{bail, Context, Result};

use crate::agents::Invocation;

/// A folder inside a distro.
#[derive(Debug, Clone, PartialEq)]
pub struct WslPath {
    pub distro: String,
    /// Absolute Linux path, e.g. `/home/me/app`.
    pub linux: String,
}

impl WslPath {
    /// The same folder seen from Windows: `\\wsl.localhost\<distro>\home\me\app`.
    pub fn unc(&self) -> PathBuf {
        PathBuf::from(format!(r"\\wsl.localhost\{}{}", self.distro, self.linux.replace('/', "\\")))
    }

    pub fn join(&self, rel: &Path) -> WslPath {
        let rel = rel.to_string_lossy().replace('\\', "/");
        let base = self.linux.trim_end_matches('/');
        WslPath { distro: self.distro.clone(), linux: format!("{base}/{}", rel.trim_start_matches('/')) }
    }
}

/// Split a `\\wsl.localhost\<distro>\...` or `\\wsl$\<distro>\...` path (either slash style).
pub fn split_unc(path: &Path) -> Option<WslPath> {
    let s = path.to_string_lossy().replace('/', "\\");
    let rest = s.strip_prefix(r"\\")?;
    let (host, rest) = rest.split_once('\\')?;
    if !host.eq_ignore_ascii_case("wsl.localhost") && !host.eq_ignore_ascii_case("wsl$") {
        return None;
    }
    let (distro, rest) = rest.split_once('\\').unwrap_or((rest, ""));
    if distro.is_empty() {
        return None;
    }
    let linux = format!("/{}", rest.trim_matches('\\').replace('\\', "/"));
    Some(WslPath { distro: distro.to_string(), linux })
}

/// `wsl.exe -d <distro> --cd <dir> --exec <program> <args>`: no shell in between.
pub fn command(distro: &str, dir: &str, program: &str, args: &[&str]) -> Command {
    let mut cmd = Command::new("wsl.exe");
    cmd.args(["-d", distro, "--cd", dir, "--exec", program]).args(args).stdin(Stdio::null());
    crate::jobs::no_window(&mut cmd);
    cmd
}

/// Run a program inside the distro and return its stdout.
pub fn run(distro: &str, dir: &str, program: &str, args: &[&str]) -> Result<String> {
    let out = command(distro, dir, program, args).output().context("could not run wsl.exe")?;
    if !out.status.success() {
        bail!("{program} {} (in WSL {distro}): {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// git inside the distro, in `dir`.
pub fn git(dir: &WslPath, args: &[&str]) -> Result<String> {
    run(&dir.distro, &dir.linux, "git", args)
}

/// File holding the agent's process id, relative to the job folder.
pub const PID_FILE: &str = ".pilot-pid";

/// Run `inv` inside the distro, in `dir`: through the owner's login shell (for PATH), under
/// `timeout` so the Linux process ends even when killing `wsl.exe` does not reach it, and with
/// its pid recorded so [`Invocation::on_kill`] can stop it on cancel.
pub fn wrap(inv: Invocation, dir: &WslPath, timeout_secs: u64) -> Invocation {
    // $0 is the program, "$@" its arguments: nothing from the prompt is parsed by the shell.
    let script = format!(
        "echo $$ > {PID_FILE}; exec timeout -k 15 {} \"$0\" \"$@\"",
        timeout_secs + 30 // the pilot's own timeout fires first; this is the backstop
    );
    let mut args = vec![
        "-d".to_string(),
        dir.distro.clone(),
        "--cd".into(),
        dir.linux.clone(),
        "--exec".into(),
        "bash".into(),
        "-lc".into(),
        script,
        inv.program.clone(),
    ];
    args.extend(inv.args.iter().cloned());
    // Windows variables reach WSL only when listed in WSLENV.
    let mut env_set = inv.env_set.clone();
    if !env_set.is_empty() {
        let mut names: Vec<String> = std::env::var("WSLENV").ok().filter(|v| !v.is_empty()).into_iter().collect();
        names.extend(env_set.iter().map(|(k, _)| format!("{k}/u")));
        env_set.push(("WSLENV".into(), names.join(":")));
    }
    let pid = dir.join(Path::new(PID_FILE)).linux;
    Invocation {
        program: "wsl.exe".into(),
        args,
        env_set,
        // wsl.exe must not start in the \\wsl.localhost folder; --cd sets the Linux one.
        cwd: Some(std::env::temp_dir()),
        on_kill: Some((
            "wsl.exe".into(),
            vec![
                "-d".into(),
                dir.distro.clone(),
                "--exec".into(),
                "sh".into(),
                "-c".into(),
                // timeout forwards the TERM to the agent.
                "p=$(cat \"$0\" 2>/dev/null) && kill -TERM \"$p\" 2>/dev/null; true".into(),
                pid,
            ],
        )),
        ..inv
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unc_paths_split_and_rebuild() {
        let w = split_unc(Path::new(r"\\wsl.localhost\Ubuntu\home\me\app")).unwrap();
        assert_eq!(w, WslPath { distro: "Ubuntu".into(), linux: "/home/me/app".into() });
        assert_eq!(w.unc(), PathBuf::from(r"\\wsl.localhost\Ubuntu\home\me\app"));
        assert_eq!(split_unc(Path::new("//wsl$/Debian/srv/x/")).unwrap().linux, "/srv/x");
        assert_eq!(split_unc(Path::new(r"\\wsl.localhost\Ubuntu")).unwrap().linux, "/");
        assert!(split_unc(Path::new(r"C:\code\app")).is_none());
        assert!(split_unc(Path::new(r"\\server\share\x")).is_none());
        assert_eq!(w.join(Path::new(r"backend\.env")).linux, "/home/me/app/backend/.env");
    }

    #[test]
    fn wrapped_invocations_run_through_a_login_shell() {
        let inv = Invocation {
            program: "agy".into(),
            args: vec!["--output-format".into(), "-p=Read the file".into()],
            stdin: None,
            prompt_file: None,
            answer_file: None,
            env_set: vec![("GEMINI_API_KEY".into(), "k".into())],
            env_remove: vec![],
            cwd: None,
            on_kill: None,
        };
        let dir = WslPath { distro: "Ubuntu".into(), linux: "/tmp/jobs/x-ask-1".into() };
        let w = wrap(inv, &dir, 600);
        assert_eq!(w.program, "wsl.exe");
        assert_eq!(&w.args[..7], ["-d", "Ubuntu", "--cd", "/tmp/jobs/x-ask-1", "--exec", "bash", "-lc"]);
        assert!(w.args[7].contains("timeout -k 15 630 \"$0\" \"$@\""), "{}", w.args[7]);
        assert_eq!(&w.args[8..], ["agy", "--output-format", "-p=Read the file"]);
        assert!(w.env_set.iter().any(|(k, v)| k == "WSLENV" && v.ends_with("GEMINI_API_KEY/u")));
        let (prog, kill) = w.on_kill.unwrap();
        assert_eq!(prog, "wsl.exe");
        assert_eq!(kill.last().unwrap(), "/tmp/jobs/x-ask-1/.pilot-pid");
    }
}
