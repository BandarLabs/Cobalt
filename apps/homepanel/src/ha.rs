use kobo_json::ObjectBuilder;
use kobo_sdk::{Credential, Task};

pub const SECRET: &str = "homeassistant";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entity {
    pub id: String,
    pub name: String,
    pub state: String,
    /// The unit its readings are in, empty when Home Assistant gives none.
    pub unit: String,
}

/// What a tile is called and the unit its reading is in, as Home Assistant
/// says them. Either may be empty: a tile then falls back to a name made
/// from its entity ID, and a reading is shown bare.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Label {
    pub name: String,
    pub unit: String,
}

/// The ways a door can be told to go.
///
/// Said outright rather than as a toggle. A panel shows what was true a few
/// seconds ago, and a toggle sent on stale news opens the garage somebody
/// has just closed. Locks have no toggle at all.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Move {
    Open,
    Close,
    Unlock,
    Lock,
}

impl Move {
    pub const fn verb(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Close => "Close",
            Self::Unlock => "Unlock",
            Self::Lock => "Lock",
        }
    }

    pub const fn doing(self) -> &'static str {
        match self {
            Self::Open => "Opening",
            Self::Close => "Closing",
            Self::Unlock => "Unlocking",
            Self::Lock => "Locking",
        }
    }

    const fn service(self) -> &'static str {
        match self {
            Self::Open => "cover/open_cover",
            Self::Close => "cover/close_cover",
            Self::Unlock => "lock/unlock",
            Self::Lock => "lock/lock",
        }
    }

    /// Whether the owner is asked first. Anything that lets somebody in is,
    /// and so is any cover Home Assistant has not called a blind or the
    /// like: plenty of garage doors are never given a kind, and a question
    /// too many on a curtain costs one tap.
    pub fn asks(self, kind: Option<&str>) -> bool {
        match self {
            Self::Unlock => true,
            Self::Open => !matches!(
                kind,
                Some("awning" | "blind" | "curtain" | "damper" | "shade" | "shutter")
            ),
            Self::Close | Self::Lock => false,
        }
    }
}

/// Where a tap sends a door, a lock or a cover, or `None` for anything else.
///
/// A group says what it holds by its state alone: one of locks reads
/// "locked", and one of garage doors "closed".
pub fn next_move(entity: &str, state: &str) -> Option<Move> {
    let domain = entity.split('.').next().unwrap_or_default();
    let (lock, cover) = (
        matches!(state, "locked" | "unlocked" | "locking" | "unlocking"),
        matches!(state, "open" | "closed" | "opening" | "closing"),
    );
    if domain == "lock" || (domain == "group" && lock) {
        Some(if matches!(state, "locked" | "locking") {
            Move::Unlock
        } else {
            Move::Lock
        })
    } else if domain == "cover" || (domain == "group" && cover) {
        Some(if matches!(state, "open" | "opening") {
            Move::Close
        } else {
            Move::Open
        })
    } else {
        None
    }
}

/// How something that is on is put to rest. Not every speaker can be turned
/// off, and Home Assistant refuses a whole request over one that cannot.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Rest {
    Off,
    Stop,
    Pause,
}

impl Rest {
    pub const ALL: [Self; 3] = [Self::Off, Self::Stop, Self::Pause];

    const fn service(self) -> &'static str {
        match self {
            Self::Off => "homeassistant/turn_off",
            Self::Stop => "media_player/media_stop",
            Self::Pause => "media_player/media_pause",
        }
    }
}

/// A light, a fan or a speaker that is on.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Running {
    pub id: String,
    pub name: String,
    pub rest: Rest,
}

/// Gathers what is on into `ns.on`.
///
/// Lights, fans and speakers, and not switches: a switch may be a lamp, and
/// it may as well be a freezer or the router this request arrives through.
/// A group is left out because its members are listed already.
const GATHER: &str = concat!(
    "{% set ns = namespace(on=[]) %}",
    "{% for e in states.light|list + states.fan|list + states.media_player|list ",
    "if e.state in ['on','playing','buffering'] and e.attributes.entity_id is not defined %}",
    "{% set can = e.attributes.supported_features|default(0)|int(0) %}",
    "{% set how = 'off' if e.domain != 'media_player' or can|bitwise_and(256) ",
    "else 'stop' if can|bitwise_and(4096) else 'pause' if can|bitwise_and(1) else '' %}",
    "{% if how %}{% set ns.on = ns.on + [[e.entity_id, e.name, how]] %}{% endif %}",
    "{% endfor %}"
);

