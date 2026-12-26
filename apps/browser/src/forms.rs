//! Editing one bounded form in the active document.
use kobo_sdk::{ActionId, DisplayMetrics, Glyph, ScreenBuilder};
use kobo_web_document::{Block, Field, Form};

use super::{action_id, fit_pages, Loaded};

pub fn forms(blocks: &[Block]) -> Vec<&Form> {
    fn walk<'a>(blocks: &'a [Block], found: &mut Vec<&'a Form>) {
        for block in blocks {
            match block {
                Block::Form(form) => found.push(form),
                Block::List { items, .. } => items.iter().for_each(|item| walk(item, found)),
                Block::Quote(inner) => walk(inner, found),
                _ => {}
            }
        }
    }
    let mut found = Vec::new();
    walk(blocks, &mut found);
    found
}

pub fn form_mut(blocks: &mut [Block], index: usize) -> Option<&mut Form> {
    fn find<'a>(blocks: &'a mut [Block], remaining: &mut usize) -> Option<&'a mut Form> {
        for block in blocks {
            match block {
                Block::Form(form) => {
                    if *remaining == 0 {
                        return Some(form);
                    }
                    *remaining -= 1;
                }
                Block::List { items, .. } => {
                    for item in items {
                        if let Some(form) = find(item, remaining) {
                            return Some(form);
                        }
                    }
                }
                Block::Quote(inner) => {
                    if let Some(form) = find(inner, remaining) {
                        return Some(form);
                    }
                }
                _ => {}
            }
        }
        None
    }
    {
        let mut remaining = index;
        find(blocks, &mut remaining)
    }
}

fn field_title(field: &Field) -> Option<(String, String)> {
    match field {
        Field::TextArea {
            label,
            value,
            readonly,
            ..
        } => {
            let text = value.replace(['\n', '\r'], " ");
            let short: String = text.chars().take(60).collect();
            let suffix = if text.chars().count() > 60 { "..." } else { "" };
            Some((
                label.clone(),
                format!(
                    "{}{}{}",
                    if *readonly { "Read only: " } else { "" },
                    if value.is_empty() {
                        "Empty multiline text"
                    } else {
                        &short
                    },
                    suffix
                ),
            ))
        }
        Field::Text {
            label,
            value,
            search,
            readonly,
            ..
        } => Some((
            label.clone(),
            format!(
                "{}{}",
                if *readonly { "Read only: " } else { "" },
                if value.is_empty() {
                    if *search {
                        "Search words"
                    } else {
                        "Empty"
                    }
                } else {
                    value.as_str()
                }
            ),
        )),
        Field::Select {
            label,
            options,
            chosen,
            radio,
            ..
        } => Some((
            label.clone(),
            chosen.and_then(|index| options.get(index)).map_or_else(
                || {
                    if *radio {
                        "None selected".to_owned()
                    } else {
                        "Choose".to_owned()
                    }
                },
                |option| option.label.clone(),
            ),
        )),
        Field::Checkbox { label, checked, .. } => Some((
            label.clone(),
            if *checked { "On" } else { "Off" }.to_owned(),
        )),
        Field::Submit { value, .. } => Some((
            if value.is_empty() {
                "Submit".into()
            } else {
                value.clone()
            },
            "Submit this form".to_owned(),
        )),
        Field::Hidden { .. } => None,
    }
}

fn screen(form: &Form, entries: &[usize], page: usize, of: usize, last: bool) -> ScreenBuilder {
    let mut builder = ScreenBuilder::new("browser-form")
        .top_bar("Form")
        .top_bar_action("return", "Done")
        .secondary(format!("{} to {}", form.method_label(), form.action.host()))
        .secondary("Current values here. Page view keeps original previews.")
        .page_turns("form-previous", "form-next")
        .page_position(
            u16::try_from(page + 1).unwrap_or(u16::MAX),
            u16::try_from(of.max(1)).unwrap_or(u16::MAX),
        );
    // The colours an author puts on a field label do not travel: a row's title
    // colour is a protocol field this base does not have. The row keeps its
    // mark and its words, which is what a reader navigates by.
    builder = builder.rows(entries.iter().filter_map(|&index| {
        let (title, detail) = field_title(form.fields.get(index)?)?;
        let action = if matches!(form.fields[index], Field::Submit { .. }) {
            format!("submit-field-{index}")
        } else {
            format!("field-{index}")
        };
        Some((action, title, detail, Glyph::Terminal))
    }));
    if !last {
        return builder;
    }
    if form
        .fields
        .iter()
        .any(|field| matches!(field, Field::Submit { .. }))
    {
        return builder;
    }
    match (form.urlencoded, form.method) {
        (true, kobo_web_document::Method::Get) => builder.button("submit-form", "Submit"),
        (true, kobo_web_document::Method::Post) => builder.button("submit-form", "Review POST"),
        (false, _) => builder.secondary("This form's encoding is not supported."),
    }
}

