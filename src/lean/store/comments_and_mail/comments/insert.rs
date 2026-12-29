use super::*;

pub(in crate::lean::store::comments_and_mail) fn insert_draft_comment(
    store: &Store,
    tx: &rusqlite::Transaction<'_>,
    conversation: &str,
    comment: &Comment,
    stored_text: &str,
) -> Result<Comment> {
    let draft = insert_comment_row(tx, conversation, comment, stored_text, "draft", now_ms())?;
    append_comment_event(store, tx, conversation, &draft, None)?;
    Ok(draft)
}

pub(in crate::lean::store::comments_and_mail) fn append_comment_event(
    store: &Store,
    tx: &rusqlite::Transaction<'_>,
    conversation: &str,
    comment: &Comment,
    anchor: Option<CommentAnchor<'_>>,
) -> Result<()> {
    let mut payload = store.comment_payload(comment)?;
    if let Some(anchor) = anchor {
        payload["round"] = serde_json::to_value(anchor.round)?;
        payload["run"] = serde_json::to_value(anchor.run)?;
        if let Some(revision) = anchor.diff_revision {
            payload["diff_revision"] = serde_json::to_value(revision)?;
        }
    }
    mail_and_events::insert_event(
        tx,
        conversation,
        None,
        comment.plan_id.as_deref(),
        "comment",
        &payload,
    )?;
    Ok(())
}

pub(in crate::lean::store::comments_and_mail) fn persist_comment(
    store: &Store,
    tx: &rusqlite::Transaction<'_>,
    conversation: &str,
    comment: &Comment,
    anchor: CommentAnchor<'_>,
    text: impl Fn(u64) -> String,
) -> Result<Comment> {
    let stored = store.content.encode(&comment.text)?;
    let now = now_ms();
    let mut saved = insert_comment_row(tx, conversation, comment, &stored, "open", now)?;
    let message_text = store.content.encode(&text(saved.id))?;
    saved.message = insert_message_at(
        tx,
        conversation,
        "user",
        &message_text,
        saved.plan_id.as_deref(),
        now,
    )?;
    set_comment_message(tx, saved.id, saved.message)?;
    tx.execute(
        "INSERT INTO comment_scopes(comment_id,round,run) VALUES(?1,?2,?3)",
        params![saved.id as i64, anchor.round, anchor.run],
    )?;
    append_comment_event(store, tx, conversation, &saved, Some(anchor))?;
    Ok(saved)
}

fn insert_comment_row(
    tx: &rusqlite::Transaction<'_>,
    conversation: &str,
    comment: &Comment,
    stored_text: &str,
    status: &str,
    now: i64,
) -> Result<Comment> {
    tx.execute(
        "INSERT INTO comments(conversation_id,plan_id,target,label,text,status,message,created_ms,updated_ms) VALUES(?1,?2,?3,?4,?5,?6,0,?7,?7)",
        params![conversation, comment.plan_id, comment.target, comment.label, stored_text, status, now],
    )?;
    Ok(Comment {
        id: tx.last_insert_rowid() as u64,
        status: status.into(),
        message: 0,
        ..comment.clone()
    })
}

pub(super) fn set_comment_message(
    tx: &rusqlite::Transaction<'_>,
    comment_id: u64,
    message: u64,
) -> Result<()> {
    tx.execute(
        "UPDATE comments SET message=?1 WHERE id=?2",
        params![message as i64, comment_id as i64],
    )?;
    Ok(())
}
