use hino_chat_core::{
    db::Db,
    models::id,
    workspace_undo::{UndoMode, UndoStatus, WorkspaceUndoSession},
};
use std::{fs, path::Path, process::Command};

struct Fixture {
    dir: tempfile::TempDir,
    db: Db,
    conversation: String,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("workspace")).unwrap();
        let db = Db::open(&dir.path().join("chat.sqlite")).unwrap();
        let conversation = db.new_conversation(None).unwrap().id;
        Self {
            dir,
            db,
            conversation,
        }
    }

    fn workspace(&self) -> std::path::PathBuf {
        self.dir.path().join("workspace")
    }

    fn git(&self, args: &[&str]) {
        let output = Command::new("git")
            .current_dir(self.workspace())
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn init_git(&self) {
        self.git(&["init", "--quiet"]);
        self.git(&["config", "user.name", "Hino Fixture"]);
        self.git(&["config", "user.email", "hino@example.test"]);
        self.git(&["config", "core.autocrlf", "false"]);
        self.git(&["config", "commit.gpgsign", "false"]);
    }

    async fn begin_at(&self, path: &Path) -> (String, WorkspaceUndoSession) {
        let run = id();
        let (assistant, _, _, _) = self
            .db
            .start_turn(&self.conversation, "claude-code", "edit")
            .unwrap();
        self.db
            .create_agent_run(
                &run,
                &self.conversation,
                "hino",
                &assistant,
                "claude_sdk",
                "Fixture",
            )
            .unwrap();
        let mut session =
            WorkspaceUndoSession::begin_run(path, &self.db.workspace_undo_dir().unwrap(), &run)
                .await
                .unwrap();
        session.register(&self.db, &self.conversation).unwrap();
        session.capture_baseline().await.unwrap();
        (run, session)
    }

    async fn finish(&self, run: &str, session: &mut WorkspaceUndoSession) {
        let summary = session.finalize_run().await;
        session.publish(&self.db, summary).unwrap();
        self.db
            .finish_agent_run(run, "complete", None, None, None)
            .unwrap();
    }

    fn put(&self, name: &str, value: &str) {
        fs::write(self.workspace().join(name), value).unwrap();
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.workspace().join(name)).unwrap()
    }
}

#[tokio::test]
async fn git_restores_clean_files_and_preserves_existing_dirty_bytes() {
    let fixture = Fixture::new();
    fixture.init_git();
    fs::create_dir(fixture.workspace().join("project")).unwrap();
    fixture.put("project/keep.txt", "committed\n");
    fixture.put("project/dirty.txt", "committed dirty\n");
    fixture.put("project/old.txt", "deleted by this task\n");
    fixture.put("project/untouched.txt", "committed untouched\n");
    fixture.put("outside.txt", "unchanged at task start");
    fixture.git(&["add", "."]);
    fixture.git(&["commit", "--quiet", "-m", "baseline"]);
    fixture.put("project/dirty.txt", "user's staged bytes\n");
    fixture.git(&["add", "project/dirty.txt"]);
    fixture.put("project/dirty.txt", "user's unstaged bytes\n");
    fixture.put("project/untouched.txt", "user's other work\n");
    let (run, mut undo) = fixture.begin_at(&fixture.workspace().join("project")).await;
    assert_eq!(undo.mode(), UndoMode::Git);

    fixture.put("project/keep.txt", "changed by a shell command\n");
    fixture.put("project/dirty.txt", "changed by the task\n");
    fixture.put("project/gen.txt", "new generated file\n");
    fixture.put("outside.txt", "outside the chosen scope");
    fs::remove_file(fixture.workspace().join("project/old.txt")).unwrap();
    // Even a task commit leaves recoverable file bytes.
    fixture.git(&["add", "project/keep.txt"]);
    fixture.git(&["commit", "--quiet", "-m", "agent commit"]);
    fixture.finish(&run, &mut undo).await;

    let records = fixture
        .db
        .list_workspace_undo_records(&fixture.conversation)
        .unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].status, UndoStatus::Ready);
    assert_eq!(
        records[0]
            .summary
            .files
            .iter()
            .map(|f| f.rel_path.as_str())
            .collect::<Vec<_>>(),
        ["dirty.txt", "gen.txt", "keep.txt", "old.txt"]
    );
    let outcome = fixture
        .db
        .revert_workspace_run(&fixture.conversation, &run)
        .unwrap();
    assert_eq!(outcome.status, UndoStatus::Reverted);
    assert_eq!(outcome.reverted_files.len(), 4);
    assert_eq!(fixture.read("project/keep.txt"), "committed\n");
    assert_eq!(fixture.read("project/dirty.txt"), "user's unstaged bytes\n");
    assert_eq!(fixture.read("project/old.txt"), "deleted by this task\n");
    assert_eq!(fixture.read("project/untouched.txt"), "user's other work\n");
    assert_eq!(fixture.read("outside.txt"), "outside the chosen scope");
    assert!(!fixture.workspace().join("project/gen.txt").exists());
    assert!(fixture
        .db
        .revert_workspace_run(&fixture.conversation, &run)
        .is_err());
}

