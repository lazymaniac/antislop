//! Runs requests off the draw loop one after another, in the order they were
//! handed in.

use std::sync::mpsc::{Sender, channel};
use std::thread;

type Job = Box<dyn FnOnce() + Send>;

/// The thread starts with the first job and ends when this is dropped.
#[derive(Default)]
pub(in crate::lean::tui) struct InOrder(Option<Sender<Job>>);

impl InOrder {
    pub fn run(&mut self, job: impl FnOnce() + Send + 'static) {
        let jobs = self.0.get_or_insert_with(|| {
            let (jobs, waiting) = channel::<Job>();
            thread::spawn(move || waiting.iter().for_each(|job| job()));
            jobs
        });
        let _ = jobs.send(Box::new(job));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_job_starts_after_the_one_before_it_ended() {
        let (done, ended) = channel();
        let (release, held) = channel::<()>();
        let mut jobs = InOrder::default();
        let first = done.clone();
        jobs.run(move || {
            held.recv().unwrap();
            first.send(1).unwrap();
        });
        jobs.run(move || done.send(2).unwrap());
        assert!(ended.recv_timeout(Duration::from_millis(100)).is_err());
        release.send(()).unwrap();
        assert_eq!([ended.recv().unwrap(), ended.recv().unwrap()], [1, 2]);
    }
}
