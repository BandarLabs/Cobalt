//! Home display coordination shared by the device and simulator.
//! Remember the selection from normal storage traffic. No extra disk read
//! or wait for the old app on the foreground switch.
use kobo_protocol::{Message, StoreRequest, StoreResult, PLACE};
use kobo_ui::on_home;

#[derive(Default, Debug)]
pub struct Selection(Option<String>);

impl Selection {
    pub fn observe(&mut self, request: &StoreRequest, result: &StoreResult) {
        let value = match (request, result) {
            (_, StoreResult::Loaded { key, value }) if key == on_home::SELECTED => value.as_deref(),
            (StoreRequest::Save { value, .. }, StoreResult::Saved { key })
                if key == on_home::SELECTED =>
            {
                Some(value.as_slice())
            }
            _ => return,
        };
        self.0 = value
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .filter(|id| kobo_protocol::valid_app_id(id))
            .map(str::to_owned);
    }

    #[must_use]
    pub fn request(&self, app: &str) -> Option<Message> {
        (self.0.as_deref() == Some(app)).then(|| Message::OpenDocument {
            id: format!("{PLACE}{}", on_home::REQUEST),
        })
    }
}

#[must_use]
pub fn changed(app: &str) -> Message {
    Message::OpenDocument {
        id: format!("{PLACE}{}{app}", on_home::CHANGED),
    }
}

/// A restarted provider has no previous snapshot in RAM. Compare the one
/// public key before paying for a temporary file, sync and rename.
#[must_use]
pub fn already_saved(
    store: &kobo_policy::store::Store,
    request: &StoreRequest,
) -> Option<StoreResult> {
    let StoreRequest::Save { key, value } = request else {
        return None;
    };
    if key != on_home::DISPLAY {
        return None;
    }
    match store.handle(&StoreRequest::Load { key: key.clone() }) {
        StoreResult::Loaded {
            value: Some(old), ..
        } if old == *value => Some(StoreResult::Saved { key: key.clone() }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_successful_selection_requests_a_snapshot() {
        let mut home = Selection::default();
        let key = on_home::SELECTED.to_string();
        home.observe(
            &StoreRequest::Load { key: key.clone() },
            &StoreResult::Loaded {
                key: key.clone(),
                value: Some(b"todo".to_vec()),
            },
        );
        assert!(home.request("todo").is_some());
        assert!(home.request("draft").is_none());
        let remove = StoreRequest::Save {
            key: key.clone(),
            value: vec![],
        };
        home.observe(
            &remove,
            &StoreResult::Denied(kobo_protocol::StoreError::TooFull),
        );
        assert!(home.request("todo").is_some());
        home.observe(&remove, &StoreResult::Saved { key });
        assert!(home.request("todo").is_none());
    }

    #[test]
    fn an_unchanged_picture_survives_a_provider_restart_without_rewriting() {
        let path = std::env::temp_dir().join(format!("home-display-{}", std::process::id()));
        let store = kobo_policy::store::Store::new(&path);
        let save = |pixel| StoreRequest::Save {
            key: on_home::DISPLAY.into(),
            value: vec![pixel; 102_400],
        };
        assert!(matches!(store.handle(&save(1)), StoreResult::Saved { .. }));
        assert!(already_saved(&store, &save(1)).is_some());
        assert!(already_saved(&store, &save(2)).is_none());
        std::fs::remove_dir_all(path).unwrap();
    }
}