trait MethodLabel {
    fn method_label(&self) -> &'static str;
}
impl MethodLabel for Form {
    fn method_label(&self) -> &'static str {
        match self.method {
            kobo_web_document::Method::Get => "GET",
            kobo_web_document::Method::Post => "POST",
        }
    }
}

pub fn form_pages(loaded: &Loaded, index: usize, metrics: &DisplayMetrics) -> Vec<Vec<usize>> {
    let Some(form) = forms(&loaded.document.blocks).get(index).copied() else {
        return Vec::new();
    };
    let entries: Vec<_> = (0..form.fields.len())
        .filter(|&i| field_title(&form.fields[i]).is_some())
        .collect();
    fit_pages(&entries, metrics, |entries| {
        screen(form, entries, 998, 999, true)
    })
}

pub fn form_screen(
    loaded: &Loaded,
    index: usize,
    page: usize,
    metrics: &DisplayMetrics,
) -> ScreenBuilder {
    let Some(form) = forms(&loaded.document.blocks).get(index).copied() else {
        return ScreenBuilder::new("browser-form")
            .top_bar("Form")
            .text("Form no longer available.");
    };
    let pages = form_pages(loaded, index, metrics);
    let page = page.min(pages.len().saturating_sub(1));
    screen(
        form,
        pages.get(page).map_or(&[][..], Vec::as_slice),
        page,
        pages.len(),
        page + 1 >= pages.len(),
    )
}

pub fn field_action(form: &Form, action: ActionId) -> Option<usize> {
    form.fields.iter().enumerate().find_map(|(index, field)| {
        (field_title(field).is_some()
            && !matches!(
                field,
                Field::TextArea { readonly: true, .. } | Field::Text { readonly: true, .. }
            )
            && action_id(&format!("field-{index}")) == action)
            .then_some(index)
    })
}

pub fn option_pages(form: &Form, field: usize, metrics: &DisplayMetrics) -> Vec<Vec<usize>> {
    let Some(Field::Select { options, .. }) = form.fields.get(field) else {
        return Vec::new();
    };
    let entries: Vec<_> = (0..options.len()).collect();
    fit_pages(&entries, metrics, |entries| {
        option_rows(form, field, entries, 998, 999)
    })
}

fn option_rows(
    form: &Form,
    field: usize,
    entries: &[usize],
    page: usize,
    of: usize,
) -> ScreenBuilder {
    let Some(Field::Select {
        label,
        options,
        chosen,
        radio,
        ..
    }) = form.fields.get(field)
    else {
        return ScreenBuilder::new("browser-options")
            .top_bar("Choose")
            .text("No choices.");
    };
    ScreenBuilder::new("browser-options")
        .top_bar(label)
        .top_bar_action("return-to-form", "Done")
        .secondary(if *radio && chosen.is_none() {
            "No choice selected"
        } else {
            "Choose one"
        })
        .page_turns("option-previous", "option-next")
        .page_position(
            u16::try_from(page + 1).unwrap_or(u16::MAX),
            u16::try_from(of.max(1)).unwrap_or(u16::MAX),
        )
        .rows(entries.iter().map(|&i| {
            (
                format!("option-{i}"),
                options[i].label.clone(),
                if *chosen == Some(i) { "Selected" } else { "" }.to_owned(),
                Glyph::Circle,
            )
        }))
}

