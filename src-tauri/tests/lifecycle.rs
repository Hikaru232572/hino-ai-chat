use hino_chat_core::{chat::AppState, db::Db, models::*};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;
fn setup() -> (Arc<AppState>, String, String, String, String) {
    let db = Db::memory().unwrap();
    let p = db
        .save_provider(ProviderInput {
            id: None,
            name: "本机".into(),
            base_url: "http://localhost/v1".into(),
            api_key: None,
            models: vec![ModelInput {
                id: None,
                model_id: "mock".into(),
                name: "mock".into(),
            }],
        })
        .unwrap();
    let a = db
        .save_bot(BotInput {
            memory_mode: None,
            id: None,
            name: "A".into(),
            persona: "A".into(),
            avatar: AvatarChange::Keep,
        })
        .unwrap();
    let b = db
        .save_bot(BotInput {
            memory_mode: None,
            id: None,
            name: "B".into(),
            persona: "B".into(),
            avatar: AvatarChange::Keep,
        })
        .unwrap();
    let ac = db
        .new_bot_conversation(&a.id, Some(&p.models[0].id))
        .unwrap();
    let bc = db
        .new_bot_conversation(&b.id, Some(&p.models[0].id))
        .unwrap();
    (
        Arc::new(AppState::new(Ok(db))),
        a.id,
        ac.id,
        bc.id,
        p.models[0].id.clone(),
    )
}
#[tokio::test]
async fn deleting_bot_blocks_new_conversations_and_requests_until_stream_finishes() {
    let (s, a, ac, _, m) = setup();
    let token = CancellationToken::new();
    let (reply, _, _, _) = s.prepare("r", &ac, &m, "原文", token.clone()).unwrap();
    let state = s.clone();
    let bot = a.clone();
    let deletion = tokio::spawn(async move { state.remove_bot(bot, 1).await });
    tokio::time::timeout(std::time::Duration::from_secs(1), token.cancelled())
        .await
        .unwrap();
    assert!(s.new_conversation(&a, Some(&m)).is_err());
    assert!(s
        .prepare("late", &ac, &m, "迟到", CancellationToken::new())
        .is_err());
    s.with_db(|db| db.finish(&reply, "停止的部分", "stopped", None))
        .unwrap();
    s.release("r");
    deletion.await.unwrap().unwrap();
    assert!(s.with_db(|db| db.bot(&a)).is_err());
    assert!(s.with_db(|db| db.messages(&ac, None)).unwrap().is_empty());
}
#[tokio::test]
async fn deleting_other_bot_does_not_cancel_generation_and_timeout_preserves_target() {
    let (s, a, ac, bc, m) = setup();
    let token = CancellationToken::new();
    s.prepare("other", &bc, &m, "B生成", token.clone()).unwrap();
    s.remove_bot(a.clone(), 1).await.unwrap();
    assert!(!token.is_cancelled());
    assert_eq!(
        s.active_run(&bc).unwrap().conversation_id,
        bc
    );
    assert!(s.new_conversation(&a, None).is_err());
    s.release("other");
    let token = CancellationToken::new();
    s.prepare("busy", &bc, &m, "继续", token.clone()).unwrap();
    let bot = s.with_db(|db| db.conversation_bot(&bc)).unwrap();
    assert!(s.remove_bot(bot.clone(), 1).await.is_err());
    assert!(token.is_cancelled());
    assert!(s.with_db(|db| db.bot(&bot)).is_ok());
    assert!(s.new_conversation(&bot, None).is_ok());
    assert!(s.with_db(|db| db.conversation_bot(&ac)).is_err());
}
