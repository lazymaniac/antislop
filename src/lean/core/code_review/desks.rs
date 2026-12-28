//! The desks of a review. A reviewer and a fact checker sit at each one for
//! the whole review: they keep their names and their checkout, and take one
//! portion of the files after another from a queue that all desks share. How
//! many desks are open may change while the review runs.

use super::job::{Job, announce_progress};
use super::slot::WAIT;
use crate::lean::code_review::{Choices, PROJECT_DESK, PartFile};
use crate::lean::store::ReviewPart;
use crate::lean::*;
use std::cell::RefCell;
use std::collections::{BTreeSet, VecDeque};
use std::thread;

/// The parts that one reviewer judges the same files by, each by other checks.
type Portion<'a> = Vec<&'a ReviewPart>;

/// Who works on a part, and what its reviewer has read.
pub(super) struct Desk {
    /// What the roles of its agents and the name of its checkout end with.
    pub name: String,
    /// The files that the last turn of its reviewer judged.
    read: RefCell<Vec<PartFile>>,
}

impl Desk {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            read: RefCell::default(),
        }
    }

    /// The desk of the commands and gates, and of what needs no agent.
    pub fn project() -> Self {
        Self::new(PROJECT_DESK)
    }

    /// Whether the reviewer can go on in the conversation of its last turn.
    pub fn has_read(&self, files: &[PartFile]) -> bool {
        !files.is_empty() && *self.read.borrow() == files
    }

    pub fn note_read(&self, files: &[PartFile]) {
        *self.read.borrow_mut() = files.to_vec();
    }
}

impl Core {
    /// Changes what the user chose for a review. One that runs opens or closes
    /// desks at once; a reviewer first ends the files it is at.
    pub fn choose_for_code_review(&self, review: &str, choices: Choices) -> Result<()> {
        self.store.set_code_review_choices(review, choices)?;
        if let Some(job) = self.code_review_job(review) {
            job.seat(self.seats(choices));
        }
        announce_progress(self, review)
    }

    /// How many reviewers can really work at the same time.
    pub(super) fn seats(&self, choices: Choices) -> u32 {
        match self.config_snapshot().policy.single_agent {
            true => 1,
            false => choices.reviewers,
        }
    }
}

struct Desks<'a> {
    job: &'a Job,
    waiting: Mutex<VecDeque<Portion<'a>>>,
    /// The numbers of the desks that are taken.
    taken: Mutex<BTreeSet<u32>>,
}

impl Job {
    /// Runs the judged parts, at as many desks as the user wants now, and
    /// returns when each desk has ended.
    pub(super) fn judge(&self, parts: Vec<&ReviewPart>) {
        let desks = Desks {
            job: self,
            waiting: Mutex::new(portions(parts)),
            taken: Mutex::default(),
        };
        thread::scope(|scope| {
            while desks.waits() && !self.slot.was_stopped() {
                for number in desks.open() {
                    let desks = &desks;
                    scope.spawn(move || desks.work(number));
                }
                thread::sleep(WAIT);
            }
        });
    }

    /// Which of the lists of checks for its files `part` is, from 1, and how
    /// many there are.
    pub(super) fn list_of(&self, part: &ReviewPart) -> (usize, usize) {
        let parts = self.review.parts.iter();
        let lists = parts.filter(|other| other.kind == part.kind && same_portion(other, part));
        let positions: Vec<u32> = lists.map(|part| part.position).collect();
        let before = positions.iter().filter(|other| **other < part.position);
        (before.count() + 1, positions.len())
    }
}

impl<'a> Desks<'a> {
    fn waits(&self) -> bool {
        !self.waiting.lock().expect("portions mutex").is_empty()
    }

    /// Takes the free desks that are wanted, no more than portions wait.
    fn open(&self) -> Vec<u32> {
        let waiting = self.waiting.lock().expect("portions mutex").len();
        let mut taken = self.taken.lock().expect("desks mutex");
        let wanted = 1..=self.job.slot.reviewers();
        let free = wanted.filter(|number| !taken.contains(number));
        let opened: Vec<u32> = free.take(waiting).collect();
        taken.extend(&opened);
        opened
    }

    /// Works off portions until none waits, the desk is no longer wanted or the
    /// review is stopped.
    fn work(&self, number: u32) {
        let desk = Desk::new(number.to_string());
        let mut reviewer = None;
        while let Some(portion) = self.next(number, reviewer) {
            reviewer = portion[0].reviewer.as_ref();
            self.job.track(portion.into_iter(), &desk);
        }
        self.taken.lock().expect("desks mutex").remove(&number);
    }

    /// The next portion for a desk, if possible one of the same reviewer, so
    /// that who sits there changes as seldom as possible.
    fn next(&self, number: u32, reviewer: Option<&ResolvedProfile>) -> Option<Portion<'a>> {
        let slot = &self.job.slot;
        if slot.was_stopped() || number > slot.reviewers() {
            return None;
        }
        let mut waiting = self.waiting.lock().expect("portions mutex");
        let same = |portion: &Portion<'_>| portion[0].reviewer.as_ref() == reviewer;
        let own = waiting.iter().position(same).unwrap_or_default();
        waiting.remove(own)
    }
}

fn portions(parts: Vec<&ReviewPart>) -> VecDeque<Portion<'_>> {
    let mut portions: VecDeque<Portion<'_>> = VecDeque::new();
    for part in parts {
        let mut known = portions.iter_mut();
        match known.find(|portion| same_portion(portion[0], part)) {
            Some(portion) => portion.push(part),
            None => portions.push_back(vec![part]),
        }
    }
    portions
}

fn same_portion(one: &ReviewPart, other: &ReviewPart) -> bool {
    one.files == other.files && one.reviewer == other.reviewer
}