/// What a climate entity reports: the room temperature and the temperature
/// it is holding, when Home Assistant publishes them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Climate {
    pub current: Option<f64>,
    pub target: Option<f64>,
}

pub fn endpoint(base: &str, path: &str) -> String {
    format!(
        "{}/{}",
        base.trim_end_matches('/'),
        path.trim_start_matches('/')
    )
}

pub fn test_connection(base: &str) -> Task {
    Task::Fetch {
        url: endpoint(base, "/api/"),
        offset: 0,
        max_bytes: 4096,
        credential: Some(Credential::bearer(SECRET)),
        headers: Vec::new(),
    }
}

/// Asks Home Assistant to fill in `template` and send back the result.
///
/// The template travels inside a JSON object, the only form Home Assistant
/// reads. Sent bare it is refused before it is looked at, while the
/// connection test still passes, so a panel sets up cleanly and then never
/// shows a device.
fn render(base: &str, template: &str, max_bytes: u32) -> Task {
    Task::Post {
        url: endpoint(base, "/api/template"),
        body: ObjectBuilder::new()
            .set("template", template)
            .build()
            .to_json(),
        content_type: "application/json".to_owned(),
        credential: Some(Credential::bearer(SECRET)),
        headers: Vec::new(),
        max_bytes,
    }
}

/// Every tile's reading in one request.
///
/// A reading is whatever text its device reports, so it is written out as
/// JSON rather than set between quotes. One sensor with a quotation mark in
/// its text would otherwise cost the panel all twelve tiles.
pub fn poll(base: &str, ids: &[String]) -> Task {
    let names = ids
        .iter()
        .map(|id| format!("'{}'", id.replace('\'', "")))
        .collect::<Vec<_>>()
        .join(",");
    let tiles = format!(
        "[{{% for e in [{names}] %}}\
{{\"id\":{{{{e|tojson}}}},\"s\":{{{{states(e)|tojson}}}},\
\"a\":{{{{{{'brightness':state_attr(e,'brightness'),'unit':state_attr(e,'unit_of_measurement'),\
'name':state_attr(e,'friendly_name'),\
'ct':state_attr(e,'current_temperature'),'t':state_attr(e,'temperature'),\
'dc':state_attr(e,'device_class')}}|tojson}}}}\
}},{{% endfor %}}"
    );
    // The count closes the list as one more entry, with no entity ID, so
    // everything that reads tiles passes over it.
    let template = format!("{GATHER}{tiles}{{\"on\":{{{{ns.on|count}}}}}}]");
    render(base, &template, 32 * 1024)
}

/// Discovery goes through the template endpoint rather than /api/states:
/// the credential policy allows the panel's bearer token on exactly the
/// connection test, the template, and service calls, and a template can
/// answer the same question.
pub fn entities(base: &str) -> Task {
    let template = concat!(
        "[{% for e in states %}",
        "{\"id\":{{ e.entity_id|tojson }},",
        "\"s\":{{ e.state|tojson }},",
        "\"n\":{{ e.attributes.friendly_name|default(e.entity_id, true)|tojson }},",
        "\"u\":{{ e.attributes.unit_of_measurement|default('', true)|tojson }}}",
        "{% if not loop.last %},{% endif %}{% endfor %}]"
    );
    render(base, template, 1024 * 1024)
}

/// Everything that is on, to be listed by name.
pub fn running(base: &str) -> Task {
    render(base, &format!("{GATHER}{{{{ns.on|tojson}}}}"), 64 * 1024)
}

/// Sensors and the other domains that only ever report are readings.
/// Everything else keeps its control.
///
/// Named the other way round on purpose. Home Assistant gains domains, and a
/// list of the ones that may be triggered would quietly take the controls off
/// a cover or a media player the day somebody adds one.
#[must_use]
pub fn can_trigger(entity: &str) -> bool {
    !matches!(
        entity.split('.').next(),
        Some(
            "sensor"
                | "binary_sensor"
                | "person"
                | "device_tracker"
                | "sun"
                | "weather"
                | "zone"
                | "update"
                | "calendar"
                | "image"
                | "camera"
        )
    )
}

