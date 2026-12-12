//! SDK continuation history-revision contract.
//!
//! Loopback-only and DB-scoped: no real SDK or network traffic. It proves
//! that pure SDK continuation keeps resuming across identical revisions,
//! while any history change (native turn, in-place retry, edit, withdrawal)
//! that bumps the conversation revision forces resume:false.
use hino_chat_core::{claude, context::ContextAssembler, db::Db, models::AgentModelInput};

fn seed(db: &Db) -> String {
    let model = db
        .save_agent_model(AgentModelInput {
            profile: Default::default(),
            id: None,
            name: "Fixture".into(),
            provider: "custom".into(),
            base_url: "http://127.0.0.1:1/v1".into(),
            model_id: "fixture-model".into(),
            api_key: Some("key".into()),
        })
        .unwrap();
    db.activate_agent_model(&model.id).unwrap();
    db.set_setting("agent_runtime", "print").unwrap();
    let conversation = db.new_conversation(None).unwrap().id;
    let (assistant, _, _, _) = db
        .start_turn(&conversation, claude::MODEL, "OLD_RECORD")
        .unwrap();
    db.finish(&assistant, "OLD_REPLY", "complete", None)
        .unwrap();
    conversation
}

fn prepared(db: &Db, conversation: &str) -> hino_chat_core::context::PreparedContext {
    let input = db
        .context_input(conversation, claude::MODEL, "SYNTHETIC")
        .unwrap();
    ContextAssembler::assemble(input, None).unwrap()
}

fn allow_history(db: &Db) {
    let preview = db.memory_chat_authorization("hino", "claude-code").unwrap();
    db.set_memory_chat_authorization("hino", "claude-code", Some(&preview.confirmation))
        .unwrap();
}

#[test]
fn pure_sdk_continuation_resumes_across_identical_revisions() {
    let db = Db::memory().unwrap();
    let conversation = seed(&db);
    allow_history(&db);
    let p = prepared(&db, &conversation);
    let session = "session-a";
    db.register_sdk_context(&p, session, "root").unwrap();
    db.save_agent_session(&p, session, "fp").unwrap();
    assert_eq!(db.conversation_history_revision(&conversation).unwrap(), 0);

    // A second identical turn takes the same session (pure SDK chat stays in
    // the continuation loop; the SDK is the only history source).
    let taken = db.take_sdk_session(&p, "fp").unwrap();
    assert_eq!(taken.as_deref(), Some(session));
}

#[test]
fn any_history_bump_forces_resume_false_on_the_next_turn() {
    let db = Db::memory().unwrap();
    let conversation = seed(&db);
    allow_history(&db);
    let p = prepared(&db, &conversation);
    let session = "session-b";
    db.register_sdk_context(&p, session, "root").unwrap();
    db.save_agent_session(&p, session, "fp").unwrap();

    // A native-model turn commits its text into the same conversation: the
    // history the old SDK session covered is no longer current.
    let tx = db.conn().unchecked_transaction().unwrap();
    db.bump_history_revision(&tx, &conversation).unwrap();
    tx.commit().unwrap();
    assert_eq!(db.conversation_history_revision(&conversation).unwrap(), 1);

    // The saved session must not resume; the host rebuilds context locally.
    let next = prepared(&db, &conversation);
    let taken = db.take_sdk_session(&next, "fp").unwrap();
    assert!(taken.is_none());
}

#[test]
fn an_in_place_retry_bumps_and_invalidates_the_old_session_in_one_transaction() {
    let db = Db::memory().unwrap();
    let conversation = seed(&db);
    allow_history(&db);
    let p = prepared(&db, &conversation);
    let session = "session-c";
    db.register_sdk_context(&p, session, "root").unwrap();
    db.save_agent_session(&p, session, "fp").unwrap();

    // Simulate the retry path used by commit_submission: it deletes the old
    // session and bumps the revision inside the same transaction.
    let tx = db.conn().unchecked_transaction().unwrap();
    tx.execute(
        "DELETE FROM agent_sessions WHERE conversation_id=?",
        [&conversation],
    )
    .unwrap();
    db.bump_history_revision(&tx, &conversation).unwrap();
    tx.commit().unwrap();

    let p = prepared(&db, &conversation);
    assert!(db.take_sdk_session(&p, "fp").unwrap().is_none());
}

