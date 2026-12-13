mod actions;
pub mod cdp;
pub mod commands;
pub mod mcp;
pub mod policy;
mod runtime;

pub use crate::tool_permission::AgentPermissionMode;
pub use actions::{Action, BrowserInputEvent, Direction, Extract, NavAction, Step, TabAction};
pub use runtime::{isolated_profile, BrowserManager, BrowserViewState, Control};
pub(crate) use runtime::{no_reparse, Download, DownloadOwner};

pub(crate) fn publish_download(
    db: &crate::db::Db,
    download: Download,
) -> Result<crate::models::Artifact, String> {
    let owner = download.owner;
    let exists: bool = db
        .conn()
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM agent_runs WHERE id=? AND conversation_id=? AND bot_id=?)",
            rusqlite::params![owner.run, owner.conversation, owner.bot],
            |row| row.get(0),
        )
        .map_err(|error| format!("Browser download ownership: {error}"))?;
    if !exists {
        return Err("The browser download's conversation or run no longer exists.".into());
    }
    let root = db.artifacts_dir()?;
    no_reparse(&root)?;
    no_reparse(&download.path)?;
    let file = std::path::Path::new(&download.name);
    let (kind, mime, _) = crate::artifacts::classify_file(file);
    let id = uuid::Uuid::new_v4().to_string();
    let filename = match file.extension().and_then(|extension| extension.to_str()) {
        Some(extension) => format!("{id}.{extension}"),
        None => id,
    };
    let target = root.join(&filename);
    let size = download
        .path
        .metadata()
        .map_err(|error| format!("Browser download metadata: {error}"))?
        .len();
    std::fs::rename(&download.path, &target)
        .map_err(|error| format!("Browser artifact move: {error}"))?;
    let title = crate::claude_sdk::redact(&download.name, &owner.secrets);
    match db.register_artifact(
        &owner.conversation,
        &owner.bot,
        Some(&owner.run),
        owner.message.as_deref(),
        kind,
        &title,
        mime,
        size,
        &filename,
        "managed",
    ) {
        Ok(artifact) => Ok(artifact),
        Err(store) => match std::fs::rename(&target, &download.path) {
            Ok(()) => Err(store),
            Err(restore) => Err(format!("{store}; browser download rollback: {restore}")),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_browser_download_is_a_managed_conversation_artifact() {
        let home = tempfile::tempdir().unwrap();
        let db = crate::db::Db::open(&home.path().join("chat.sqlite")).unwrap();
        let conversation = db.new_conversation(None).unwrap();
        let (message, _, _, _) = db
            .start_turn(&conversation.id, "claude-code", "fixture")
            .unwrap();
        db.create_agent_run(
            "browser-run",
            &conversation.id,
            "hino",
            &message,
            "claude_sdk",
            "fixture",
        )
        .unwrap();
        let path = home.path().join("isolated-download");
        std::fs::write(&path, "fixture download").unwrap();
        let artifact = publish_download(
            &db,
            Download {
                owner: DownloadOwner {
                    conversation: conversation.id.clone(),
                    bot: "hino".into(),
                    run: "browser-run".into(),
                    message: Some(message),
                    secrets: vec!["fixture-token".into()],
                },
                path: path.clone(),
                name: "fixture-token.txt".into(),
            },
        )
        .unwrap();
        assert!(!path.exists());
        assert_eq!(artifact.title, "<redacted>.txt");
        assert_eq!(
            db.list_artifacts(&conversation.id).unwrap()[0].id,
            artifact.id
        );
        assert_eq!(
            std::fs::read_to_string(db.resolve_artifact_path(&artifact).unwrap()).unwrap(),
            "fixture download"
        );
    }
}
