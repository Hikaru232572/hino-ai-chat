use hino_chat_core::{chat::AppState, db::Db};
use tokio_util::sync::CancellationToken;

#[test]
fn two_different_conversations_can_run_concurrently_while_same_conversation_is_exclusive() {
    let state = AppState::new(Ok(Db::memory().unwrap()));
    let c1 = state.new_conversation("hino", None).unwrap();
    let c2 = state.new_conversation("hino", None).unwrap();

    let t1 = CancellationToken::new();
    let t2 = CancellationToken::new();

    state.begin_submission("req-1", &c1.id, t1.clone()).unwrap();
    // Same conversation must reject a second concurrent run.
    assert!(state
        .begin_submission("req-1-dup", &c1.id, CancellationToken::new())
        .is_err());
    // Different conversation succeeds concurrently!
    state.begin_submission("req-2", &c2.id, t2.clone()).unwrap();

    assert!(state.is_conversation_active(&c1.id));
    assert!(state.is_conversation_active(&c2.id));
    assert_eq!(state.active_runs().len(), 2);

    // Cancelling req-1 only cancels c1, leaving c2 untouched.
    state.cancel("req-1").unwrap();
    assert!(t1.is_cancelled());
    assert!(!t2.is_cancelled());

    state.release("req-1");
    assert!(!state.is_conversation_active(&c1.id));
    assert!(state.is_conversation_active(&c2.id));

    state.cancel_all();
    assert!(t2.is_cancelled());
    state.release("req-2");
    assert!(!state.has_active_runs());
}