#[tokio::test]
async fn git_checks_every_path_before_restoring_any_file() {
    let fixture = Fixture::new();
    fixture.init_git();
    fixture.put("keep.txt", "original");
    fixture.git(&["add", "."]);
    fixture.git(&["commit", "--quiet", "-m", "baseline"]);
    let (run, mut undo) = fixture.begin_at(&fixture.workspace()).await;
    fixture.put("keep.txt", "task");
    fixture.put("gen.txt", "generated");
    fixture.put("also.txt", "generated");
    fixture.finish(&run, &mut undo).await;
    fixture.put("keep.txt", "user edit after the task");
    fs::remove_file(fixture.workspace().join("also.txt")).unwrap();

    let outcome = fixture
        .db
        .revert_workspace_run(&fixture.conversation, &run)
        .unwrap();
    assert_eq!(outcome.status, UndoStatus::Conflict);
    assert_eq!(
        outcome
            .conflicts
            .iter()
            .map(|f| f.rel_path.as_str())
            .collect::<Vec<_>>(),
        ["also.txt", "keep.txt"]
    );
    assert!(outcome.reverted_files.is_empty());
    assert_eq!(fixture.read("keep.txt"), "user edit after the task");
    assert_eq!(fixture.read("gen.txt"), "generated");
    let records = fixture
        .db
        .list_workspace_undo_records(&fixture.conversation)
        .unwrap();
    assert_eq!(records[0].summary.conflicts.len(), 2);
}

#[tokio::test]
async fn non_git_records_first_write_ignores_outside_files_and_checks_conflicts() {
    let fixture = Fixture::new();
    let outside = fixture.dir.path().join("outside.txt");
    fs::write(&outside, "outside before").unwrap();
    fixture.put("file.txt", "before");
    let (run, mut undo) = fixture.begin_at(&fixture.workspace()).await;
    assert_eq!(undo.mode(), UndoMode::Snapshot);
    undo.capture_pre_write("../outside.txt").unwrap();
    undo.capture_pre_write(outside.to_str().unwrap()).unwrap();
    fs::write(&outside, "outside after").unwrap();
    undo.capture_pre_write(fixture.workspace().join("file.txt").to_str().unwrap())
        .unwrap();
    fixture.put("file.txt", "first new content");
    undo.capture_pre_write("./file.txt").unwrap();
    fixture.put("file.txt", "latest");
    undo.capture_pre_write("new.txt").unwrap();
    fixture.put("new.txt", "generated");
    fixture.put("shell.txt", "untracked by lightweight mode");
    fixture.finish(&run, &mut undo).await;

    let outcome = fixture
        .db
        .revert_workspace_run(&fixture.conversation, &run)
        .unwrap();
    assert_eq!(outcome.status, UndoStatus::Reverted);
    assert_eq!(outcome.reverted_files, ["file.txt", "new.txt"]);
    assert_eq!(fixture.read("file.txt"), "before");
    assert!(!fixture.workspace().join("new.txt").exists());
    assert_eq!(fixture.read("shell.txt"), "untracked by lightweight mode");
    assert_eq!(fs::read_to_string(outside).unwrap(), "outside after");

    let (run, mut undo) = fixture.begin_at(&fixture.workspace()).await;
    undo.capture_pre_write("file.txt").unwrap();
    fixture.put("file.txt", "task edit");
    fixture.finish(&run, &mut undo).await;
    fixture.put("file.txt", "user edit");
    let outcome = fixture
        .db
        .revert_workspace_run(&fixture.conversation, &run)
        .unwrap();
    assert_eq!(outcome.status, UndoStatus::Conflict);
    assert_eq!(outcome.conflicts[0].rel_path, "file.txt");
    assert_eq!(fixture.read("file.txt"), "user edit");
}

