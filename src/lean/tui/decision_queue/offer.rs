//! The offer to review the whole project, as the last entry of the decision
//! queue. It is no prompt: it takes no key until the user focuses it.

use super::{Decision, PromptFocus, QueueId, Subject, Submit};
use crate::lean::daemon::{ConversationRequest, Request};
use crate::lean::tui::{App, ConversationKey, Update};
use crossterm::event::{KeyCode, KeyEvent};
use std::thread;

impl App {
    pub(super) fn queued_offer(&self) -> Option<Decision<'_>> {
        self.view.review_offer.as_ref().map(|offer| Decision {
            id: QueueId::Offer,
            seq: offer.seq,
            subject: Subject::Offer(offer),
        })
    }

    pub(in crate::lean::tui) fn offer_is_head(&self) -> bool {
        self.view.review_offer.is_some()
            && self
                .selected_decision()
                .is_some_and(|head| head.id == QueueId::Offer)
    }

    pub(in crate::lean::tui) fn offer_holds_keys(&self) -> bool {
        self.prompt_focus == PromptFocus::Offer && self.offer_is_head()
    }

    /// The option the dock highlights on the offer.
    pub(in crate::lean::tui) fn raised_offer_option(&self) -> usize {
        self.queued_offer()
            .map_or(0, |offer| self.head_option(&offer))
    }

    fn focus_offer(&mut self) -> bool {
        let head = self.offer_is_head();
        if head {
            // The workbench message field would keep the keys of a focused
            // offer and hand them over once it closed.
            if self.details.as_ref().is_some_and(|details| details.editing) {
                self.leave_text_fields();
            }
            self.prompt_focus = PromptFocus::Offer;
        }
        head
    }

    /// Takes the focus off the offer. This is no answer.
    pub(in crate::lean::tui) fn unfocus_offer(&mut self) {
        if self.prompt_focus == PromptFocus::Offer {
            self.prompt_focus = PromptFocus::Idle;
        }
    }

    /// Takes the keys from the dock, for Esc and for a jump elsewhere.
    pub(in crate::lean::tui) fn give_up_prompt_focus(&mut self) {
        self.unfocus_offer();
        if self.prompt_focus == PromptFocus::Focused {
            self.prompt_focus = PromptFocus::Dismissed;
        }
    }

    /// Whether Tab in the message field focuses the offer now.
    pub(in crate::lean::tui) fn offer_takes_tab(&self) -> bool {
        self.offer_is_head()
            && self.chat_surface_holds_keys()
            && self.input.is_empty()
            && !self.has_pending_images()
    }

    pub(in crate::lean::tui) fn tab_focuses_offer(&mut self, key: KeyEvent) -> bool {
        key.code == KeyCode::Tab
            && key.modifiers.is_empty()
            && self.offer_takes_tab()
            && self.focus_offer()
    }

    /// A first click on the offer focuses it and raises `option`, so that it
    /// answers nothing.
    pub(in crate::lean::tui) fn click_focuses_offer(&mut self, option: usize) -> bool {
        if self.offer_holds_keys() || !self.focus_offer() {
            return false;
        }
        self.raise_head_option(&QueueId::Offer, option);
        true
    }

    pub(super) fn send_offer_answer(&mut self, accept: bool) {
        if self.submission(&QueueId::Offer).pending() {
            return;
        }
        let conversation = self.active_conversation_key();
        let operation_id = crate::id();
        let sending = Submit::Sending {
            operation_id: operation_id.clone(),
            answer: if accept { "accept" } else { "decline" }.into(),
        };
        self.decision_submissions
            .insert((conversation.clone(), QueueId::Offer), sending);
        self.post_offer_answer(conversation, operation_id, accept);
    }

    fn post_offer_answer(&self, conversation: ConversationKey, operation_id: String, accept: bool) {
        let client = self.client.clone();
        let updates = self.updates.clone();
        thread::spawn(move || {
            let request = Request::Conversation(ConversationRequest::AnswerReviewOffer {
                conversation: conversation.conversation.clone(),
                operation_id: Some(operation_id.clone()),
                accept,
            });
            let reply = client.call(&request).map(drop);
            let _ = updates.send(Update::OfferAnswer {
                conversation,
                operation_id,
                accept,
                result: reply.map_err(|error| error.to_string()),
            });
        });
    }

    /// The event that removes the offer can arrive ahead of this reply, so an
    /// accepted one opens the review whether or not the offer is still queued.
    pub(in crate::lean::tui) fn apply_offer_answer(
        &mut self,
        conversation: ConversationKey,
        operation_id: String,
        accept: bool,
        result: Result<(), String>,
    ) {
        let stored = result.is_ok();
        let key = (conversation.clone(), QueueId::Offer);
        self.settle_submission(key, &operation_id, result, false);
        if !stored || !accept {
            return;
        }
        if conversation == self.active_conversation_key() {
            self.unfocus_offer();
            self.accept_offered_scope();
        } else {
            self.notice = Some("✓ offer accepted; /code-review in that session".into());
        }
    }
}

#[cfg(test)]
mod tests;
