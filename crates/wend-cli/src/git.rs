//! Git integration for `wend`: fast read-only repository inspection via `gix` (for project
//! identity, status, and future gutter diffs) and `git` CLI helpers for wend-owned worktrees.

use std::{path::Path, process::Command};

use anyhow::{Context, Result, bail};
use gix::remote::Direction;

/// Read-only snapshot of a git repository, gathered via `gix`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RepositoryInfo {
    pub(crate) root: Box<Path>,
    pub(crate) head_branch: Option<Box<str>>,
    pub(crate) head_commit: Option<Box<str>>,
    pub(crate) origin_url: Option<Box<str>>,
    pub(crate) project_id: Box<str>,
}

/// Inspects the git repository containing `path` using `gix`.
pub(crate) fn inspect(path: &Path) -> Result<RepositoryInfo> {
    let repo = gix::discover(path)
        .with_context(|| format!("could not open git repository at {}", path.display()))?;
    let root: Box<Path> = repo
        .workdir()
        .context("bare repositories are not supported")?
        .into();

    let head = repo.head().context("could not read git HEAD")?;
    let head_branch = head
        .referent_name()
        .map(|name| name.shorten().to_string().into_boxed_str());
    let head_commit = head.id().map(|id| id.to_string().into_boxed_str());

    let origin_url = repo
        .find_remote("origin")
        .ok()
        .and_then(|remote| remote.url(Direction::Fetch).cloned())
        .map(|url| url.to_bstring().to_string().into_boxed_str());

    let project_id = match origin_url.as_deref() {
        Some(url) => normalize_project_id(url),
        None => normalize_project_id(&root.to_string_lossy()),
    };

    Ok(RepositoryInfo {
        root,
        head_branch,
        head_commit,
        origin_url,
        project_id,
    })
}

/// Turns a git remote URL (ssh, https, with or without `.git`) or fallback path into a stable,
/// filesystem-safe project identifier.
pub(crate) fn normalize_project_id(raw: &str) -> Box<str> {
    let trimmed = raw.trim().trim_end_matches('/').trim_end_matches(".git");
    let stripped = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .or_else(|| trimmed.strip_prefix("ssh://"))
        .or_else(|| trimmed.strip_prefix("git@"))
        .unwrap_or(trimmed);

    let mut slug = String::with_capacity(stripped.len());
    let mut last_was_dash = false;
    for c in stripped.chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '.' {
            slug.push(c.to_ascii_lowercase());
            last_was_dash = false;
        } else if !last_was_dash && !slug.is_empty() {
            slug.push('-');
            last_was_dash = true;
        }
    }
    while slug.ends_with('-') {
        slug.pop();
    }
    if slug.is_empty() {
        "project".into()
    } else {
        slug.into()
    }
}

/// Creates a wend-owned linked worktree at `worktree_path`, detached at `start_point`.
pub(crate) fn create_worktree(
    repo_root: &Path,
    worktree_path: &Path,
    start_point: &str,
) -> Result<()> {
    run_git(
        repo_root,
        &[
            "worktree",
            "add",
            "--detach",
            &worktree_path.to_string_lossy(),
            start_point,
        ],
    )
}

/// Resets a wend-owned pooled worktree to `target_ref` and removes untracked files while
/// preserving gitignored files such as `target/` and `.env`.
pub(crate) fn reset_worktree(worktree_path: &Path, target_ref: &str) -> Result<()> {
    run_git(worktree_path, &["checkout", "--detach", target_ref])?;
    run_git(worktree_path, &["reset", "--hard", target_ref])?;
    // Without `-x`, git clean leaves gitignored build artifacts (`target/`) and `.env` intact
    run_git(worktree_path, &["clean", "-fd"])
}

/// Removes a wend-owned linked worktree.
#[allow(dead_code, reason = "used by upcoming idle worktree pruning")]
pub(crate) fn remove_worktree(repo_root: &Path, worktree_path: &Path) -> Result<()> {
    run_git(
        repo_root,
        &[
            "worktree",
            "remove",
            "--force",
            &worktree_path.to_string_lossy(),
        ],
    )
}

fn run_git(directory: &Path, args: &[&str]) -> Result<()> {
    let output = Command::new("git")
        .args(args)
        .current_dir(directory)
        .output()
        .with_context(|| format!("could not run git {}", args.join(" ")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("git {} failed: {}", args.join(" "), stderr.trim());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::{env, fs, path::PathBuf, process};

    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!("wend-git-{name}-{}", process::id()));
        drop(fs::remove_dir_all(&dir));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn init_repo(dir: &Path) {
        run_git(dir, &["init", "-b", "main"]).unwrap();
        run_git(dir, &["config", "user.name", "wend-test"]).unwrap();
        run_git(dir, &["config", "user.email", "wend@example.com"]).unwrap();
        fs::write(dir.join(".gitignore"), "target/\n.env\n").unwrap();
        fs::write(dir.join("README.md"), "hello\n").unwrap();
        run_git(dir, &["add", "."]).unwrap();
        run_git(dir, &["commit", "-m", "initial"]).unwrap();
    }

    #[test]
    fn ssh_and_https_remotes_normalize_to_the_same_project_id() {
        assert_eq!(
            normalize_project_id("git@github.com:vincbro/wend.git"),
            normalize_project_id("https://github.com/vincbro/wend")
        );
        assert_eq!(
            &*normalize_project_id("https://github.com/vincbro/wend.git"),
            "github.com-vincbro-wend"
        );
    }

    #[test]
    fn inspect_reads_branch_commit_and_origin_via_gix() {
        let dir = temp_dir("inspect");
        init_repo(&dir);
        run_git(
            &dir,
            &["remote", "add", "origin", "git@github.com:vincbro/wend.git"],
        )
        .unwrap();

        let info = inspect(&dir).unwrap();
        assert_eq!(info.head_branch.as_deref(), Some("main"));
        assert!(info.head_commit.is_some());
        assert_eq!(
            info.origin_url.as_deref(),
            Some("git@github.com:vincbro/wend.git")
        );
        assert_eq!(&*info.project_id, "github.com-vincbro-wend");

        drop(fs::remove_dir_all(&dir));
    }

    #[test]
    fn worktree_reset_cleans_untracked_files_but_keeps_gitignored_artifacts() {
        let base = temp_dir("worktree");
        let repo = base.join("repo");
        let pool = base.join("pool-0");
        fs::create_dir_all(&repo).unwrap();
        init_repo(&repo);

        create_worktree(&repo, &pool, "HEAD").unwrap();
        fs::create_dir_all(pool.join("target")).unwrap();
        fs::write(pool.join("target/build.o"), "warm").unwrap();
        fs::write(pool.join(".env"), "SECRET=1").unwrap();
        fs::write(pool.join("scratch.txt"), "remove me").unwrap();
        fs::write(pool.join("README.md"), "modified\n").unwrap();

        reset_worktree(&pool, "HEAD").unwrap();

        assert!(pool.join("target/build.o").exists(), "target/ stays warm");
        assert!(pool.join(".env").exists(), ".env stays intact");
        assert!(!pool.join("scratch.txt").exists(), "untracked file removed");
        assert_eq!(
            fs::read_to_string(pool.join("README.md")).unwrap(),
            "hello\n"
        );

        remove_worktree(&repo, &pool).unwrap();
        assert!(!pool.exists());
        drop(fs::remove_dir_all(&base));
    }
}
