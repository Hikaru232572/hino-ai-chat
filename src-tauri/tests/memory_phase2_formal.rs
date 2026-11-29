extern crate hino_chat_core;
use hino_chat_core::context::ContextAssembler;
use std::time::Instant;

#[path = "support/phase2_formal.rs"]
mod fixtures;

#[test]
#[ignore = "requires the frozen synthetic Phase 2 acceptance fixtures"]
fn phase2_formal_lexical_replay() {
    let rows: Vec<_> = fixtures::cases()
        .iter()
        .map(|case| {
            let replay = fixtures::seed(case, "http://127.0.0.1:9/v1");
            let start = Instant::now();
            let input = replay
                .db
                .context_input(&replay.conversation, &replay.model, &case.question)
                .unwrap_or_else(|error| panic!("{}: {error:?}", case.id));
            let context = ContextAssembler::assemble(input, None).unwrap();
            fixtures::record(case, &replay.sources, context, start.elapsed())
        })
        .collect();
    fixtures::write(&rows);
}
