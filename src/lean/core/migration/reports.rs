use super::*;

#[derive(Debug)]
pub(in crate::lean) struct Report {
    pub conversation: Option<String>,
    pub text: String,
}

pub(in crate::lean::core) fn announce(core: &Core, reports: Vec<Report>) {
    for report in reports {
        match report
            .conversation
            .filter(|id| core.store.conversation(id).is_ok())
        {
            Some(conversation) => core.notice(&conversation, &report.text),
            None => eprintln!("antislop: {}", report.text),
        }
    }
}

pub(super) type Refusals = BTreeMap<(Option<String>, String), Vec<String>>;

pub(super) fn refused(
    ((conversation, detail), names): ((Option<String>, String), Vec<String>),
) -> Report {
    let (subject, kept) = match names.as_slice() {
        [name] => (name.clone(), "it keeps its name"),
        _ => (
            format!(
                "{} and {} other runtime resources",
                names[0],
                names.len() - 1
            ),
            "they keep their names",
        ),
    };
    Report {
        conversation,
        text: format!("could not rename {subject}: {detail}; {kept} and the next start retries"),
    }
}

pub(super) fn unadopted(failure: String) -> Report {
    Report {
        conversation: None,
        text: format!(
            "could not register runtime resources found on disk: {failure}; they keep their \
             names and the next start retries"
        ),
    }
}

impl Migration<'_> {
    pub(super) fn conversation(&self, resource: &Resource) -> Result<Option<String>> {
        match resource {
            Resource::Name(pending) => self.owner(pending),
            Resource::Session(conversation) => Ok(Some(conversation.clone())),
        }
    }

    pub(super) fn remaining(&self, queue: &[(bool, Resource)]) -> Result<Vec<Report>> {
        let mut counts = BTreeMap::<Option<String>, usize>::new();
        for (_, resource) in queue {
            *counts.entry(self.conversation(resource)?).or_default() += 1;
        }
        Ok(counts
            .into_iter()
            .map(|(conversation, count)| Report {
                conversation,
                text: format!(
                    "{count} runtime resources remain to be renamed; they keep their names \
                     and the next start continues"
                ),
            })
            .collect())
    }
}
