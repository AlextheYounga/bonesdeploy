//! Renders the security inspection for the doctor report.

use crate::inspection::security::{self, Finding};
use crate::ui::{failure_marker, success_marker};
use std::collections::BTreeSet;

pub struct Report {
    findings: Vec<Finding>,
}

impl Report {
    pub fn render(&self) {
        let mut rendered_rules = BTreeSet::new();
        for finding in &self.findings {
            if !rendered_rules.insert(finding.rule) {
                continue;
            }

            let failures: Vec<_> = self
                .findings
                .iter()
                .filter(|candidate| candidate.rule == finding.rule && candidate.status.requires_failure())
                .collect();
            if failures.is_empty() {
                println!("{} {}", success_marker(), finding.rule);
                continue;
            }

            for failure in failures {
                println!("{} {}", failure_marker(), failure.rule);
                println!("  Observed: {}", failure.observed);
                println!("  Next: {}", failure.remediation);
            }
        }
    }

    pub fn required_failures(&self) -> Vec<String> {
        self.findings
            .iter()
            .filter(|finding| finding.status.requires_failure())
            .map(|finding| format!("security rule {}: {}", finding.rule, finding.observed))
            .collect()
    }
}

/// Runs the read-only security inspection and reports its findings.
pub fn audit(site_name: Option<&str>, exhaustive: bool) -> Report {
    Report { findings: security::audit(site_name, exhaustive) }
}
