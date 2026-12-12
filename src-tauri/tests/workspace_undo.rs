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