pub fn option_screen(
    form: &Form,
    field: usize,
    page: usize,
    metrics: &DisplayMetrics,
) -> ScreenBuilder {
    let pages = option_pages(form, field, metrics);
    let page = page.min(pages.len().saturating_sub(1));
    option_rows(
        form,
        field,
        pages.get(page).map_or(&[], Vec::as_slice),
        page,
        pages.len(),
    )
}

/// The app's single Submit button activates the first HTML submit control.
/// With no such control, Enter-style implicit submission has no button value.
pub fn default_submit(form: &Form) -> Option<usize> {
    form.fields
        .iter()
        .position(|field| matches!(field, Field::Submit { .. }))
}

/// The UTF-8 form serializer. Normalize each newline to CRLF before
/// percent-encoding; a pre-existing CRLF is one newline, not two. The
/// application/x-www-form-urlencoded encode set leaves only ASCII alphanumerics
/// and `*`, `-`, `.`, `_` unescaped. This differs from address search's
/// unreserved encode set, where `~` stays literal.
fn encode_form_component(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    let mut bytes = value.bytes().peekable();
    while let Some(byte) = bytes.next() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => {
                encoded.push(char::from(byte));
            }
            b' ' => encoded.push('+'),
            b'\r' => {
                if bytes.peek() == Some(&b'\n') {
                    bytes.next();
                }
                encoded.push_str("%0D%0A");
            }
            b'\n' => encoded.push_str("%0D%0A"),
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

/// Successful controls, in form order, as application/x-www-form-urlencoded.
/// Submit buttons contribute only when the chosen button is known.
pub fn body(form: &Form, submit: Option<usize>) -> Option<String> {
    if !form.urlencoded {
        return None;
    }
    let mut pairs = Vec::new();
    for (index, field) in form.fields.iter().enumerate() {
        let value = match field {
            Field::Text { name, value, .. }
            | Field::TextArea { name, value, .. }
            | Field::Hidden { name, value } => Some((name, value.as_str())),
            Field::Checkbox {
                name,
                value,
                checked,
                ..
            } if *checked => Some((name, value.as_str())),
            Field::Select {
                name,
                options,
                chosen: Some(chosen),
                ..
            } => options
                .get(*chosen)
                .map(|option| (name, option.value.as_str())),
            Field::Submit {
                name: Some(name),
                value,
            } if submit == Some(index) => Some((name, value.as_str())),
            _ => None,
        };
        if let Some((name, value)) = value.and_then(|(name, value)| Some((sent_name(name)?, value)))
        {
            pairs.push(format!(
                "{}={}",
                encode_form_component(name),
                encode_form_component(value)
            ));
        }
    }
    Some(pairs.join("&"))
}

/// What a form says now, for the controls of the page it came from. Empty for
/// a page that runs no scripts, whose controls carry no numbers.
pub fn entries(form: &Form) -> Vec<(u32, kobo_page::fill::Entry)> {
    use kobo_page::fill::{unmark_name, Entry};
    form.fields
        .iter()
        .filter_map(|field| {
            let (name, entry) = match field {
                Field::Text {
                    name,
                    value,
                    readonly: false,
                    ..
                }
                | Field::TextArea {
                    name,
                    value,
                    readonly: false,
                    ..
                } => (name, Entry::Text(value.clone())),
                Field::Checkbox { name, checked, .. } => (name, Entry::Checked(*checked)),
                Field::Select {
                    name,
                    options,
                    chosen: Some(chosen),
                    ..
                } => (name, Entry::Chosen(options.get(*chosen)?.value.clone())),
                _ => return None,
            };
            Some((unmark_name(name)?.0, entry))
        })
        .collect()
}

/// Where the control with this number is: its form, and its place in it.
pub fn find_control(blocks: &[Block], node: u32) -> Option<(usize, usize)> {
    forms(blocks).iter().enumerate().find_map(|(index, form)| {
        let field = form.fields.iter().position(|field| {
            let (Field::Text { name, .. }
            | Field::TextArea { name, .. }
            | Field::Checkbox { name, .. }
            | Field::Select { name, .. }) = field
            else {
                return false;
            };
            kobo_page::fill::unmark_name(name).is_some_and(|(number, _)| number == node)
        })?;
        Some((index, field))
    })
}

/// Whether there is one thing to write in the form and nothing else to fill
/// in, so that Return can only mean to send it.
pub fn asks_one_thing(form: &Form) -> bool {
    let mut asked = form
        .fields
        .iter()
        .filter(|field| !matches!(field, Field::Hidden { .. } | Field::Submit { .. }));
    matches!(asked.next(), Some(Field::Text { .. })) && asked.next().is_none()
}

/// The control that sends the form: this button, or its first one, or else a
/// field to press Return in.
pub fn sender(form: &Form, submit: Option<usize>) -> Option<u32> {
    let number = |field: &Field| {
        let name = match field {
            Field::Submit { name, .. } => name.as_ref()?,
            Field::Text { name, .. } | Field::Checkbox { name, .. } => name,
            _ => return None,
        };
        Some(kobo_page::fill::unmark_name(name)?.0)
    };
    match submit.or_else(|| default_submit(form)) {
        Some(at) => number(form.fields.get(at)?),
        None => form
            .fields
            .iter()
            .filter(|field| matches!(field, Field::Text { .. }))
            .find_map(number),
    }
}

/// The name to send for a control: without the number that leads back to it,
/// when the scripts that would have sent the form are no longer there.
fn sent_name(name: &str) -> Option<&str> {
    kobo_page::fill::unmark_name(name).map_or(Some(name), |(_, own)| own)
}

pub(super) enum Target {
    Get(kobo_web_document::Url),
    Review(usize, Option<usize>),
    Post(kobo_web_document::Url, String),
}

pub(super) fn post_target(form: &Form, selected: Option<usize>) -> Option<Target> {
    if form.method != kobo_web_document::Method::Post
        || form.action.scheme() != kobo_web_document::Scheme::Https
    {
        return None;
    }
    let data = body(form, selected.or_else(|| default_submit(form)))?;
    Some(Target::Post(form.action.without_fragment(), data))
}

pub fn get_url(form: &Form, submit: Option<usize>) -> Option<kobo_web_document::Url> {
    if form.method != kobo_web_document::Method::Get {
        return None;
    }
    let body = body(form, submit)?;
    // GET replaces the action's query and drops its fragment. An action
    // without fields still has an empty query; no stale query is retained.
    let url = form.action.join(&format!("?{body}")).ok()?;
    (url.to_string().len() <= kobo_web_document::url::MAX_URL_LEN).then_some(url)
}

fn index_rows(loaded: &Loaded, entries: &[usize], page: usize, of: usize) -> ScreenBuilder {
    let all = forms(&loaded.document.blocks);
    ScreenBuilder::new("browser-forms")
        .top_bar("Forms")
        .top_bar_action("return", "Done")
        .secondary("Page view keeps original previews. Edit current values here.")
        .page_turns("forms-previous", "forms-next")
        .page_position(
            u16::try_from(page.saturating_add(1)).unwrap_or(u16::MAX),
            u16::try_from(of.max(1)).unwrap_or(u16::MAX),
        )
        .rows(entries.iter().filter_map(|&i| {
            let form = all.get(i)?;
            Some((
                format!("form-{i}"),
                format!("Form {}", i + 1),
                format!("{} to {}", form.method_label(), form.action.host()),
                Glyph::Terminal,
            ))
        }))
}
pub fn index_pages(loaded: &Loaded, metrics: &DisplayMetrics) -> Vec<Vec<usize>> {
    let entries: Vec<_> = (0..forms(&loaded.document.blocks).len()).collect();
    fit_pages(&entries, metrics, |e| index_rows(loaded, e, 998, 999))
}
pub fn index_screen(loaded: &Loaded, page: usize, metrics: &DisplayMetrics) -> ScreenBuilder {
    let pages = index_pages(loaded, metrics);
    let page = page.min(pages.len().saturating_sub(1));
    let screen = index_rows(
        loaded,
        pages.get(page).map_or(&[], Vec::as_slice),
        page,
        pages.len(),
    );
    if forms(&loaded.document.blocks).is_empty() {
        screen.text("No supported forms on this page.")
    } else {
        screen
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_web_document::{Method, OptionValue, Url};

    fn unhex(input: &str) -> String {
        let bytes = input
            .as_bytes()
            .chunks_exact(2)
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect();
        String::from_utf8(bytes).unwrap()
    }

    #[test]
    fn readonly_text_has_visible_state_and_no_edit_action() {
        let field = Field::Text {
            name: "q".into(),
            value: "fixed".into(),
            label: "Token".into(),
            search: false,
            readonly: true,
            maxlength: None,
        };
        assert_eq!(
            field_title(&field),
            Some(("Token".into(), "Read only: fixed".into()))
        );
        let form = Form {
            action: Url::parse("https://example.com/").unwrap(),
            method: Method::Get,
            urlencoded: true,
            field_colours: vec![],
            fields: vec![field],
        };
        assert_eq!(field_action(&form, action_id("field-0")), None);
        assert_eq!(body(&form, None).as_deref(), Some("q=fixed"));
    }

    #[test]
    fn wpt_urlencoded_utf8_string_entries() {
        // Pinned WPT at apps/browser/tests/wpt/include.txt. The upstream
        // POST harness compares a body; our GET form uses the same body bytes.
        let source = include_str!("../tests/wpt/urlencoded2.tsv");
        let mut checked = 0;
        for line in source.lines().filter(|line| !line.starts_with('#')) {
            let [description, name, value, expected] = line.split('\t').collect::<Vec<_>>()[..]
            else {
                panic!("bad WPT case {line:?}");
            };
            let (description, name, value, expected) = (
                unhex(description),
                unhex(name),
                unhex(value),
                unhex(expected),
            );
            let form = Form {
                field_colours: Vec::new(),
                action: Url::parse("https://example.com/submit").unwrap(),
                method: Method::Get,
                urlencoded: true,
                fields: vec![Field::Hidden { name, value }],
            };
            assert_eq!(
                body(&form, None).as_deref(),
                Some(expected.as_str()),
                "{description}"
            );
            assert_eq!(
                get_url(&form, None).unwrap().to_string(),
                format!("https://example.com/submit?{expected}"),
                "{description}"
            );
            checked += 1;
        }
        assert_eq!(checked, 18, "the pinned WPT subset changed");
    }

    #[test]
    fn empty_name_and_repeated_names_keep_form_order() {
        let form = Form {
            field_colours: Vec::new(),
            action: Url::parse("https://example.com/find?previous=1#section").unwrap(),
            method: Method::Get,
            urlencoded: true,
            fields: vec![
                Field::Hidden {
                    name: String::new(),
                    value: "empty name".into(),
                },
                Field::Text {
                    name: "tag".into(),
                    value: "one".into(),
                    label: "First".into(),
                    search: false,
                    maxlength: None,
                    readonly: false,
                },
                Field::Text {
                    name: "tag".into(),
                    value: "two".into(),
                    label: "Second".into(),
                    search: false,
                    maxlength: None,
                    readonly: false,
                },
                Field::Submit {
                    name: None,
                    value: "Go".into(),
                },
            ],
        };
        assert_eq!(
            body(&form, default_submit(&form)).unwrap(),
            "=empty+name&tag=one&tag=two"
        );
        assert_eq!(
            get_url(&form, default_submit(&form)).unwrap().to_string(),
            "https://example.com/find?=empty+name&tag=one&tag=two"
        );
    }

    #[test]
    fn form_space_and_tilde_are_distinct_from_address_search_encoding() {
        assert_eq!(encode_form_component("a b*~!"), "a+b*%7E%21");
    }

    #[test]
    fn get_replaces_existing_query_and_encodes_unicode_and_successful_controls() {
        let form = Form {
            field_colours: Vec::new(),
            action: Url::parse("https://example.com/find?old=yes#top").unwrap(),
            method: Method::Get,
            urlencoded: true,
            fields: vec![
                Field::Text {
                    name: "q".into(),
                    value: "e ink & café".into(),
                    label: "Search".into(),
                    search: true,
                    maxlength: None,
                    readonly: false,
                },
                Field::Hidden {
                    name: "source".into(),
                    value: "reader".into(),
                },
                Field::Select {
                    name: "sort".into(),
                    label: "Sort".into(),
                    options: vec![OptionValue {
                        value: "new".into(),
                        label: "New".into(),
                    }],
                    chosen: Some(0),
                    radio: false,
                },
                Field::Select {
                    name: "unused".into(),
                    label: "Unused".into(),
                    options: vec![OptionValue {
                        value: "no".into(),
                        label: "No".into(),
                    }],
                    chosen: None,
                    radio: true,
                },
                Field::Checkbox {
                    image: None,
                    name: "only".into(),
                    value: "yes".into(),
                    label: "Only".into(),
                    checked: false,
                },
                Field::Submit {
                    name: Some("go".into()),
                    value: "Find".into(),
                },
            ],
        };
        assert_eq!(
            get_url(&form, None).unwrap().to_string(),
            "https://example.com/find?q=e+ink+%26+caf%C3%A9&source=reader&sort=new"
        );
        assert_eq!(
            get_url(&form, Some(5)).unwrap().to_string(),
            "https://example.com/find?q=e+ink+%26+caf%C3%A9&source=reader&sort=new&go=Find"
        );
    }

    #[test]
    fn oversized_get_is_refused_rather_than_truncated() {
        let form = Form {
            field_colours: Vec::new(),
            action: Url::parse("https://example.com/search").unwrap(),
            method: Method::Get,
            urlencoded: true,
            fields: vec![Field::Text {
                name: "q".into(),
                value: "x".repeat(4096),
                label: "Search".into(),
                search: true,
                maxlength: None,
                readonly: false,
            }],
        };
        assert!(get_url(&form, None).is_none());
    }

    #[test]
    fn post_and_unsupported_encodings_never_make_get_urls() {
        let mut form = Form {
            field_colours: Vec::new(),
            action: Url::parse("https://example.com/").unwrap(),
            method: Method::Post,
            urlencoded: true,
            fields: vec![Field::Text {
                name: "q".into(),
                value: "x".into(),
                label: "Search".into(),
                search: true,
                maxlength: None,
                readonly: false,
            }],
        };
        assert!(get_url(&form, None).is_none());
        form.method = Method::Get;
        form.urlencoded = false;
        assert!(get_url(&form, None).is_none());
    }

    #[test]
    fn get_form_never_serializes_a_disabled_optgroup_default() {
        let url = kobo_web_document::Url::parse("https://fixtures.invalid/form").unwrap();
        let document = kobo_web_document::parse_document(b"<form><select name=choice><optgroup disabled><option value=blocked selected>Blocked</option></optgroup><option value=allowed>Allowed</option></select></form>",&url,&kobo_web_document::Limits::DEFAULT);
        let found = forms(&document.blocks);
        let form = found[0];
        assert_eq!(body(form, None).as_deref(), Some("choice=allowed"));
        assert_eq!(
            get_url(form, None).unwrap().to_string(),
            "https://fixtures.invalid/form?choice=allowed"
        );
    }

    #[test]
    fn get_form_serializes_first_legend_exception_but_not_disabled_group() {
        let url = kobo_web_document::Url::parse("https://fixtures.invalid/form").unwrap();
        let document = kobo_web_document::parse_document(b"<form><fieldset disabled><legend><input name=allowed value=yes></legend><input name=blocked value=no><legend><input name=later value=no></legend></fieldset><input name=outside value=yes></form>",&url,&kobo_web_document::Limits::DEFAULT);
        let found = forms(&document.blocks);
        assert_eq!(
            body(found[0], None).as_deref(),
            Some("allowed=yes&outside=yes")
        );
    }

    #[test]
    fn get_form_keeps_controls_in_disabled_neutral_wrappers() {
        let url = kobo_web_document::Url::parse("https://fixtures.invalid/form").unwrap();
        let document = kobo_web_document::parse_document(b"<form><div disabled><input name=allowed value=yes></div><input name=blocked disabled></form>",&url,&kobo_web_document::Limits::DEFAULT);
        let found = forms(&document.blocks);
        assert_eq!(body(found[0], None).as_deref(), Some("allowed=yes"));
    }
}
