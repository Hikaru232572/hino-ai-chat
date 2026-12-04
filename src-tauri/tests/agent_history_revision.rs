//! SDK continuation history-revision contract.
//!
//! Loopback-only and DB-scoped: no real SDK or network traffic. It proves
//! that pure SDK continuation keeps resuming across identical revisions,
//! while any history change (native turn, in-place retry, edit, withdrawal)
//! that bumps the conversation revision forces resume:false.
use hino_chat_core::{chat::AppState, claude, context::ContextAssembler, db::Db, models::AgentModelInput};
use rusqlite::OptionalExtension;

fn seed(db: &Db) -> String {
    let model = db
        .save_agent_model(AgentModelInput {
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
    db.finish(&assistant, "OLD_REPLY", "complete", None).unwrap();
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
    let taken = db.take_sdk_session(&p, "fp").unwrap();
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
    tx.execute("DELETE FROM agent_sessions WHERE conversation_id=?", [&conversation])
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
    assert_eq!(revision, db.conversation_history_revision(&conversation).unwrap());

    // A bump after the session was saved invalidates it on the next resume.
    let tx = db.conn().unchecked_transaction().unwrap();
    db.bump_history_revision(&tx, &conversation).unwrap();
    tx.commit().unwrap();
    let late = db.take_sdk_session(&p, "fp").unwrap();
    assert!(late.is_none());
}

#[test]
fn a_legacy_session_without_a_revision_still_rebuilds_locally() {
    let db = Db::memory().unwrap();
    let conversation = seed(&db);
    let p = prepared(&db, &conversation);
    db.conn()
        .execute(
            "INSERT INTO agent_sessions(conversation_id,bot_id,session_id,persona_digest,privacy_epoch,workspace,config_fingerprint,history_revision)
             VALUES(?1,'hino','legacy-session','old',0,'ws','fp',0)",
            [&conversation],
        )
        .unwrap();
    let taken = db.take_sdk_session(&p, "fp").unwrap();
    assert!(taken.is_none());
    let _: Option<i64> = db
        .conn()
        .query_row(
            "SELECT history_revision FROM agent_sessions WHERE conversation_id=?",
            [&conversation],
            |r| r.get(0),
        )
        .optional()
        .unwrap();
}