//! What is left out of a conformance run, and why.
//!
//! A skipped test is one nobody has looked at, so it is never counted with the
//! passes, and every reason here is printed with the results.

use crate::front::Front;

/// Features that are not run, each with the reason a reader of the results
/// is owed. `--with-feature` runs one anyway.
const FEATURES: &[(&str, &str)] = &[
    ("Temporal", "a calendar and time zone library, not started"),
    ("ShadowRealm", "unfinished proposal"),
    ("decorators", "unfinished proposal"),
    ("source-phase-imports", "unfinished proposal"),
    ("source-phase-imports-module-source", "unfinished proposal"),
    ("import-defer", "unfinished proposal"),
    ("export-defer", "unfinished proposal"),
    ("import-bytes", "unfinished proposal"),
    ("immutable-arraybuffer", "unfinished proposal"),
    ("nonextensible-applies-to-private", "unfinished proposal"),
    ("await-dictionary", "unfinished proposal"),
    ("error-stack-accessor", "unfinished proposal"),
    ("Iterator.prototype.join", "unfinished proposal"),
    ("regexp-buffer-boundaries", "unfinished proposal"),
    ("legacy-regexp", "unfinished proposal"),
    ("canonical-tz", "part of the internationalisation library"),
];

/// Proposals the engine means to have although they are not finished, so a
/// name in the suite's list of proposals does not skip them.
const WANTED_PROPOSALS: &[&str] = &["import-text"];

pub struct Skips {
    /// Names under the proposals heading of the suite's own feature list. A
    /// newer suite can bring a proposal this file has never heard of, and it
    /// should be reported as one instead of as hundreds of failures.
    proposals: Vec<String>,
    wanted: Vec<String>,
}

impl Skips {
    pub fn new(feature_list: &str, wanted: Vec<String>) -> Skips {
        let proposals = feature_list
            .split("## Standard language features")
            .next()
            .unwrap_or_default()
            .lines()
            .map(|line| line.split('#').next().unwrap_or_default().trim())
            .filter(|line| !line.is_empty() && !WANTED_PROPOSALS.contains(line))
            .map(str::to_owned)
            .collect();
        Skips { proposals, wanted }
    }

    /// The reason a test is not run, or nothing if it is.
    pub fn reason(&self, name: &str, front: &Front) -> Option<String> {
        if name.starts_with("test/intl402/") && !self.asked("intl402") {
            return Some("intl402: the internationalisation library, not started".into());
        }
        front.features.iter().find_map(|feature| {
            if self.asked(feature) {
                return None;
            }
            if let Some((_, why)) = FEATURES.iter().find(|(known, _)| known == feature) {
                return Some(format!("{feature}: {why}"));
            }
            if feature.starts_with("Intl") || feature.starts_with("intl-") {
                return Some(format!(
                    "{feature}: part of the internationalisation library"
                ));
            }
            self.proposals
                .contains(feature)
                .then(|| format!("{feature}: unfinished proposal"))
        })
    }

    fn asked(&self, feature: &str) -> bool {
        self.wanted.iter().any(|wanted| wanted == feature)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = "## Proposed\n# link\nbrand-new\nimport-text\n\
                        ## Standard language features\nlet # note\n";

    fn front(feature: &str) -> Front {
        Front {
            features: vec![feature.into()],
            ..Front::default()
        }
    }

    #[test]
    fn a_proposal_new_to_the_suite_is_skipped_by_its_heading() {
        let skips = Skips::new(LIST, Vec::new());
        assert!(skips.reason("test/a.js", &front("brand-new")).is_some());
        assert!(skips.reason("test/a.js", &front("import-text")).is_none());
        assert!(skips.reason("test/a.js", &front("let")).is_none());
    }

    #[test]
    fn a_skipped_feature_runs_when_asked_for() {
        let skips = Skips::new(LIST, vec!["Temporal".into()]);
        assert!(skips.reason("test/a.js", &front("Temporal")).is_none());
        assert!(skips.reason("test/a.js", &front("ShadowRealm")).is_some());
    }
}