#[cfg(windows)]
#[tokio::test]
async fn windows_snapshots_normalize_absolute_and_missing_path_casing() {
    let fixture = Fixture::new();
    let root = dunce::canonicalize(fixture.workspace()).unwrap();
    let alternate_root: String = root
        .to_str()
        .unwrap()
        .chars()
        .map(|c| {
            if c.is_ascii_uppercase() {
                c.to_ascii_lowercase()
            } else {
                c.to_ascii_uppercase()
            }
        })
        .collect();
    fs::create_dir(root.join("subdir")).unwrap();
    fixture.put("existing.txt", "before");

    let (run, mut undo) = fixture.begin_at(&root).await;
    assert_eq!(undo.mode(), UndoMode::Snapshot);
    let alternate_file = Path::new(&alternate_root).join("existing.txt");
    undo.capture_pre_write(alternate_file.to_str().unwrap())
        .unwrap();
    fixture.put("existing.txt", "edited");

    undo.capture_pre_write("SubDir/nested/new.txt").unwrap();
    fs::create_dir(root.join("subdir/nested")).unwrap();
    fixture.put("subdir/nested/new.txt", "created");
    undo.capture_pre_write("subdir/nested/new.txt").unwrap();
    fixture.put("subdir/nested/new.txt", "edited again");
    fixture.finish(&run, &mut undo).await;

    let records = fixture
        .db
        .list_workspace_undo_records(&fixture.conversation)
        .unwrap();
    let files: Vec<_> = records[0]
        .summary
        .files
        .iter()
        .map(|file| (file.rel_path.as_str(), file.change_kind.as_str()))
        .collect();
    assert_eq!(
        files,
        [
            ("existing.txt", "modified"),
            ("subdir/nested/new.txt", "created")
        ]
    );

    let outcome = fixture
        .db
        .revert_workspace_run(&fixture.conversation, &run)
        .unwrap();
    assert_eq!(outcome.status, UndoStatus::Reverted);
    assert_eq!(
        outcome.reverted_files,
        ["existing.txt", "subdir/nested/new.txt"]
    );
    assert_eq!(fixture.read("existing.txt"), "before");
    assert!(!root.join("subdir/nested/new.txt").exists());
}

#[tokio::test]
async fn corrupt_snapshot_and_oversize_file_prevent_whole_run_revert() {
    let fixture = Fixture::new();
    let (run, mut undo) = fixture.begin_at(&fixture.workspace()).await;
    let oversized = fixture.workspace().join("oversized.txt");
    fs::File::create(&oversized)
        .unwrap()
        .set_len(16 * 1024 * 1024 + 1)
        .unwrap();
    fixture.put("modified.txt", "original");
    undo.capture_pre_write("oversized.txt").unwrap();
    undo.capture_pre_write("modified.txt").unwrap();
    undo.capture_pre_write("new.txt").unwrap();
    fixture.put("oversized.txt", "task edit");
    fixture.put("modified.txt", "task edit");
    fixture.put("new.txt", "generated");
    fixture.finish(&run, &mut undo).await;
    let records = fixture
        .db
        .list_workspace_undo_records(&fixture.conversation)
        .unwrap();
    assert_eq!(records[0].summary.omitted_count, 1);
    let name = records[0].summary.files[0]
        .pre_snapshot_file
        .as_deref()
        .unwrap();
    fs::write(
        fixture
            .db
            .workspace_undo_dir()
            .unwrap()
            .join(&run)
            .join("pre")
            .join(name),
        "corrupted",
    )
    .unwrap();

    let outcome = fixture
        .db
        .revert_workspace_run(&fixture.conversation, &run)
        .unwrap();
    assert_eq!(outcome.status, UndoStatus::Conflict);
    assert_eq!(outcome.conflicts.len(), 2);
    assert_eq!(fixture.read("new.txt"), "generated");
    assert_eq!(fixture.read("modified.txt"), "task edit");
}

#[tokio::test]
async fn unchanged_git_worktree_with_unborn_head_leaves_no_record() {
    let fixture = Fixture::new();
    fixture.init_git();
    fixture.put("dirty.txt", "untracked");
    let (run, mut undo) = fixture.begin_at(&fixture.workspace()).await;
    assert_eq!(undo.mode(), UndoMode::Git);
    fixture.finish(&run, &mut undo).await;
    assert!(fixture
        .db
        .list_workspace_undo_records(&fixture.conversation)
        .unwrap()
        .is_empty());
    assert!(!fixture.db.workspace_undo_dir().unwrap().join(run).exists());
}

