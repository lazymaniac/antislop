use super::super::prompt_helpers::format_retained_history;
use crate::lean::agent_tools::tests::core as test_core;
use crate::lean::agent_tools::turn_inputs::TurnInputs;
use crate::lean::content::Content;
use crate::lean::store::{RETAINED_HISTORY_BYTES, RetainedHistory};
use crate::lean::*;
use tempfile::TempDir;

fn conversation_over_the_limit() -> (TempDir, Arc<Core>, String, Vec<u64>) {
    let (directory, core, conversation) = test_core();
    let seqs = (0..80)
        .map(|number| {
            let repeats = if number % 2 == 0 { 400 } else { 120 };
            let text = format!("message {number:02} {}", "é👩‍💻".repeat(repeats));
            let message = core.store.add_message(&conversation, "user", &text);
            message.unwrap().seq
        })
        .collect();
    (directory, core, conversation, seqs)
}

fn read(core: &Core, conversation: &str, upto: u64) -> RetainedHistory {
    core.store.retained_history(conversation, upto).unwrap()
}

fn kept(history: &RetainedHistory) -> Vec<u64> {
    history.messages.iter().map(|message| message.seq).collect()
}

fn delete_content(core: &Core, before: u64) {
    let db = core.store.db();
    let mut statement = db
        .prepare("SELECT text FROM messages WHERE seq<?1")
        .unwrap();
    let stored = statement
        .query_map([before as i64], |row| row.get::<_, String>(0))
        .unwrap();
    for text in stored {
        let reference = Content::reference(&text.unwrap()).unwrap();
        std::fs::remove_file(core.store.content.path(&reference).unwrap()).unwrap();
    }
}

#[test]
fn a_long_history_keeps_the_newest_messages_and_counts_the_rest() {
    let (_directory, core, conversation, seqs) = conversation_over_the_limit();
    let history = read(&core, &conversation, seqs[79]);
    let text = history.render();

    assert!(history.left_out > 0);
    assert_eq!(history.left_out + history.messages.len(), seqs.len());
    assert_eq!(kept(&history), seqs[history.left_out..]);
    assert!(text.len() <= RETAINED_HISTORY_BYTES, "{}", text.len());
    let one_more_message = 2200;
    let unused = RETAINED_HISTORY_BYTES - text.len();
    assert!(unused < one_more_message, "{unused}");
    let note = format!(
        "Older messages left out of this history: {}\n",
        history.left_out
    );
    assert!(text.starts_with(&note), "{}", &text[..80]);
    assert!(text.contains('…') && text.contains("message 79"));
    let block = format_retained_history(&history, &mut TurnInputs::embedded());
    assert!(
        block.len() <= RETAINED_HISTORY_BYTES + 512,
        "{}",
        block.len()
    );

    delete_content(&core, history.messages[0].seq);
    assert_eq!(read(&core, &conversation, seqs[79]).render(), text);
}

fn history_that_renders_to(bytes: usize) -> RetainedHistory {
    let (_directory, core, conversation) = test_core();
    let add = |length: usize| {
        let text = "x".repeat(length);
        let message = core.store.add_message(&conversation, "user", &text);
        message.unwrap().seq
    };
    let full_messages: Vec<u64> = (0..33).map(|_| add(1950)).collect();
    let newest = full_messages[full_messages.len() - 1];
    let so_far = read(&core, &conversation, newest).render().len();
    let heading = format!("[#{} user]\n", newest + 1).len();
    let last = add(bytes - so_far - "\n\n".len() - heading);
    read(&core, &conversation, last)
}

#[test]
fn a_history_of_exactly_the_limit_leaves_nothing_out() {
    let history = history_that_renders_to(RETAINED_HISTORY_BYTES);

    let rendered = history.render().len();
    assert_eq!((history.left_out, rendered), (0, RETAINED_HISTORY_BYTES));
}

#[test]
fn one_byte_over_the_limit_makes_room_for_the_left_out_line() {
    let history = history_that_renders_to(RETAINED_HISTORY_BYTES + 1);

    assert_eq!(history.left_out, 1);
    assert!(history.render().len() <= RETAINED_HISTORY_BYTES);
}

#[test]
fn a_short_history_leaves_nothing_out() {
    let (_directory, core, conversation, seqs) = conversation_over_the_limit();
    let history = read(&core, &conversation, seqs[2]);

    assert_eq!((kept(&history), history.left_out), (seqs[..3].to_vec(), 0));
    assert!(!history.render().contains("left out"));
    assert!(read(&core, &conversation, 0).render().is_empty());
}

#[test]
fn the_history_holds_the_answer_to_its_last_message_and_nothing_unanswered() {
    let (_directory, core, conversation) = test_core();
    let add = |author: &str, text: &str| {
        let message = core.store.add_message(&conversation, author, text);
        message.unwrap().seq
    };
    let answered = add("user", "answered");
    let open = add("user", "still open");
    let answers = ANSWER_AUTHORS.map(|author| add(author, "an answer"));

    let mut expected = vec![answered];
    expected.extend(answers);
    assert_eq!(kept(&read(&core, &conversation, answered)), expected);
    assert!(!expected.contains(&open));
}
