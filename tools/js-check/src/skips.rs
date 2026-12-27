//! What is left out of a conformance run, and why.
//!
//! A skipped test is one nobody has looked at, so it is never counted with the
//! passes, and every reason here is printed with the results.

use crate::front::Front;

/// Proposals the engine means to have although they are not finished, so a
/// name in the suite's list of proposals does not skip them.
const WANTED_PROPOSALS: &[&str] = &[
    "await-dictionary",
    "error-stack-accessor",
    "immutable-arraybuffer",
    "import-bytes",
    "import-defer",
    "import-text",
    "Intl.Era-monthcode",
    "Intl.Locale-info",
    "Intl.NumberFormat-v3",
    "Iterator.prototype.join",
    "legacy-regexp",
    "nonextensible-applies-to-private",
    "regexp-buffer-boundaries",
    "ShadowRealm",
    "decorators",
    "export-defer",
    "source-phase-imports",
    "source-phase-imports-module-source",
    "Temporal",
];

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
    pub fn reason(&self, front: &Front) -> Option<String> {
        front.features.iter().find_map(|feature| {
            if self.asked(feature) {
                return None;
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
        assert!(skips.reason(&front("brand-new")).is_some());
        assert!(skips.reason(&front("import-text")).is_none());
        assert!(skips.reason(&front("let")).is_none());
    }

    #[test]
    fn a_skipped_feature_runs_when_asked_for() {
        let skips = Skips::new(LIST, vec!["brand-new".into()]);
        assert!(skips.reason(&front("brand-new")).is_none());
    }
}
