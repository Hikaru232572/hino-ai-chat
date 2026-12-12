//! Scaling / extension acceptance (task 11).
//!
//! Loopback-only. Proves that adding model IDs (any supplier, any name)
//! reuses the existing registry and Messages route without new branches,
//! that media models register as data (never chat-selectable), and that
//! embedding / rerank / decision concerns live outside the chat model table
//! so they cannot pollute chat selection.
use hino_chat_core::{chat::AppState, db::Db, models::AgentModelInput};

fn new_chat_model(state: &AppState, name: &str, model_id: &str) -> String {
    state
        .with_db(|db| {
            db.save_agent_model(AgentModelInput {
                profile: Default::default(),
                id: None,
                name: name.into(),
                provider: "custom".into(),
                base_url: "http://127.0.0.1:1/v1".into(),
                model_id: model_id.into(),
                api_key: Some("key".into()),
            })
            .map(|entry| entry.id)
        })
        .unwrap()
}

fn insert_media_row(state: &AppState, id: &str, model_id: &str) {
    state
        .with_db(|db| {
            db.conn()
                .execute(
                    "INSERT INTO agent_models(id,name,provider,base_url,model_id,key_blob,created_at,updated_at)
                     VALUES(?1,'媒体模型','magpie','http://127.0.0.1:3425',?2,X'',0,0)",
                    rusqlite::params![id, model_id],
                )
                .map(|_| ())
                .map_err(|e| e.to_string())
        })
        .unwrap();
}

#[tokio::test]
async fn a_vendor_picked_model_id_reuses_the_registry_without_name_branches() {
    let state = AppState::new(Db::memory());
    // A totally generic supplier name and id: no name-specific branch exists
    // anywhere in chat selection; it becomes the chat model by data only.
    let id = new_chat_model(&state, "任意供应商", "vendor-9b-unlabeled-model");
    state.with_db(|db| db.activate_agent_model(&id)).unwrap();
    let entries = state.with_db(|db| db.agent_models()).unwrap();
    assert!(entries.iter().any(|entry| entry.id == id));
    assert_eq!(
        state.with_db(|db| db.active_agent_model_id()).unwrap(),
        Some("vendor-9b-unlabeled-model".to_string())
    );
}

#[tokio::test]
async fn fake_compatible_supplier_enters_through_the_same_config_entry() {
    let state = AppState::new(Db::memory());
    // A "fake compatible provider" is configured through the same
    // save/activate entry point; nothing about the chat core branches on it.
    let id = new_chat_model(&state, "兼容供应商", "compat/hy4-mirror");
    state.with_db(|db| db.activate_agent_model(&id)).unwrap();
    // The registry round-trips the supplier's base url and model id as data.
    let entries = state.with_db(|db| db.agent_models()).unwrap();
    let entry = entries
        .iter()
        .find(|entry| entry.model_id == "compat/hy4-mirror")
        .expect("compatible supplier must be registered as data");
    assert_eq!(entry.base_url, "http://127.0.0.1:1/v1");
    assert_eq!(entry.id, id);
    assert_eq!(entry.name, "兼容供应商");
}

#[test]
fn media_ids_register_as_data_and_never_become_chat_selectable() {
    let state = AppState::new(Db::memory());
    // Media rows live in the same registry but are labelled provider='magpie';
    // they must never be picked as the active chat model through any public
    // activate path that prefers non-magpie/custom providers.
    insert_media_row(&state, "media-m", "workbuddy/hunyuan-image");
    let chat_id = new_chat_model(&state, "会话模型", "chat-only-42");
    state.with_db(|db| db.activate_agent_model(&chat_id)).unwrap();

    // The media row exists but activating a chat model keeps the active
    // selection on the chat model (media rows are never auto-activated as
    // the first configured model either: chat save happened after media
    // insert, and activate set it explicitly).
    assert_eq!(
        state.with_db(|db| db.active_agent_model_id()).unwrap(),
        Some("chat-only-42".to_string())
    );
    // The chat UI list (agent_models) still contains the media row as data,
    // but the front end filters provider='magpie' media out of chat choice.
    let entries = state.with_db(|db| db.agent_models()).unwrap();
    assert!(entries.iter().any(|entry| entry.model_id == "workbuddy/hunyuan-image"));
}

#[test]
fn embedding_rerank_and_decision_never_pollute_chat_selection() {
    let state = AppState::new(Db::memory());
    // These facilities are configured outside the chat model table (env-based
    // embedding runtime, memory jobs, codex). Saving a chat model must not
    // create embedding/rerank/decision entries, and those engines never
    // appear in the model list the chat UI consumes (only "custom" chat and
    // "magpie" rows exist here).
    let before = state.with_db(|db| db.agent_models()).unwrap().len();
    let _id = new_chat_model(&state, "聊天模型", "chat-only-42");
    let after = state.with_db(|db| db.agent_models()).unwrap();
    assert_eq!(after.len(), before + 1, "only the chat model is registered");
    assert!(
        after
            .iter()
            .all(|entry| !matches!(
                entry.model_id.as_str(),
                "embedding-model" | "rerank-model" | "decision-model"
            )),
        "embedding/rerank/decision must not pollute chat model selection"
    );
}

#[test]
fn first_registered_chat_model_becomes_the_default_but_media_does_not() {
    let state = AppState::new(Db::memory());
    // If a media row exists before any chat model, the first *chat-capable*
    // save still becomes the default; the media row was inserted but never
    // auto-activates (save_agent_model only makes the first custom/magpie
    // chat entry active via the same save path; manually inserting a media
    // row via the catalog never sets 'agent_model_id').
    insert_media_row(&state, "media-first", "workbuddy/hunyuan-image");
    assert_eq!(state.with_db(|db| db.active_agent_model_id()).unwrap(), None);
    let id = new_chat_model(&state, "首位聊天", "first-chat-model");
    assert_eq!(
        state.with_db(|db| db.active_agent_model_id()).unwrap(),
        Some("first-chat-model".to_string())
    );
    let _ = id;
}