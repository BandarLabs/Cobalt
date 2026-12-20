//! The read-only storage snapshot exchanged between the runtime and Settings.
//! Only display names and byte counts cross the application boundary.
use std::fmt::Write;

pub const KEY: &str = "storage-usage-v1";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub name: String,
    pub program: u64,
    pub data: u64,
    pub previous: u64,
}

impl Usage {
    #[must_use]
    pub const fn bytes(&self) -> u64 {
        self.program
            .saturating_add(self.data)
            .saturating_add(self.previous)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub total: u64,
    pub free: u64,
    pub apps: Vec<Usage>,
    /// Some apps could not be measured. Never infer file totals from this list.
    pub partial: bool,
}

impl Report {
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let suffix = if self.partial { " partial" } else { "" };
        let mut text = format!("{} {}{suffix}\n", self.total, self.free);
        for app in &self.apps {
            let name = app.name.replace(char::is_control, " ");
            let _ = writeln!(text, "{} {} {} {name}", app.program, app.data, app.previous);
        }
        text.into_bytes()
    }

    #[must_use]
    pub fn decode(data: &[u8]) -> Option<Self> {
        let mut lines = std::str::from_utf8(data).ok()?.lines();
        let header = lines.next()?;
        let capacity = header.strip_suffix(" partial");
        let (total, free) = capacity.unwrap_or(header).split_once(' ')?;
        let mut report = Self {
            total: total.parse().ok()?,
            free: free.parse().ok()?,
            apps: Vec::new(),
            partial: capacity.is_some(),
        };
        if report.total == 0 || report.free > report.total {
            return None;
        }
        for line in lines {
            let mut fields = line.splitn(4, ' ');
            let program = fields.next()?.parse().ok()?;
            let data = fields.next()?.parse().ok()?;
            let previous = fields.next()?.parse().ok()?;
            let name = fields.next()?.trim();
            if name.is_empty() || name.len() > 256 || report.apps.len() >= 512 {
                return None;
            }
            report.apps.push(Usage {
                program,
                data,
                previous,
                name: name.to_owned(),
            });
        }
        report
            .apps
            .sort_by_key(|app| std::cmp::Reverse(app.bytes()));
        Some(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ranks_by_everything_held_and_rejects_invalid_capacity() {
        let report = Report::decode(b"500 200\n14 1 0 Small\n9 6 8 Two words\n").unwrap();
        assert_eq!(report.apps[0].name, "Two words");
        assert_eq!(report.apps[0].bytes(), 23);
        assert_eq!(Report::decode(&report.encode()).unwrap(), report);
        assert!(!report.partial);
        let partial = Report {
            partial: true,
            ..report
        };
        assert_eq!(Report::decode(&partial.encode()).unwrap(), partial);
        for bad in ["0 0", "1 2", "600 40\n3 1 x App", "42"] {
            assert!(Report::decode(bad.as_bytes()).is_none());
        }
    }
}
