//! Records which commit and target the binary was built from, for the About dialog, the
//! log header and crash reports.
//!
//! Sets `C360_GIT_COMMIT` (short hash, `+dirty` when tracked files had uncommitted
//! changes), `C360_COMMIT_DATE` (YYYY-MM-DD of that commit) and `C360_TARGET` (target
//! triple). `C360_GIT_COMMIT` and `C360_COMMIT_DATE` in the build environment override git
//! (for builds from a source tarball); otherwise without git the commit is `GITHUB_SHA` or
//! "unknown".
//!
//! `+dirty` is best effort in incremental builds: the script reruns when the index, HEAD or
//! the branch changes, so an edit that was never staged can be missed until the next one.

use std::path::Path;
use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8(out.stdout).ok()?.trim().to_owned();
    (!text.is_empty()).then_some(text)
}

fn main() {
    println!("cargo::rerun-if-env-changed=C360_GIT_COMMIT");
    println!("cargo::rerun-if-env-changed=C360_COMMIT_DATE");
    println!("cargo::rerun-if-env-changed=GITHUB_SHA");

    // Rebuild when HEAD moves (checkout), the branch moves (commit) or the index changes
    // (staging, which is what usually flips `+dirty`). Only existing files are watched: cargo
    // treats a missing one as always changed and would rebuild every time. Branch refs live
    // in the common dir, which differs from the git dir in a linked worktree.
    let git_dir = git(&["rev-parse", "--absolute-git-dir"]);
    let common_dir = git(&["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .or_else(|| git_dir.clone());
    if let (Some(git_dir), Some(common_dir)) = (&git_dir, &common_dir) {
        let (git_dir, common_dir) = (Path::new(git_dir), Path::new(common_dir));
        let mut watch = vec![git_dir.join("HEAD"), git_dir.join("index")];
        if let Some(head_ref) = git(&["symbolic-ref", "-q", "HEAD"]) {
            watch.push(common_dir.join(head_ref));
        }
        watch.push(common_dir.join("packed-refs"));
        for path in watch.iter().filter(|p| p.exists()) {
            println!("cargo::rerun-if-changed={}", path.display());
        }
    }

    let from_env = std::env::var("C360_GIT_COMMIT")
        .ok()
        .filter(|c| !c.is_empty());
    // A commit given by the environment may not be the checked-out one, so its date is
    // only known if the environment gives it too.
    let date = if from_env.is_some() {
        std::env::var("C360_COMMIT_DATE").unwrap_or_default()
    } else {
        git(&["log", "-1", "--format=%cs"]).unwrap_or_default()
    };
    let commit = from_env
        .or_else(|| {
            let hash = git(&["rev-parse", "--short=10", "HEAD"])?;
            // Only tracked files count: untracked build output must not mark the tree dirty.
            let dirty = git(&["status", "--porcelain", "--untracked-files=no"]).is_some();
            Some(if dirty { format!("{hash}+dirty") } else { hash })
        })
        .or_else(|| {
            std::env::var("GITHUB_SHA")
                .ok()
                .map(|s| s.chars().take(10).collect())
        })
        .unwrap_or_else(|| "unknown".to_owned());
    let target = std::env::var("TARGET").unwrap_or_default();

    println!("cargo::rustc-env=C360_GIT_COMMIT={commit}");
    println!("cargo::rustc-env=C360_COMMIT_DATE={date}");
    println!("cargo::rustc-env=C360_TARGET={target}");
}
