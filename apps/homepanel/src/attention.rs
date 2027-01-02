//! What needs attention: leaks, smoke and gas, doors left open, and batteries
//! about to go flat.
//!
//! It is as new as the last reading, which is only taken while the panel is
//! open. It saves a walk round the house; it is not an alarm.
use super::{ha, HomePanel};
use kobo_sdk::{action_id, ActionId, BannerLevel, Context, Glyph, Screen, ScreenBuilder};

pub const ATTENTION: &str = "attention";
pub const HIDDEN: &str = "hidden";
const SHOW_HIDDEN: &str = "show-hidden";

impl HomePanel {
    /// What is wrong and has not been hidden, the most urgent first.
    fn notices_shown(&self) -> Vec<&ha::Notice> {
        self.notices
            .iter()
            .filter(|notice| !self.hidden.contains(&notice.id))
            .collect()
    }

    /// The words of the box over the tiles, and how many more there are.
    pub fn alert_says(&self) -> Option<(String, String)> {
        let shown = self.notices_shown();
        let first = shown.first()?;
        let more = match shown.len() - 1 {
            0 => String::new(),
            1 => "1 more needs attention".to_owned(),
            more => format!("{more} more need attention"),
        };
        Some((format!("{}: {}", first.trouble.short(), first.name), more))
    }

    /// The box over the tiles, drawn, or as a banner with no typeface to draw
    /// it with.
    pub fn with_alert(&self, screen: ScreenBuilder) -> ScreenBuilder {
        if let Some(alert) = &self.faces.alert {
            return screen
                .unframed_picture(alert.picture, 500)
                .picture_links(alert.links.clone());
        }
        match self.alert_says() {
            Some((first, _)) => screen
                .banner(BannerLevel::Attention, first)
                .banner_action(ATTENTION, "Show"),
            None => screen,
        }
    }

    /// Takes what a reading found. What was hidden and is no longer wrong is
    /// forgotten, so that it is said again the next time.
    pub fn read_notices(&mut self, context: &mut Context, notices: Vec<ha::Notice>) {
        self.notices = notices;
        let before = self.hidden.len();
        let found = &self.notices;
        self.hidden
            .retain(|id| found.iter().any(|notice| notice.id == *id));
        if self.hidden.len() != before {
            self.save_hidden(context);
        }
    }

    fn save_hidden(&self, context: &mut Context) {
        context
            .store()
            .save(HIDDEN, self.hidden.join("\n").into_bytes());
    }

    fn attention_prefix(&self) -> ScreenBuilder {
        let mut screen = ScreenBuilder::new("homepanel-attention").top_bar("Needs attention");
        if self.trouble.is_some() {
            if let Some(line) = self.freshness() {
                screen = screen.secondary(line);
            }
        }
        if !self.hidden.is_empty() {
            screen =
                screen.bottom_action(SHOW_HIDDEN, format!("Show {} hidden", self.hidden.len()));
        }
        screen
    }

    fn attention_rows(&self, indices: &[usize], page: usize, pages: usize) -> ScreenBuilder {
        let shown = self.notices_shown();
        let rows = indices.iter().filter_map(|&index| {
            let notice = shown.get(index)?;
            let glyph = match notice.trouble {
                ha::Trouble::Open(_) => Glyph::House,
                ha::Trouble::Battery(_) => Glyph::Battery,
                _ => Glyph::Bell,
            };
            Some((
                format!("hide.{}", notice.id),
                notice.name.clone(),
                notice.trouble.said(),
                glyph,
                "Hide",
            ))
        });
        Self::page_controls(
            self.attention_prefix().rows_with_trailing(rows),
            page,
            pages,
        )
    }

    pub fn attention_pages(&self, context: &Context) -> Vec<Vec<usize>> {
        let said: Vec<(String, String)> = self
            .notices_shown()
            .iter()
            .map(|notice| (notice.name.clone(), notice.trouble.said()))
            .collect();
        let rows: Vec<_> = said
            .iter()
            .map(|(name, trouble)| (name.as_str(), trouble.as_str(), "Hide"))
            .collect();
        Self::pages_of(context, &rows, |page| {
            self.attention_rows(page, 0, 2).build()
        })
    }

    pub fn attention(&self, context: &Context) -> Screen {
        let pages = self.attention_pages(context);
        if pages.is_empty() {
            // A leak the owner has hidden is still a leak.
            let heading = if self.hidden.is_empty() {
                "Nothing needs attention"
            } else {
                "Nothing else needs attention"
            };
            return self
                .attention_prefix()
                .splash(
                    Some(Glyph::House),
                    heading,
                    "Leaks, smoke, gas, open doors and low batteries are listed here.",
                )
                .build();
        }
        let page = self.attention_page.min(pages.len() - 1);
        self.attention_rows(&pages[page], page, pages.len()).build()
    }

