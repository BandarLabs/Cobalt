//! Closed choices shared by the on-reader picker, host and feed client.
//! Only a saved choice enables requests for a regional paper.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NewsEdition {
    pub country: &'static str,
    pub sections: Vec<&'static str>,
}

impl Default for NewsEdition {
    fn default() -> Self {
        Self {
            country: "IN",
            sections: vec!["top"],
        }
    }
}

impl NewsEdition {
    pub const KEY: &'static str = "desk-newspaper";
    pub const COUNTRIES: [(&'static str, &'static str); 10] = [
        ("IN", "India"),
        ("US", "US"),
        ("GB", "UK"),
        ("CA", "Canada"),
        ("AU", "Australia"),
        ("NZ", "New Zealand"),
        ("IE", "Ireland"),
        ("SG", "Singapore"),
        ("ZA", "South Africa"),
        ("PH", "Philippines"),
    ];
    pub const SECTIONS: [&'static str; 8] = [
        "top",
        "world",
        "business",
        "technology",
        "sports",
        "science",
        "health",
        "entertainment",
    ];

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        let (region, topics) = value.trim().split_once(':')?;
        let country = Self::COUNTRIES
            .iter()
            .find(|(c, _)| c.eq_ignore_ascii_case(region))?
            .0;
        let mut sections = Vec::new();
        for topic in topics.split(',') {
            let key = Self::SECTIONS
                .into_iter()
                .find(|s| s.eq_ignore_ascii_case(topic))?;
            if sections.len() == 3 || sections.contains(&key) {
                return None;
            }
            sections.push(key);
        }
        Some(Self { country, sections })
    }

    #[must_use]
    pub fn kept(&self) -> String {
        format!("{}:{}", self.country, self.sections.join(","))
    }

    #[must_use]
    pub fn title(&self) -> &'static str {
        Self::COUNTRIES
            .iter()
            .find(|(c, _)| *c == self.country)
            .map_or("", |p| p.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edition_has_one_to_three_distinct_topics_in_reading_order() {
        let ed = NewsEdition::parse("gb:science,TOP,sports").unwrap();
        assert_eq!(ed.kept(), "GB:science,top,sports");
        for bad in [
            "IN:",
            "xx:top",
            "GB:health,health",
            "IN:top,world,business,sports",
            "IN:top&gl=US",
            "IN:../feed",
        ] {
            assert!(NewsEdition::parse(bad).is_none());
        }
    }
}
