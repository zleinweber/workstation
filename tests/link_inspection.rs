use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::process::Command;

use tempfile::TempDir;
use workstation::link::{LinkDisposition, LinkOperation, LinkPlan};
use workstation::plan::resolve_actions;
use workstation::recipe::load_recipe;

struct Fixture {
    root: TempDir,
    repo: PathBuf,
    source: PathBuf,
    target: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let repo = root.path().join("repo");
        let source = repo.join("bundle");
        let target = root.path().join("target");
        fs::create_dir_all(repo.join("recipes")).unwrap();
        fs::create_dir(&source).unwrap();
        Self {
            root,
            repo,
            source,
            target,
        }
    }

    fn inspect(&self, source: &str, target: &str, policy: &str) -> Result<LinkPlan, String> {
        fs::write(
            self.repo.join("recipes/test.yaml"),
            format!(
                "version: 1\nactions:\n- {{id: test-link, type: link, source: '{source}', target: '{target}', conflict: {policy}}}\n"
            ),
        ).unwrap();
        let recipe = load_recipe(self.repo.clone(), Some("test")).unwrap();
        resolve_actions(&recipe, Some(&self.target))?[0].inspect_link()
    }

    fn link(&self, file: &str, disposition: LinkDisposition) -> LinkOperation {
        LinkOperation::Link {
            source: self.source.join(file),
            destination: self.target.join(file),
            disposition,
        }
    }
}

#[test]
fn plans_missing_directories_and_file_links_in_order_without_writes() {
    let f = Fixture::new();
    fs::write(f.source.join("z"), "z").unwrap();
    fs::create_dir(f.source.join("empty")).unwrap();
    fs::create_dir(f.source.join("a")).unwrap();
    fs::write(f.source.join("a/.rc"), "rc").unwrap();

    let plan = f.inspect("bundle", "~/", "error").unwrap();
    assert_eq!(
        plan.entries,
        [
            LinkOperation::CreateDirectory(f.target.clone()),
            LinkOperation::CreateDirectory(f.target.join("a")),
            f.link("a/.rc", LinkDisposition::Create),
            LinkOperation::CreateDirectory(f.target.join("empty")),
            f.link("z", LinkDisposition::Create),
        ]
    );
    assert!(!f.target.exists());
}

#[test]
fn distinguishes_existing_links_from_conflicts_and_proposed_backups() {
    let f = Fixture::new();
    fs::create_dir(&f.target).unwrap();
    for file in ["broken", "correct", "foreign", "occupied"] {
        fs::write(f.source.join(file), "bundle data").unwrap();
    }
    symlink("missing", f.target.join("broken")).unwrap();
    symlink("../repo/bundle/correct", f.target.join("correct")).unwrap();
    symlink(f.source.join("correct"), f.target.join("foreign")).unwrap();
    fs::write(f.target.join("occupied"), "user data").unwrap();

    for (policy, expected) in [
        ("error", LinkDisposition::Conflict),
        ("backup", LinkDisposition::BackupAndReplace),
    ] {
        let plan = f.inspect("bundle", "~/", policy).unwrap();
        assert_eq!(
            plan.entries,
            [
                f.link("broken", expected),
                f.link("correct", LinkDisposition::Unchanged),
                f.link("foreign", expected),
                f.link("occupied", expected),
            ]
        );
    }
    assert_eq!(
        fs::read_to_string(f.target.join("occupied")).unwrap(),
        "user data"
    );
    assert_eq!(
        fs::read_link(f.target.join("broken")).unwrap(),
        PathBuf::from("missing")
    );
    assert_eq!(fs::read_dir(&f.target).unwrap().count(), 4);
}

#[test]
fn blocks_target_symlinks_and_files_in_directory_positions() {
    let f = Fixture::new();
    fs::create_dir(&f.target).unwrap();
    let elsewhere = f.root.path().join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    for dir in ["alias", "file"] {
        fs::create_dir(f.source.join(dir)).unwrap();
        fs::write(f.source.join(dir).join("child"), "bundle data").unwrap();
    }
    symlink(&elsewhere, f.target.join("alias")).unwrap();
    fs::write(f.target.join("file"), "user data").unwrap();

    assert_eq!(
        f.inspect("bundle", "~/", "backup").unwrap().entries,
        [
            LinkOperation::BlockedDirectory(f.target.join("alias")),
            LinkOperation::BlockedDirectory(f.target.join("file")),
        ]
    );
    for target in ["~/alias/", "~/alias/nested"] {
        assert_eq!(
            f.inspect("bundle", target, "backup").unwrap().entries,
            [LinkOperation::BlockedDirectory(f.target.join("alias")),]
        );
    }
    assert_eq!(fs::read_dir(elsewhere).unwrap().count(), 0);
}

#[test]
fn rejects_bundle_symlinks_and_special_files() {
    let f = Fixture::new();
    symlink("bundle", f.repo.join("alias")).unwrap();
    assert!(
        f.inspect("alias/", "~/", "error")
            .unwrap_err()
            .contains("bundle must be a real directory")
    );
    symlink("missing", f.source.join("symlink")).unwrap();
    assert!(
        f.inspect("bundle", "~/", "error")
            .unwrap_err()
            .contains("bundle/symlink")
    );
    fs::remove_file(f.source.join("symlink")).unwrap();
    assert!(
        Command::new("mkfifo")
            .arg(f.source.join("fifo"))
            .status()
            .unwrap()
            .success()
    );
    assert!(
        f.inspect("bundle", "~/", "error")
            .unwrap_err()
            .contains("bundle/fifo")
    );
    assert!(!f.target.exists());
}