    pub fn act_attention(&mut self, context: &mut Context, action: ActionId) {
        if action == action_id(SHOW_HIDDEN) {
            self.hidden.clear();
        } else if let Some(id) = self
            .notices_shown()
            .iter()
            .find(|notice| action == action_id(&format!("hide.{}", notice.id)))
            .map(|notice| notice.id.clone())
        {
            self.hidden.push(id);
        } else {
            return;
        }
        self.save_hidden(context);
        self.show(context);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{View, BACK};
    use kobo_sdk::{AppRunner, Command, TaskOutcome};
    use kobo_ui::{Chrome, DisplayMetrics, TextScale, CLARA_BW_METRICS};

    const ANSWER: &[u8] = br#"[{"id":"light.desk","s":"on","a":{}},{"on":1,"at":[
        ["binary_sensor.washer","Washing machine","moisture",null],
        ["binary_sensor.back","Back door","open",23],
        ["sensor.hall","Hall motion sensor Battery","battery",8]]}]"#;
    const CLOSED: &[u8] = br#"[{"id":"light.desk","s":"on","a":{}},{"on":1,"at":[
        ["binary_sensor.washer","Washing machine","moisture",null]]}]"#;

    fn panel() -> AppRunner<HomePanel> {
        AppRunner::new(HomePanel {
            view: View::Grid,
            base: "https://ha.example".into(),
            tiles: vec!["light.desk".into()],
            ..HomePanel::default()
        })
    }

    fn read(runner: &mut AppRunner<HomePanel>, bytes: &[u8]) -> Vec<Command> {
        runner.action(action_id(BACK));
        let (task, _) = runner.app().task.expect("a reading was asked for");
        runner.task_outcome(task, TaskOutcome::Completed(bytes.to_vec()))
    }

    #[test]
    fn the_box_names_the_worst_first_and_goes_when_all_is_well() {
        let mut runner = panel();
        read(&mut runner, ANSWER);
        let says = |runner: &AppRunner<HomePanel>| runner.app().alert_says();
        assert_eq!(
            says(&runner),
            Some((
                "Water leak: Washing machine".into(),
                "2 more need attention".into()
            ))
        );
        runner.action(action_id(ATTENTION));
        runner.action(action_id("hide.binary_sensor.washer"));
        assert_eq!(
            says(&runner),
            Some(("Open: Back door".into(), "1 more needs attention".into()))
        );
        runner.action(action_id("hide.binary_sensor.back"));
        runner.action(action_id("hide.sensor.hall"));
        assert_eq!(says(&runner), None);
        // Something hidden by mistake can be brought back.
        runner.action(action_id(SHOW_HIDDEN));
        assert!(runner.app().hidden.is_empty());
        read(&mut runner, br#"[{"on":0,"at":[]}]"#);
        assert_eq!(says(&runner), None);
    }

    #[test]
    fn a_hidden_door_is_said_again_once_it_has_been_closed() {
        let mut runner = panel();
        read(&mut runner, ANSWER);
        runner.action(action_id(ATTENTION));
        runner.action(action_id("hide.binary_sensor.back"));
        read(&mut runner, ANSWER);
        assert_eq!(runner.app().hidden, ["binary_sensor.back"]);
        read(&mut runner, CLOSED);
        assert!(runner.app().hidden.is_empty());
        read(&mut runner, ANSWER);
        assert_eq!(runner.app().notices_shown().len(), 3);
    }

    #[test]
    fn a_long_list_fits_every_page_at_any_text_size() {
        let notices = (0..25)
            .map(|index| ha::Notice {
                id: format!("sensor.{index}"),
                name: format!("Upstairs landing window sensor number {index}"),
                trouble: ha::Trouble::Battery(Some(index)),
            })
            .collect::<Vec<_>>();
        for text_scale in TextScale::STEPS {
            let metrics = DisplayMetrics {
                text_scale,
                ..CLARA_BW_METRICS
            };
            let app = HomePanel {
                view: View::Attention,
                notices: notices.clone(),
                hidden: vec!["sensor.3".into()],
                ..HomePanel::default()
            };
            let mut runner = AppRunner::with_metrics(app, metrics);
            let context = runner.context();
            let pages = runner.app().attention_pages(&context);
            assert_eq!(pages.iter().map(Vec::len).sum::<usize>(), 24);
            for page in 0..pages.len() {
                runner.app_mut().attention_page = page;
                let screen = runner.app().attention(&context);
                let found = screen.diagnostics(&metrics, &Chrome::measuring(true));
                assert!(!found.has_errors(), "{text_scale:?} {:?}", found.issues);
            }
        }
    }
}
