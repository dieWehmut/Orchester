//! Use Git directly, never a shell. Never execute a repository's diff driver
//! or text conversion filter when displaying a patch or building a review.
use std::io::Read;
use std::process::{Command, Stdio};

use crate::CliError;

const MAX_PATCH_BYTES: u64 = 512 * 1024;

fn git(args: &[&str]) -> Result<String, CliError> {
    let mut child = Command::new("git")
        .args([
            "--no-pager",
            "-c",
            "core.quotepath=false",
            "-c",
            "core.fsmonitor=false",
        ])
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut bytes = Vec::new();
    let read = child
        .stdout
        .take()
        .expect("piped")
        .take(MAX_PATCH_BYTES + 1)
        .read_to_end(&mut bytes);
    let status = child.wait()?;
    read?;
    if bytes.len() as u64 > MAX_PATCH_BYTES {
        return Err(CliError::Usage(
            "diff exceeds 512 KiB, narrow the changes before reviewing",
        ));
    }
    if !status.success() {
        return Err(CliError::Usage(
            "Git could not read this repository or revision",
        ));
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

pub(crate) fn working_tree() -> Result<String, CliError> {
    let summary = git(&["status", "--short", "--untracked-files=all"])?;
    if summary.is_empty() {
        return Ok("No local changes.".into());
    }
    let flags = ["diff", "--no-ext-diff", "--no-textconv", "--no-color"];
    let patch = if git(&["rev-parse", "--verify", "HEAD"]).is_ok() {
        git(&[flags.as_slice(), &["HEAD", "--"]].concat())?
    } else {
        let cached = git(&[flags.as_slice(), &["--cached", "--"]].concat())?;
        let unstaged = git(&flags)?;
        format!("{cached}\n{unstaged}")
    };
    Ok(format!("{summary}\n{patch}"))
}

pub(crate) fn paths(query: &str) -> Result<Vec<String>, CliError> {
    let names = git(&[
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
        "--",
        ".",
    ])?;
    let query = query.to_lowercase().replace('\\', "/");
    let mut paths = names
        .split('\0')
        .filter(|path| {
            !path.is_empty()
                && !path.chars().any(char::is_control)
                && path.to_lowercase().contains(&query)
        })
        .map(str::to_owned)
        .collect::<Vec<_>>();
    paths.sort_by_cached_key(|path| {
        let name = path.to_lowercase();
        (!name.starts_with(&query), name.len(), name)
    });
    paths.dedup();
    paths.truncate(100);
    Ok(paths)
}

pub(crate) fn revision(reference: &str, base: bool) -> Result<String, CliError> {
    let commit = git(&[
        "rev-parse",
        "--verify",
        "--end-of-options",
        &format!("{reference}^{{commit}}"),
    ])?;
    let commit = commit.trim();
    if commit.is_empty() || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(CliError::Usage("expected a Git commit"));
    }
    let flags = ["--no-ext-diff", "--no-textconv", "--no-color"];
    if base {
        git(&[&["diff"][..], &flags, &[&format!("{commit}...HEAD"), "--"]].concat())
    } else {
        git(&[&["show", "--format=fuller"][..], &flags, &[commit, "--"]].concat())
    }
}