#[tokio::test]
async fn link_to_an_external_directory_cannot_be_snapshotted_or_restored_through() {
    let fixture = Fixture::new();
    let outside = fixture.dir.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("file.txt"), "external bytes").unwrap();

    let parent = fixture.workspace().join("alias");
    fs::create_dir(&parent).unwrap();
    fixture.put("alias/file.txt", "baseline");
    let (run, mut undo) = fixture.begin_at(&fixture.workspace()).await;
    undo.capture_pre_write("alias/file.txt").unwrap();
    fixture.put("alias/file.txt", "task edit");
    fixture.finish(&run, &mut undo).await;

    fs::remove_file(parent.join("file.txt")).unwrap();
    fs::remove_dir(&parent).unwrap();
    #[cfg(windows)]
    {
        let output = Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(&parent)
            .arg(&outside)
            .output()
            .unwrap();
        assert!(output.status.success(), "{:?}", output);
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, &parent).unwrap();

    assert!(undo.capture_pre_write("alias/file.txt").is_err());
    assert!(fixture
        .db
        .read_workspace_undo_diff(&fixture.conversation, &run, "alias/file.txt")
        .is_err());
    let single = fixture
        .db
        .revert_workspace_file(&fixture.conversation, &run, "alias/file.txt")
        .unwrap();
    assert_eq!(single.status, UndoStatus::Conflict);
    assert_eq!(single.conflicts[0].rel_path, "alias/file.txt");
    let outcome = fixture
        .db
        .revert_workspace_run(&fixture.conversation, &run)
        .unwrap();
    assert_eq!(outcome.status, UndoStatus::Conflict);
    assert_eq!(outcome.conflicts[0].rel_path, "alias/file.txt");
    assert_eq!(
        fs::read_to_string(outside.join("file.txt")).unwrap(),
        "external bytes"
    );
}

#[tokio::test]
async fn overlapping_task_changes_are_not_attributed_to_one_run() {
    let fixture = Fixture::new();
    fixture.put("shared.txt", "baseline");
    let (first_run, mut first) = fixture.begin_at(&fixture.workspace()).await;
    first.capture_pre_write("shared.txt").unwrap();
    fixture.put("shared.txt", "first edit");

    let (second_run, mut second) = fixture.begin_at(&fixture.workspace()).await;
    second.capture_pre_write("shared.txt").unwrap();
    fixture.put("shared.txt", "second edit");
    fixture.finish(&first_run, &mut first).await;
    fixture.finish(&second_run, &mut second).await;

    let records = fixture
        .db
        .list_workspace_undo_records(&fixture.conversation)
        .unwrap();
    assert_eq!(records.len(), 2);
    assert!(records
        .iter()
        .all(|record| record.status == UndoStatus::Unavailable));
    assert!(fixture
        .db
        .revert_workspace_run(&fixture.conversation, &first_run)
        .is_err());
    assert_eq!(fixture.read("shared.txt"), "second edit");
}

#[tokio::test]
async fn files_ignored_at_baseline_cannot_be_deleted_as_new_files() {
    let fixture = Fixture::new();
    fixture.init_git();
    fixture.put(".gitignore", "cache/\n");
    fs::create_dir(fixture.workspace().join("cache")).unwrap();
    fixture.put("cache/existing.txt", "user bytes");
    fixture.git(&["add", ".gitignore"]);
    fixture.git(&["commit", "--quiet", "-m", "baseline"]);
    let (run, mut undo) = fixture.begin_at(&fixture.workspace()).await;
    fixture.git(&["add", "-f", "cache/existing.txt"]);
    fixture.finish(&run, &mut undo).await;

    let outcome = fixture
        .db
        .revert_workspace_run(&fixture.conversation, &run)
        .unwrap();
    assert_eq!(outcome.status, UndoStatus::Conflict);
    assert_eq!(outcome.conflicts[0].rel_path, "cache/existing.txt");
    assert_eq!(fixture.read("cache/existing.txt"), "user bytes");
}