#[test]
fn saved_sessions_claim_only_the_revision_they_covered() {
    let db = Db::memory().unwrap();
    let conversation = seed(&db);
    allow_history(&db);
    let p = prepared(&db, &conversation);

    // The revision saved must equal the revision the session covered.
    let session = "session-d";
    db.register_sdk_context(&p, session, "root").unwrap();
    db.save_agent_session(&p, session, "fp").unwrap();
    let revision: i64 = db
        .conn()
        .query_row(
            "SELECT history_revision FROM agent_sessions WHERE session_id=?",
            [session],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        revision,
        db.conversation_history_revision(&conversation).unwrap()
    );

    // A bump after the session was saved invalidates it on the next resume.
    let tx = db.conn().unchecked_transaction().unwrap();
    db.bump_history_revision(&tx, &conversation).unwrap();
    tx.commit().unwrap();
    let next = prepared(&db, &conversation);
    let late = db.take_sdk_session(&next, "fp").unwrap();
    assert!(late.is_none());
}

#[test]
fn a_late_sdk_completion_does_not_publish_a_session_for_newer_history() {
    let db = Db::memory().unwrap();
    let conversation = seed(&db);
    allow_history(&db);
    let started = prepared(&db, &conversation);
    let session = "late-session";
    db.register_sdk_context(&started, session, "root").unwrap();

    let tx = db.conn().unchecked_transaction().unwrap();
    db.bump_history_revision(&tx, &conversation).unwrap();
    tx.commit().unwrap();
    db.save_agent_session(&started, session, "fp").unwrap();

    let next = prepared(&db, &conversation);
    assert!(db.take_sdk_session(&next, "fp").unwrap().is_none());
}

#[test]
fn sdk_does_not_start_with_context_prepared_before_a_history_change() {
    let db = Db::memory().unwrap();
    let conversation = seed(&db);
    allow_history(&db);
    let stale = prepared(&db, &conversation);
    let tx = db.conn().unchecked_transaction().unwrap();
    db.bump_history_revision(&tx, &conversation).unwrap();
    tx.commit().unwrap();

    assert!(db.take_sdk_session(&stale, "fp").is_err());
    let fresh = prepared(&db, &conversation);
    assert!(db.take_sdk_session(&fresh, "fp").unwrap().is_none());
}

#[test]
fn editing_a_completed_answer_invalidates_the_existing_sdk_session() {
    let db = Db::memory().unwrap();
    let conversation = seed(&db);
    allow_history(&db);
    let p = prepared(&db, &conversation);
    db.register_sdk_context(&p, "before-edit", "root").unwrap();
    db.save_agent_session(&p, "before-edit", "fp").unwrap();
    let assistant = db.messages(&conversation, None).unwrap().pop().unwrap().id;
    db.finish(&assistant, "EDITED_ANSWER", "complete", None)
        .unwrap();

    let next = prepared(&db, &conversation);
    assert!(next
        .messages()
        .iter()
        .any(|message| message.content == "EDITED_ANSWER"));
    assert!(db.take_sdk_session(&next, "fp").unwrap().is_none());
}

#[test]
fn a_legacy_session_without_a_revision_still_rebuilds_locally() {
    let db = Db::memory().unwrap();
    let conversation = seed(&db);
    allow_history(&db);
    let p = prepared(&db, &conversation);
    let session = "legacy-session";
    db.register_sdk_context(&p, session, "root").unwrap();
    db.save_agent_session(&p, session, "fp").unwrap();
    // Keep all of the row's other eligibility data exactly as a valid session.
    db.conn()
        .execute(
            "UPDATE agent_sessions SET history_revision=-1 WHERE session_id=?",
            [session],
        )
        .unwrap();
    assert!(db.take_sdk_session(&p, "fp").unwrap().is_none());
}

#[test]
fn native_turn_links_its_attachment_source_and_refuses_commit_after_withdrawal() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("chat.sqlite")).unwrap();
    let conversation = seed(&db);
    allow_history(&db);
    let source = db.messages(&conversation, None).unwrap()[0].id.clone();
    let asset = hino_chat_core::models::id();
    let key = format!("{asset}.txt");
    let bytes = b"synthetic file";
    let storage = dir.path().join("attachments");
    std::fs::create_dir_all(&storage).unwrap();
    std::fs::write(storage.join(&key), bytes).unwrap();
    db.conn().execute(
        "INSERT INTO attachments(id,bot_id,source_message_id,name,media_type,byte_size,storage_key,created_at)
         VALUES(?1,'hino',?2,'synthetic.txt','text/plain',?3,?4,0)",
        rusqlite::params![asset, source, bytes.len() as i64, key],
    ).unwrap();
    db.conn()
        .execute(
            "INSERT INTO message_attachments(message_id,attachment_id,position) VALUES(?,?,0)",
            rusqlite::params![source, asset],
        )
        .unwrap();

    let output = db
        .commit_native_turn_with_assets(
            &conversation,
            "hino",
            "Native",
            "Read the attachment",
            &["NATIVE_ASSET_REPLY".into()],
            std::slice::from_ref(&asset),
        )
        .unwrap();
    let provenance: String = db.conn().query_row(
        "SELECT source_message_id FROM attachment_dependencies WHERE message_id=? AND attachment_id=?",
        rusqlite::params![output, asset], |row| row.get(0),
    ).unwrap();
    assert_eq!(provenance, source);

    db.conn()
        .execute(
            "INSERT INTO message_ai_state(message_id,bot_id,ai_allowed) VALUES(?,'hino',0)",
            [&source],
        )
        .unwrap();
    let revision = db.conversation_history_revision(&conversation).unwrap();
    assert!(db
        .commit_native_turn_with_assets(
            &conversation,
            "hino",
            "Native",
            "No longer authorized",
            &["MUST_NOT_PUBLISH".into()],
            &[asset],
        )
        .is_err());
    assert_eq!(
        db.conversation_history_revision(&conversation).unwrap(),
        revision
    );
    assert!(db
        .messages(&conversation, None)
        .unwrap()
        .iter()
        .all(|message| message.content != "MUST_NOT_PUBLISH"));
    assert!(prepared(&db, &conversation)
        .messages()
        .iter()
        .all(|message| message.content != "NATIVE_ASSET_REPLY"));
}

