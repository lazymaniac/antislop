//! Who is who in the building: the position behind each stage of the work,
//! where such people work and what they look like.

use super::cast::{
    ENGINEERS, LEAD, Look, PROJECT_MANAGER, QUALITY, REVIEWER, SECURITY, TESTER, WRITER,
};
use super::rooms::Suite;
use super::*;
use crate::lean::code_review::{PROJECT_DESK, SUMMARY_ROLE};
use crate::lean::tui::view::review_desk;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Job {
    TechLead,
    Coordinator,
    ProjectManager,
    StaffEngineer,
    SoftwareEngineer,
    SolutionsEngineer,
    Architect,
    CodeQuality,
    Tester,
    Security,
    Researcher,
    Writer,
    Analyst,
    Release,
    Designer,
    Reviewer,
    FactChecker,
    Principal,
}

impl Job {
    #[cfg(test)]
    pub(super) const ALL: [Self; 18] = [
        Self::TechLead,
        Self::Coordinator,
        Self::ProjectManager,
        Self::StaffEngineer,
        Self::SoftwareEngineer,
        Self::SolutionsEngineer,
        Self::Architect,
        Self::CodeQuality,
        Self::Tester,
        Self::Security,
        Self::Researcher,
        Self::Writer,
        Self::Analyst,
        Self::Release,
        Self::Designer,
        Self::Reviewer,
        Self::FactChecker,
        Self::Principal,
    ];

    /// The position of a stage: its role, and for a task the work's kind.
    pub(super) fn of(view: &View, stage: &str) -> Self {
        if let Some((_, reviewer)) = task_role(stage) {
            if reviewer {
                return Self::Reviewer;
            }
            return Self::of_kind(task_of(view, stage).map_or("", |task| task.kind.as_str()));
        }
        if let Some(job) = Self::in_code_review(stage) {
            return job;
        }
        match stage {
            ORCHESTRATOR => Self::TechLead,
            crate::lean::COMMENT_ORCHESTRATOR => Self::Coordinator,
            crate::lean::PLANNER => Self::ProjectManager,
            PLAN_REVIEWER => Self::StaffEngineer,
            AUDITOR => Self::Principal,
            other if other.contains("architecture") => Self::Architect,
            other if other.contains("test") => Self::Tester,
            other if other.contains("analysis") || other.contains("dependencies") => Self::Analyst,
            _ => Self::Researcher,
        }
    }

    fn in_code_review(stage: &str) -> Option<Self> {
        Some(match review_desk(stage) {
            Some((PROJECT_DESK, true)) => Self::Tester,
            Some((_, true)) => Self::Reviewer,
            Some((_, false)) => Self::FactChecker,
            None if stage == SUMMARY_ROLE => Self::Writer,
            None => return None,
        })
    }

    fn of_kind(kind: &str) -> Self {
        match kind {
            "options" => Self::SolutionsEngineer,
            "planning" | "orchestration" => Self::ProjectManager,
            "architecture" => Self::Architect,
            "code_quality" => Self::CodeQuality,
            "testing" => Self::Tester,
            "security_performance" => Self::Security,
            "research" => Self::Researcher,
            "writing" => Self::Writer,
            "analysis" => Self::Analyst,
            "delivery" => Self::Release,
            "ui_design" => Self::Designer,
            _ => Self::SoftwareEngineer,
        }
    }

    pub(super) fn title(self) -> &'static str {
        match self {
            Self::TechLead => "Tech Lead",
            Self::Coordinator => "Team Coordinator",
            Self::ProjectManager => "Project Manager",
            Self::StaffEngineer => "Staff Engineer",
            Self::SoftwareEngineer => "Software Engineer",
            Self::SolutionsEngineer => "Solutions Engineer",
            Self::Architect => "Software Architect",
            Self::CodeQuality => "Code Quality Engineer",
            Self::Tester => "QA Engineer",
            Self::Security => "Security Engineer",
            Self::Researcher => "Research Engineer",
            Self::Writer => "Technical Writer",
            Self::Analyst => "Systems Analyst",
            Self::Release => "Release Engineer",
            Self::Designer => "UX Designer",
            Self::Reviewer => "Code Reviewer",
            Self::FactChecker => "Fact Checker",
            Self::Principal => "Principal Engineer",
        }
    }

    /// What such people mostly do, for a CLI that does not show its tools.
    pub(super) fn usual(self) -> Act {
        match self {
            Self::TechLead | Self::Coordinator | Self::ProjectManager => Act::Plan,
            Self::Architect | Self::SolutionsEngineer => Act::Think,
            Self::StaffEngineer | Self::Reviewer | Self::Principal => Act::Diff,
            Self::FactChecker => Act::Run,
            Self::Researcher | Self::Analyst => Act::Read,
            Self::Tester | Self::Release => Act::Run,
            _ => Act::Edit,
        }
    }

    /// The room and the person of a specialist, who has a place of their own.
    fn home(self) -> Option<(Suite, &'static Look)> {
        Some(match self {
            Self::TechLead | Self::Coordinator => (Suite::Lead, &LEAD),
            Self::ProjectManager | Self::StaffEngineer => (Suite::Planning, &PROJECT_MANAGER),
            Self::CodeQuality => (Suite::Quality, &QUALITY),
            Self::Tester => (Suite::Testing, &TESTER),
            Self::Security => (Suite::Security, &SECURITY),
            Self::Writer => (Suite::Writing, &WRITER),
            Self::Principal => (Suite::Meeting, &REVIEWER),
            _ => return None,
        })
    }
}

/// The rooms of the engineers, in the order they are given out.
pub(super) const OFFICES: [(Suite, &Look); 10] = [
    (Suite::ServerRoom, &ENGINEERS[9]),
    (Suite::Lounge, &ENGINEERS[4]),
    (Suite::Greenhouse, &ENGINEERS[3]),
    (Suite::HardwareLab, &ENGINEERS[1]),
    (Suite::OpenSpace, &ENGINEERS[7]),
    (Suite::Meeting, &ENGINEERS[8]),
    (Suite::Focus, &ENGINEERS[0]),
    (Suite::Loft, &ENGINEERS[2]),
    (Suite::Arcade, &ENGINEERS[5]),
    (Suite::Kitchen, &ENGINEERS[6]),
];

/// Where everybody works. No room comes twice before each of its kind was
/// given out, and it stays the same while the plan does.
pub(super) fn tenants<'a>(
    view: &View,
    units: &'a [WorkUnit],
    seed: usize,
) -> HashMap<&'a str, (Suite, &'static Look)> {
    let mut engineers = 0;
    units
        .iter()
        .map(|unit| {
            let home = Job::of(view, &unit.card).home().unwrap_or_else(|| {
                engineers += 1;
                OFFICES[(seed + engineers) % OFFICES.len()]
            });
            (unit.card.as_str(), home)
        })
        .collect()
}
