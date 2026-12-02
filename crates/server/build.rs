//! Records the git commit and dirty flag the binary was built from, so `boblm version`
//! and `bin/restart` can tell a stale install from a current one (ADR 0014).
use std::{path::PathBuf, process::Command};

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn main() {
    let commit = git(&["rev-parse", "HEAD"]).filter(|commit| !commit.is_empty());
    // Only the build inputs count: other chats' uncommitted docs or Beans don't change the binary.
    let dirty = commit.is_some()
        && git(&[
            "status",
            "--porcelain",
            "--untracked-files=no",
            "--",
            ":/crates",
            ":/web",
            ":/Cargo.toml",
            ":/Cargo.lock",
        ])
        .is_none_or(|s| !s.is_empty());
    println!(
        "cargo:rustc-env=BOBLM_BUILD_COMMIT={}",
        commit.as_deref().unwrap_or("unknown")
    );
    println!("cargo:rustc-env=BOBLM_BUILD_DIRTY={dirty}");

    // Listing any path turns off Cargo's default rerun rule, so name everything that can
    // change the answer: HEAD, the branch it points at, packed refs, the index, and the
    // source trees that make a build dirty. Worktrees keep HEAD apart from the shared refs.
    let mut watch = vec![
        PathBuf::from("../../crates"),
        PathBuf::from("../../web/src"),
    ];
    watch.push(PathBuf::from("../../Cargo.toml"));
    watch.push(PathBuf::from("../../Cargo.lock"));
    for path in ["HEAD", "index", "packed-refs"] {
        if let Some(found) = git(&["rev-parse", "--git-path", path]) {
            watch.push(PathBuf::from(found));
        }
    }
    if let Some(reference) = git(&["symbolic-ref", "-q", "HEAD"])
        && let Some(found) = git(&["rev-parse", "--git-path", &reference])
    {
        watch.push(PathBuf::from(found));
    }
    for path in watch {
        println!("cargo:rerun-if-changed={}", path.display());
    }
}