#[test]
fn typed_native_output_preserves_part_order_and_scopes_bytes_after_reopen() {
    use base64::Engine;
    use hino_chat_core::models::{
        MessagePart, NativeMessageMetadata, NativeOutput, NativeOutputPart, NativeSource,
    };

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("chat.sqlite");
    let db = Db::open(&path).unwrap();
    let conversation = seed(&db);
    let other = db.new_conversation(None).unwrap().id;
    let image = base64::engine::general_purpose::STANDARD.decode(
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAACklEQVR4nGMAAQAABQABDQottAAAAABJRU5ErkJggg=="
    ).unwrap();
    let mid = db
        .commit_native_turn_with_output(
            &conversation,
            "hino",
            "Native",
            "Render",
            &[],
            &NativeOutput {
                parts: vec![
                    NativeOutputPart::Text("First".into()),
                    NativeOutputPart::Image {
                        media_type: "image/png".into(),
                        bytes: image.clone(),
                    },
                    NativeOutputPart::Text("Last".into()),
                ],
                metadata: NativeMessageMetadata {
                    sources: vec![
                        NativeSource {
                            url: "https://example.test/page".into(),
                            title: Some("Reference".into()),
                        },
                        NativeSource {
                            url: "file:///private.txt".into(),
                            title: None,
                        },
                    ],
                    ..Default::default()
                },
                ..Default::default()
            },
        )
        .unwrap();
    drop(db);

    let db = Db::open(&path).unwrap();
    let messages = db.messages(&conversation, None).unwrap();
    let message = messages.iter().find(|message| message.id == mid).unwrap();
    let Some(
        [MessagePart::Text { text: first }, MessagePart::Image { asset_id, .. }, MessagePart::Text { text: last }],
    ) = message.parts.as_deref()
    else {
        panic!("unexpected part order: {:?}", message.parts)
    };
    assert_eq!((first.as_str(), last.as_str()), ("First", "Last"));
    assert_eq!(message.native_metadata.as_ref().unwrap().sources.len(), 1);
    assert_eq!(
        db.native_message_asset(&conversation, &mid, asset_id)
            .unwrap()
            .bytes,
        image
    );
    assert!(db.native_message_asset(&other, &mid, asset_id).is_err());

    db.conn()
        .execute(
            "INSERT INTO message_ai_state(message_id,bot_id,ai_allowed) VALUES(?,'hino',0)",
            [&mid],
        )
        .unwrap();
    assert!(db
        .native_message_asset(&conversation, &mid, asset_id)
        .is_err());
    let messages = db.messages(&conversation, None).unwrap();
    assert!(messages
        .iter()
        .find(|message| message.id == mid)
        .unwrap()
        .parts
        .is_none());
}

#[test]
fn truncated_native_text_is_visible_without_entering_the_sdk_projection() {
    use hino_chat_core::models::{NativeOutput, NativeOutputPart, NativeTurnStatus};

    let db = Db::memory().unwrap();
    let conversation = seed(&db);
    let mid = db
        .commit_native_turn_with_output(
            &conversation,
            "hino",
            "Native",
            "Input",
            &[],
            &NativeOutput {
                parts: vec![NativeOutputPart::Text("TRUNCATED_NATIVE".into())],
                status: NativeTurnStatus::Truncated,
                ..Default::default()
            },
        )
        .unwrap();
    let messages = db.messages(&conversation, None).unwrap();
    let message = messages.iter().find(|message| message.id == mid).unwrap();
    assert_eq!(message.status, "truncated");
    assert!(message.parts.is_some());
    assert!(prepared(&db, &conversation)
        .messages()
        .iter()
        .all(|message| message.content != "TRUNCATED_NATIVE"));
}
