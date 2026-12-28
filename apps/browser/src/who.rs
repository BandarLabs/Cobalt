//! Asking the owner for a name and a password, for a site that wants to know
//! who is there before it sends anything.
//!
//! The site has no page of its own for that, so the two are typed here, as in
//! every browser, one after the other and with the keyboard that fields of a
//! page have. The site is named above both, as nothing else on the screen
//! says to whom they go. They are kept until Browse is closed, see
//! [`crate::jar::Cookies::sign_in`].

use crate::filling::{Filling, Then};
use crate::jar::{Answer, Errand};
use crate::{Browser, Pending, View};
use kobo_page::control::{wipe, Control, Keys, Kind};
use kobo_page::fill::Entry;
use kobo_sdk::{Context, ScreenBuilder};

const NAME: u32 = 0;
const PASSWORD: u32 = 1;

/// A page that waits for its owner to say who they are.
pub(crate) struct Who {
    pending: Pending,
    errand: Box<Errand>,
    /// What the site shows to those who do not say.
    answer: Answer,
    name: String,
}

/// The site by its name alone, as it is on the way to it.
fn site(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.split(['/', '?', '#']).next().unwrap_or(rest)
}

fn field(node: u32, url: &str, value: String) -> Control {
    let (kind, what, next) = if node == NAME {
        (Kind::Line(Keys::Email), "Name", Some(PASSWORD))
    } else {
        (Kind::Secret(Keys::Text), "Password", None)
    };
    Control {
        node,
        kind,
        value,
        label: format!("{what} for {}", site(url)),
        hint: what.to_owned(),
        min: None,
        max: None,
        step: None,
        longest: None,
        several: false,
        accepts: Vec::new(),
        suggestions: Vec::new(),
        options: Vec::new(),
        read_only: false,
        next,
        enter: None,
    }
}

impl Browser {
    pub(super) fn ask_who(
        &mut self,
        context: &mut Context,
        pending: Pending,
        errand: Box<Errand>,
        answer: Answer,
    ) {
        let url = errand.goes_to();
        let tried = self.kept.cookies().name_for(&url);
        // It would only be refused once more.
        self.kept.cookies().sign_out(&url);
        self.clock.stop(context);
        let complaint = tried
            .as_ref()
            .map(|_| "The website did not accept this name and password.");
        let name = tried.unwrap_or_default();
        self.who = Some(Who {
            pending,
            errand,
            answer,
            name: name.clone(),
        });
        self.ask_for_one(context, NAME, name, complaint);
        self.show(context);
    }
    fn ask_for_one(
        &mut self,
        context: &Context,
        node: u32,
        value: String,
        complaint: Option<&str>,
    ) {
        let Some(who) = &self.who else { return };
        let control = field(node, &who.errand.goes_to(), value);
        let filling = Filling::new(control, None, &context.metrics());
        self.filling = Some(filling.with_complaint(complaint.unwrap_or_default().to_owned()));
    }

    /// Takes what was typed. False when nobody was asked.
    pub(super) fn who_said(
        &mut self,
        context: &mut Context,
        entries: &mut [(u32, Entry)],
        then: Then,
    ) -> bool {
        let Some(who) = &mut self.who else {
            return false;
        };
        let found = entries.iter_mut().find_map(|(_, entry)| match entry {
            Entry::Text(text) => Some(std::mem::take(text)),
            _ => None,
        });
        let mut typed = found.unwrap_or_default();
        match then {
            Then::Next(node) => {
                who.name = typed;
                self.ask_for_one(context, node, String::new(), None);
            }
            Then::Send => {
                let url = who.errand.goes_to();
                let fits = self.kept.cookies().sign_in(&url, &who.name, &typed);
                wipe(&mut typed);
                if !fits {
                    let name = who.name.clone();
                    let complaint = "This name and password cannot be sent.";
                    self.ask_for_one(context, NAME, name, Some(complaint));
                } else if let Some(Who {
                    mut pending,
                    errand,
                    ..
                }) = self.who.take()
                {
                    self.view = View::Loading(pending.url.clone());
                    pending.errand = Some(*errand);
                    self.clock.start(context);
                    self.send_on(context, pending);
                }
            }
            Then::Stay => {
                wipe(&mut typed);
                if let Some(Who {
                    pending, answer, ..
                }) = self.who.take()
                {
                    let (pending, outcome) = Self::page_answered(pending, answer);
                    self.page_ended(context, pending, outcome);
                    return true;
                }
            }
        }
        self.show(context);
        true
    }

    /// Shows the field in front, if somebody is being asked.
    pub(super) fn show_who(&self, context: &mut Context) -> bool {
        let (Some(who), Some(filling)) = (&self.who, &self.filling) else {
            return false;
        };
        let mut builder = filling.above(ScreenBuilder::new("browser-who").reading(true));
        if filling.control.node == PASSWORD {
            builder = builder.secondary(format!("Signing in as {}", who.name));
        }
        let builder = filling.below(builder, !self.copied.is_empty());
        context.set_screen(builder.owns_back(true).build());
        true
    }
}
