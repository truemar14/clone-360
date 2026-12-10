//! Records which commit and target the binary was built from, for the About dialog, the
//! log header and crash reports.
//!
//! Sets `C360_GIT_COMMIT` (short hash, `+dirty` when the tree had uncommitted changes),
//! `C360_COMMIT_DATE` (YYYY-MM-DD of that commit) and `C360_TARGET` (target triple).
//! Without git (a source tarball) the commit comes from `C360_GIT_COMMIT` or `GITHUB_SHA`
//! in the build environment, or is "unknown".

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
    println!("cargo::rerun-if-env-changed=GITHUB_SHA");

    // Rebuild when HEAD moves: HEAD itself changes on checkout, the branch ref on commit.
    if let Some(git_dir) = git(&["rev-parse", "--git-dir"]) {
        let git_dir = Path::new(&git_dir);
        println!("cargo::rerun-if-changed={}", git_dir.join("HEAD").display());
        if let Some(head_ref) = git(&["symbolic-ref", "-q", "HEAD"]) {
            println!(
                "cargo::rerun-if-changed={}",
                git_dir.join(head_ref).display()
            );
        }
        // Packed refs move here after `git gc`.
        println!(
            "cargo::rerun-if-changed={}",
            git_dir.join("packed-refs").display()
        );
    }

    let commit = std::env::var("C360_GIT_COMMIT")
        .ok()
        .filter(|c| !c.is_empty())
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
    let date = git(&["log", "-1", "--format=%cs"]).unwrap_or_default();
    let target = std::env::var("TARGET").unwrap_or_default();

    println!("cargo::rustc-env=C360_GIT_COMMIT={commit}");
    println!("cargo::rustc-env=C360_COMMIT_DATE={date}");
    println!("cargo::rustc-env=C360_TARGET={target}");
}