#[tokio::test]
async fn diff_uses_historical_before_and_after_images_across_runs() {
    let fixture = Fixture::new();
    fixture.put("file.txt", "first\nshared\n");
    let (a, mut first) = fixture.begin_at(&fixture.workspace()).await;
    first.capture_pre_write("file.txt").unwrap();
    fixture.put("file.txt", "second\nshared\n");
    fixture.finish(&a, &mut first).await;
    let (b, mut second) = fixture.begin_at(&fixture.workspace()).await;
    second.capture_pre_write("file.txt").unwrap();
    fixture.put("file.txt", "third\nshared\nadded\n");
    fixture.finish(&b, &mut second).await;

    let older = fixture
        .db
        .read_workspace_undo_diff(&fixture.conversation, &a, "file.txt")
        .unwrap();
    assert!(!older.current_matches_after);
    assert_eq!((older.added_lines, older.removed_lines), (1, 1));
    assert_eq!(
        older
            .lines
            .iter()
            .map(|line| (line.kind, line.text.as_str()))
            .collect::<Vec<_>>(),
        [
            ("remove", "first"),
            ("add", "second"),
            ("context", "shared")
        ]
    );
    let newer = fixture
        .db
        .read_workspace_undo_diff(&fixture.conversation, &b, "file.txt")
        .unwrap();
    assert!(newer.current_matches_after);
    assert_eq!((newer.added_lines, newer.removed_lines), (2, 1));
    assert_eq!(newer.lines.last().unwrap().new_line, Some(3));
}

#[tokio::test]
async fn single_file_rollback_is_independent_and_releases_the_run_after_the_last_file() {
    let fixture = Fixture::new();
    fixture.put("a.txt", "A old");
    fixture.put("b.txt", "B old");
    let (run, mut session) = fixture.begin_at(&fixture.workspace()).await;
    session.capture_pre_write("a.txt").unwrap();
    session.capture_pre_write("b.txt").unwrap();
    fixture.put("a.txt", "A new");
    fixture.put("b.txt", "B new");
    fixture.finish(&run, &mut session).await;

    fixture.put("a.txt", "user override");
    let diff = fixture
        .db
        .read_workspace_undo_diff(&fixture.conversation, &run, "a.txt")
        .unwrap();
    assert!(!diff.current_matches_after);
    let conflict = fixture
        .db
        .revert_workspace_file(&fixture.conversation, &run, "a.txt")
        .unwrap();
    assert_eq!(conflict.status, UndoStatus::Conflict);
    assert_eq!(conflict.conflicts[0].rel_path, "a.txt");
    assert_eq!(fixture.read("a.txt"), "user override");

    fixture.put("a.txt", "A new");
    let a = fixture
        .db
        .revert_workspace_file(&fixture.conversation, &run, "a.txt")
        .unwrap();
    assert_eq!(a.status, UndoStatus::Ready);
    assert_eq!(a.reverted_files, ["a.txt"]);
    assert_eq!(fixture.read("a.txt"), "A old");
    assert_eq!(fixture.read("b.txt"), "B new");
    let records = fixture
        .db
        .list_workspace_undo_records(&fixture.conversation)
        .unwrap();
    assert!(records[0].summary.files[0].reverted);
    assert!(!records[0].summary.files[1].reverted);
    let b = fixture
        .db
        .revert_workspace_file(&fixture.conversation, &run, "b.txt")
        .unwrap();
    assert_eq!(b.status, UndoStatus::Reverted);
    assert_eq!(fixture.read("b.txt"), "B old");
}