pub fn service(base: &str, entity: &str) -> Option<Task> {
    if !can_trigger(entity) {
        return None;
    }
    let domain = entity.split('.').next().unwrap_or("homeassistant");
    Some(match domain {
        "scene" | "script" | "automation" => call(base, &format!("{domain}/turn_on"), &[entity]),
        "button" | "input_button" => call(base, &format!("{domain}/press"), &[entity]),
        // A group has no services of its own; the general one reaches
        // whatever it holds.
        "group" => call(base, "homeassistant/toggle", &[entity]),
        _ => call(base, &format!("{domain}/toggle"), &[entity]),
    })
}

/// Sends a door, a lock or a cover the way `towards` says.
pub fn move_door(base: &str, entity: &str, towards: Move) -> Task {
    call(base, towards.service(), &[entity])
}

/// Puts everything in `entities` to rest, all in the same way.
pub fn put_to_rest(base: &str, rest: Rest, entities: &[&str]) -> Task {
    call(base, rest.service(), entities)
}

/// The answer lists every entity the action changed. Nothing reads it, and a
/// room of lights sends more than a tile does, so it is given the room
/// rather than failing an action that has already happened.
fn call(base: &str, service: &str, entities: &[&str]) -> Task {
    Task::Post {
        url: endpoint(base, &format!("/api/services/{service}")),
        body: ObjectBuilder::new()
            .set("entity_id", entities.to_vec())
            .build()
            .to_json(),
        content_type: "application/json".to_owned(),
        credential: Some(Credential::bearer(SECRET)),
        headers: Vec::new(),
        max_bytes: 256 * 1024,
    }
}

pub fn set_temperature(base: &str, entity: &str, value: f64) -> Task {
    Task::Post {
        url: endpoint(base, "/api/services/climate/set_temperature"),
        body: format!(r#"{{"entity_id":"{entity}","temperature":{value}}}"#),
        content_type: "application/json".to_owned(),
        credential: Some(Credential::bearer(SECRET)),
        headers: Vec::new(),
        max_bytes: 4096,
    }
}

pub fn state_rows(bytes: &[u8]) -> Vec<(String, String)> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Vec::new();
    };
    let Ok(items) = kobo_json::parse(text) else {
        return Vec::new();
    };
    items.as_array().map_or_else(Vec::new, |items| {
        items
            .iter()
            .filter_map(|item| {
                let id = item.get("id")?.as_str()?.to_owned();
                let state = item.get("s")?.as_str()?.to_owned();
                Some((id, state))
            })
            .collect()
    })
}

/// What kind of cover or sensor Home Assistant says each tile is, such as
/// "garage" or "blind", for the ones it has a word for.
pub fn kind_rows(bytes: &[u8]) -> Vec<(String, String)> {
    rows(bytes)
        .iter()
        .filter_map(|item| {
            let id = item.get("id")?.as_str()?.to_owned();
            let kind = item.get("a")?.get("dc")?.as_str()?.to_owned();
            Some((id, kind))
        })
        .collect()
}

/// How many things are on, from the entry that closes a poll's answer.
pub fn running_count(bytes: &[u8]) -> Option<usize> {
    let count = rows(bytes).last()?.get("on")?.as_i64()?;
    usize::try_from(count).ok()
}

pub fn running_rows(bytes: &[u8]) -> Vec<Running> {
    rows(bytes)
        .iter()
        .filter_map(|item| {
            let rest = match item.index(2)?.as_str()? {
                "off" => Rest::Off,
                "stop" => Rest::Stop,
                "pause" => Rest::Pause,
                _ => return None,
            };
            Some(Running {
                id: item.index(0)?.as_str()?.to_owned(),
                name: item.index(1)?.as_str()?.to_owned(),
                rest,
            })
        })
        .collect()
}

fn rows(bytes: &[u8]) -> Vec<kobo_json::Value> {
    std::str::from_utf8(bytes)
        .ok()
        .and_then(|text| kobo_json::parse(text).ok())
        .and_then(|items| items.as_array().map(<[_]>::to_vec))
        .unwrap_or_default()
}

pub fn climate_rows(bytes: &[u8]) -> Vec<(String, Climate)> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Vec::new();
    };
    let Ok(items) = kobo_json::parse(text) else {
        return Vec::new();
    };
    items.as_array().map_or_else(Vec::new, |items| {
        items
            .iter()
            .filter_map(|item| {
                let id = item.get("id")?.as_str()?.to_owned();
                let attrs = item.get("a")?;
                let current = attrs.get("ct").and_then(kobo_json::Value::as_f64);
                let target = attrs.get("t").and_then(kobo_json::Value::as_f64);
                Some((id, Climate { current, target }))
            })
            .collect()
    })
}