#[tokio::test]
async fn diff_reports_binary_truncated_and_legacy_records_with_real_data() {
    let fixture = Fixture::new();
    fixture.put("legacy.txt", "old\n");
    fixture.put("big.txt", &"keep\n".repeat(4100));
    let (run, mut session) = fixture.begin_at(&fixture.workspace()).await;
    session.capture_pre_write("binary.dat").unwrap();
    session.capture_pre_write("legacy.txt").unwrap();
    session.capture_pre_write("big.txt").unwrap();
    fs::write(fixture.workspace().join("binary.dat"), b"\x00\xfe").unwrap();
    fixture.put("legacy.txt", "new\n");
    fixture.put("big.txt", &format!("changed\n{}", "keep\n".repeat(4099)));
    fixture.finish(&run, &mut session).await;

    let binary = fixture
        .db
        .read_workspace_undo_diff(&fixture.conversation, &run, "binary.dat")
        .unwrap();
    assert!(binary.is_binary && binary.lines.is_empty());
    let big = fixture
        .db
        .read_workspace_undo_diff(&fixture.conversation, &run, "big.txt")
        .unwrap();
    assert!(big.truncated && !big.is_binary);
    assert_eq!((big.added_lines, big.removed_lines), (1, 1));

    let raw = rusqlite::Connection::open(fixture.dir.path().join("chat.sqlite")).unwrap();
    let summary: String = raw
        .query_row(
            "SELECT summary_json FROM workspace_undo_records WHERE run_id=?",
            [&run],
            |row| row.get(0),
        )
        .unwrap();
    let mut summary: serde_json::Value = serde_json::from_str(&summary).unwrap();
    for file in summary["files"].as_array_mut().unwrap() {
        let props = file.as_object_mut().unwrap();
        props.remove("postSnapshotFile");
        props.remove("reverted");
    }
    raw.execute(
        "UPDATE workspace_undo_records SET summary_json=? WHERE run_id=?",
        rusqlite::params![summary.to_string(), run],
    )
    .unwrap();
    assert!(
        fixture
            .db
            .read_workspace_undo_diff(&fixture.conversation, &run, "legacy.txt")
            .unwrap()
            .current_matches_after
    );
    fixture.put("legacy.txt", "user edit");
    assert!(fixture
        .db
        .read_workspace_undo_diff(&fixture.conversation, &run, "legacy.txt")
        .is_err());
    assert_eq!(
        fixture
            .db
            .revert_workspace_file(&fixture.conversation, &run, "legacy.txt")
            .unwrap()
            .status,
        UndoStatus::Conflict
    );
    fixture.put("legacy.txt", "new\n");
    fixture
        .db
        .revert_workspace_file(&fixture.conversation, &run, "legacy.txt")
        .unwrap();
    assert_eq!(fixture.read("legacy.txt"), "old\n");
    fixture
        .db
        .revert_workspace_run(&fixture.conversation, &run)
        .unwrap();
    assert!(!fixture.workspace().join("binary.dat").exists());
}

#[tokio::test]
async fn disjoint_workspace_under_shared_ancestor_git_repo_falls_back_to_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    for args in [
        &["init", "--quiet"][..],
        &["config", "user.name", "Hino Fixture"][..],
        &["config", "user.email", "hino@example.test"][..],
    ] {
        let output = Command::new("git")
            .current_dir(repo)
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}");
    }
    fs::write(repo.join(".gitignore"), ".local/\n").unwrap();

    let data_dir = repo.join(".local").join("profiles").join("dev").join("data");
    let workspace = data_dir.join("claude-workspace");
    fs::create_dir_all(&workspace).unwrap();
    let db = Db::open(&data_dir.join("chat.sqlite")).unwrap();
    let conversation = db.new_conversation(None).unwrap().id;
    let storage = db.workspace_undo_dir().unwrap();

    // Overlapping workspace (the outer repo itself containing storage) must still be rejected.
    let overlap_err = WorkspaceUndoSession::begin_run(repo, &storage, &id())
        .await
        .err()
        .expect("overlapping workspace must fail");
    assert!(overlap_err.contains("重叠"), "{overlap_err}");

    // Disjoint sibling workspace under the same ancestor Git repo must fall back to Snapshot mode.
    let run = id();
    let (assistant, _, _, _) = db.start_turn(&conversation, "claude-code", "edit").unwrap();
    db.create_agent_run(&run, &conversation, "hino", &assistant, "claude_sdk", "Fixture")
        .unwrap();
    let mut undo = WorkspaceUndoSession::begin_run(&workspace, &storage, &run)
        .await
        .unwrap();
    assert_eq!(undo.mode(), UndoMode::Snapshot);
    undo.register(&db, &conversation).unwrap();
    undo.capture_baseline().await.unwrap();

    let file = workspace.join("note.txt");
    fs::write(&file, "before").unwrap();
    undo.capture_pre_write("note.txt").unwrap();
    fs::write(&file, "after").unwrap();
    let summary = undo.finalize_run().await;
    undo.publish(&db, summary).unwrap();
    db.finish_agent_run(&run, "complete", None, None, None).unwrap();

    let outcome = db.revert_workspace_run(&conversation, &run).unwrap();
    assert_eq!(outcome.status, UndoStatus::Reverted);
    assert_eq!(fs::read_to_string(&file).unwrap(), "before");
}