/// The names and units a poll reports, by entity. A name Home Assistant
/// does not have comes back empty rather than as the entity ID, so the tile
/// keeps the name it was added under.
pub fn label_rows(bytes: &[u8]) -> Vec<(String, Label)> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Vec::new();
    };
    let Ok(items) = kobo_json::parse(text) else {
        return Vec::new();
    };
    items.as_array().map_or_else(Vec::new, |items| {
        items
            .iter()
            .filter_map(|item| {
                let id = item.get("id")?.as_str()?.to_owned();
                let attrs = item.get("a")?;
                let field = |key: &str| {
                    attrs
                        .get(key)
                        .and_then(kobo_json::Value::as_str)
                        .map_or_else(String::new, |text| text.trim().to_owned())
                };
                Some((
                    id,
                    Label {
                        name: field("name"),
                        unit: field("unit"),
                    },
                ))
            })
            .collect()
    })
}

pub fn entity_rows(bytes: &[u8]) -> Vec<Entity> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Vec::new();
    };
    let Ok(items) = kobo_json::parse(text) else {
        return Vec::new();
    };
    let mut entities = items.as_array().map_or_else(Vec::new, |items| {
        items
            .iter()
            .filter_map(|item| {
                let id = item.get("id")?.as_str()?.to_owned();
                let state = item.get("s")?.as_str()?.to_owned();
                let name = item
                    .get("n")
                    .and_then(kobo_json::Value::as_str)
                    .filter(|name| !name.is_empty())
                    .map_or_else(
                        || id.rsplit('.').next().unwrap_or(&id).replace('_', " "),
                        str::to_owned,
                    );
                let unit = item
                    .get("u")
                    .and_then(kobo_json::Value::as_str)
                    .unwrap_or_default()
                    .trim()
                    .to_owned();
                Some(Entity {
                    id,
                    name,
                    state,
                    unit,
                })
            })
            .collect()
    });
    entities.sort_by(|left, right| {
        left.name
            .to_ascii_lowercase()
            .cmp(&right.name.to_ascii_lowercase())
            .then_with(|| left.id.cmp(&right.id))
    });
    entities
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_poll_is_one_credentialed_post_for_all_tiles() {
        let Task::Post {
            url,
            body,
            credential,
            ..
        } = poll(
            "https://ha.example/",
            &["light.desk".into(), "lock.front".into()],
        )
        else {
            panic!("a post")
        };
        assert_eq!(url, "https://ha.example/api/template");
        assert!(body.contains("light.desk") && body.contains("lock.front"));
        assert_eq!(credential.expect("secret").secret, SECRET);
    }

    /// What Home Assistant finds in the request when it reads it the way it
    /// does: as JSON, with the text to fill in under `template`.
    fn template_in(task: Task) -> String {
        let Task::Post {
            body, content_type, ..
        } = task
        else {
            panic!("a post")
        };
        assert_eq!(content_type, "application/json");
        kobo_json::parse(&body)
            .expect("Home Assistant refuses a body that is not JSON")
            .get("template")
            .and_then(kobo_json::Value::as_str)
            .expect("the template is under its own name")
            .to_owned()
    }

    #[test]
    fn home_assistant_can_read_both_templates_out_of_the_request() {
        let poll = template_in(poll("https://ha.example", &["light.desk".into()]));
        assert!(poll.contains("[{% for e in ['light.desk'] %}"), "{poll}");
        assert!(poll.ends_with("{\"on\":{{ns.on|count}}}]"), "{poll}");
        let entities = template_in(entities("https://ha.example"));
        assert!(entities.starts_with("[{% for e in states %}"), "{entities}");
    }

    #[test]
    fn a_reading_with_a_quotation_mark_in_it_does_not_cost_the_other_tiles() {
        let template = template_in(poll("https://ha.example", &["sensor.now".into()]));
        assert!(template.contains("{{states(e)|tojson}}"), "{template}");
        assert!(!template.contains("\"{{"), "{template}");
        assert_eq!(
            state_rows(
                br#"[{"id":"sensor.now","s":"Playing \"Blue\"","a":{}},
                    {"id":"light.desk","s":"on","a":{}}]"#
            ),
            vec![
                ("sensor.now".into(), "Playing \"Blue\"".into()),
                ("light.desk".into(), "on".into()),
            ]
        );
    }

    #[test]
    fn a_door_is_sent_one_way_and_never_toggled() {
        for (entity, state, towards) in [
            ("lock.front", "locked", Move::Unlock),
            ("lock.front", "unlocked", Move::Lock),
            ("lock.front", "jammed", Move::Lock),
            ("cover.garage", "closed", Move::Open),
            ("cover.garage", "open", Move::Close),
            ("cover.garage", "opening", Move::Close),
            ("group.doors", "locked", Move::Unlock),
            ("group.garages", "closed", Move::Open),
        ] {
            assert_eq!(next_move(entity, state), Some(towards), "{entity} {state}");
        }
        for (entity, state) in [("light.desk", "on"), ("group.downstairs", "off")] {
            assert_eq!(next_move(entity, state), None, "{entity} {state}");
        }
        let Task::Post { url, body, .. } =
            move_door("https://ha.example", "lock.front", Move::Unlock)
        else {
            panic!("a post")
        };
        assert_eq!(url, "https://ha.example/api/services/lock/unlock");
        assert_eq!(body, r#"{"entity_id":["lock.front"]}"#);
    }

    #[test]
    fn letting_somebody_in_is_asked_about_and_drawing_a_blind_is_not() {
        assert!(Move::Unlock.asks(None));
        assert!(Move::Open.asks(Some("garage")));
        assert!(
            Move::Open.asks(None),
            "a garage door is often never told what it is"
        );
        assert!(!Move::Open.asks(Some("blind")));
        assert!(!Move::Close.asks(Some("garage")));
        assert!(!Move::Lock.asks(None));
    }

    #[test]
    fn a_group_is_toggled_by_the_service_that_reaches_what_it_holds() {
        let Some(Task::Post { url, .. }) = service("https://ha.example", "group.downstairs") else {
            panic!("a post")
        };
        assert_eq!(url, "https://ha.example/api/services/homeassistant/toggle");
    }

    #[test]
    fn the_count_of_what_is_on_is_not_mistaken_for_a_tile() {
        let answer = br#"[{"id":"cover.garage","s":"closed","a":{"dc":"garage"}},{"on":4}]"#;
        assert_eq!(running_count(answer), Some(4));
        assert_eq!(state_rows(answer).len(), 1);
        assert_eq!(climate_rows(answer).len(), 1);
        assert_eq!(label_rows(answer).len(), 1);
        assert_eq!(
            kind_rows(answer),
            vec![("cover.garage".to_owned(), "garage".to_owned())]
        );
    }

    #[test]
    fn a_speaker_that_cannot_be_turned_off_is_stopped_or_paused() {
        let rows = running_rows(
            br#"[["light.desk","Desk \"lamp\"","off"],["media_player.hall","Hall","pause"],
                ["media_player.odd","Odd","sing"]]"#,
        );
        assert_eq!(
            rows.iter().map(|row| row.rest).collect::<Vec<_>>(),
            [Rest::Off, Rest::Pause]
        );
        assert_eq!(rows[0].name, "Desk \"lamp\"");
        let Task::Post { url, body, .. } =
            put_to_rest("https://ha.example", Rest::Pause, &["media_player.hall"])
        else {
            panic!("a post")
        };
        assert!(url.ends_with("/api/services/media_player/media_pause"));
        assert_eq!(body, r#"{"entity_id":["media_player.hall"]}"#);
    }

    #[test]
    fn switches_are_never_in_the_list_of_what_is_on() {
        let template = template_in(running("https://ha.example"));
        assert!(template.contains("states.light"), "{template}");
        assert!(!template.contains("states.switch"), "{template}");
    }

    #[test]
    fn compact_template_answer_keeps_only_id_and_state() {
        assert_eq!(
            state_rows(br#"[{"id":"light.desk","s":"on","a":{}}]"#),
            vec![("light.desk".into(), "on".into())]
        );
    }

    #[test]
    fn climate_answer_reads_room_and_target_temperatures() {
        let rows = climate_rows(
            br#"[
                {"id":"climate.bedroom","s":"heat","a":{"ct":19.5,"t":21}},
                {"id":"light.desk","s":"on","a":{"ct":null,"t":null}}
            ]"#,
        );
        assert_eq!(
            rows,
            vec![
                (
                    "climate.bedroom".to_owned(),
                    Climate {
                        current: Some(19.5),
                        target: Some(21.0),
                    },
                ),
                (
                    "light.desk".to_owned(),
                    Climate {
                        current: None,
                        target: None,
                    },
                ),
            ]
        );
    }

    #[test]
    fn set_temperature_posts_the_named_target() {
        let Task::Post { url, body, .. } =
            set_temperature("https://ha.example", "climate.bedroom", 21.5)
        else {
            panic!("a post")
        };
        assert_eq!(
            url,
            "https://ha.example/api/services/climate/set_temperature"
        );
        assert_eq!(
            body,
            r#"{"entity_id":"climate.bedroom","temperature":21.5}"#
        );
    }

    #[test]
    fn entity_picker_uses_friendly_names_and_sorts_them() {
        let rows = entity_rows(
            br#"[
                {"id":"switch.z_desk","s":"off","n":""},
                {"id":"light.kitchen","s":"on","n":"Kitchen"}
            ]"#,
        );
        assert_eq!(
            rows,
            vec![
                Entity {
                    id: "light.kitchen".into(),
                    name: "Kitchen".into(),
                    state: "on".into(),
                    unit: String::new(),
                },
                Entity {
                    id: "switch.z_desk".into(),
                    name: "z desk".into(),
                    state: "off".into(),
                    unit: String::new(),
                },
            ]
        );
    }

    #[test]
    fn a_poll_carries_each_tiles_friendly_name_and_unit() {
        let Task::Post { body, .. } = poll("https://ha.example", &["sensor.outside".into()]) else {
            panic!("a post")
        };
        assert!(
            body.contains("'name':state_attr(e,'friendly_name')"),
            "{body}"
        );
        assert_eq!(
            label_rows(
                br#"[
                    {"id":"sensor.outside","s":"12.3","a":{"unit":"\u00b0C","name":"Outside"}},
                    {"id":"light.desk","s":"on","a":{"unit":null,"name":null}}
                ]"#
            ),
            vec![
                (
                    "sensor.outside".to_owned(),
                    Label {
                        name: "Outside".into(),
                        unit: "°C".into(),
                    },
                ),
                ("light.desk".to_owned(), Label::default()),
            ]
        );
    }

    #[test]
    fn discovery_keeps_the_unit_a_sensor_reads_in() {
        let Task::Post { body, .. } = entities("https://ha.example") else {
            panic!("a post")
        };
        assert!(body.contains("unit_of_measurement"), "{body}");
        let rows =
            entity_rows(br#"[{"id":"sensor.outside","s":"12.3","n":"Outside","u":"\u00b0C"}]"#);
        assert_eq!(rows[0].unit, "°C");
        assert_eq!(rows[0].name, "Outside");
    }

    #[test]
    fn discovery_is_a_template_post_the_credential_policy_allows() {
        let Task::Post {
            url,
            body,
            credential,
            ..
        } = entities("https://ha.example/")
        else {
            panic!("a post")
        };
        assert_eq!(url, "https://ha.example/api/template");
        assert!(body.contains("for e in states"), "{body}");
        assert_eq!(credential.expect("secret").secret, SECRET);
    }

    #[test]
    fn sensors_are_readings_and_are_not_toggled() {
        assert!(can_trigger("light.kitchen"));
        assert!(can_trigger("climate.bedroom"));
        assert!(!can_trigger("sensor.office"));
        assert!(!can_trigger("binary_sensor.door"));
        assert!(service("https://ha.example", "sensor.office").is_none());
        assert!(service("https://ha.example", "light.kitchen").is_some());
    }

    /// A tile that could be switched before must not quietly stop switching.
    ///
    /// These all posted a service call until the readings were separated out.
    /// A list of what may be triggered turns every domain nobody thought of
    /// into a tile that answers a tap by explaining it does nothing.
    #[test]
    fn a_domain_that_is_not_a_reading_keeps_its_control() {
        for entity in [
            "cover.garage_door",
            "media_player.living_room",
            "humidifier.nursery",
            "valve.irrigation",
            "siren.alarm",
            "remote.tv",
            "group.downstairs",
        ] {
            assert!(can_trigger(entity), "{entity}");
            assert!(service("https://ha.example", entity).is_some(), "{entity}");
        }
    }
}
