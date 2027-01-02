//! `VTTCue`, and the files of subtitles and transcripts that cues come from.
//!
//! Nothing is played, so no cue ever becomes active. Pages still read them to
//! put a transcript beside a recording.

use crate::conv;
use crate::error::dom_error;
use crate::event::EVENT_TARGET;
use crate::handler::on;
use crate::idl::{construct, illegal_this, need, op, ro, rw, Interface, INTERFACE};
use crate::page::{page, wrap};
use crate::streams::{host_data, is};
use kobo_dom::tree::html_name;
use kobo_dom::{local_name, Data, NodeId, Text};
use kobo_js::{Call, Obj, Res, Value, Vm};

pub struct Cue {
    pub track: Option<Obj>,
    pub id: Text,
    pub start: f64,
    pub end: f64,
    pub text: Text,
    pause: bool,
    snap: bool,
    /// `None` is `auto`.
    line: Option<f64>,
    position: Option<f64>,
    size: f64,
    /// An index into each of [`WORDS`].
    words: [usize; 4],
    region: Value,
}
host_data!(Cue, |s, m| {
    if let Some(t) = s.track {
        m.object(t);
    }
    m.value(s.region);
});
impl Cue {
    pub fn new(start: f64, end: f64, text: Text) -> Cue {
        Cue {
            track: None,
            id: Text::new(),
            start,
            end,
            text,
            pause: false,
            snap: true,
            line: None,
            position: None,
            size: 100.0,
            words: [0; 4],
            region: Value::NULL,
        }
    }
}
/// The settings that are one word out of a few, the usual one first.
const WORDS: [(&str, &[&str]); 4] = [
    ("vertical", &["", "rl", "lr"]),
    ("lineAlign", &["start", "center", "end"]),
    (
        "positionAlign",
        &["auto", "line-left", "center", "line-right"],
    ),
    ("align", &["center", "start", "end", "left", "right"]),
];

pub static TEXT_TRACK_CUE: Interface = Interface {
    name: "TextTrackCue",
    parent: Some(&EVENT_TARGET),
    attrs: &[
        ro("track", |vm, c| {
            let t = this(vm, c)?.track;
            Ok(t.map_or(Value::NULL, Value::from))
        }),
        rw(
            "id",
            |vm, c| {
                let t = this(vm, c)?.id.clone();
                Ok(conv::value(vm, &t))
            },
            |vm, c| {
                this(vm, c)?;
                let v = c.arg(vm, 0);
                this(vm, c)?.id = conv::text(vm, v)?;
                Ok(Value::UNDEFINED)
            },
        ),
        rw(
            "startTime",
            |vm, c| Ok(Value::num(this(vm, c)?.start)),
            set_time,
        )
        .with(0),
        rw(
            "endTime",
            |vm, c| Ok(Value::num(this(vm, c)?.end)),
            set_time,
        )
        .with(1),
        rw(
            "pauseOnExit",
            |vm, c| Ok(Value::bool(this(vm, c)?.pause)),
            |vm, c| {
                let v = c.arg(vm, 0);
                let v = vm.truthy(v);
                this(vm, c)?.pause = v;
                Ok(Value::UNDEFINED)
            },
        ),
        on("onenter"),
        on("onexit"),
    ],
    ..INTERFACE
};
pub static VTT_CUE: Interface = Interface {
    name: "VTTCue",
    parent: Some(&TEXT_TRACK_CUE),
    make: Some((3, |vm, c| {
        need(vm, c, 3)?;
        let (start, end, text) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
        let start = conv::double(vm, start)?;
        let end = end_time(vm, end)?;
        let text = conv::text(vm, text)?;
        construct(vm, c, &VTT_CUE, Cue::new(start, end, text))
    })),
    attrs: &[
        rw(
            "region",
            |vm, c| Ok(this(vm, c)?.region),
            |vm, c| {
                let v = c.arg(vm, 0);
                if !v.is_nullish() && is::<Region>(vm, v).is_none() {
                    return Err(vm.type_error("The value is not of type 'VTTRegion'."));
                }
                this(vm, c)?.region = if v.is_nullish() { Value::NULL } else { v };
                Ok(Value::UNDEFINED)
            },
        ),
        rw("vertical", word, set_word).with(0),
        rw("lineAlign", word, set_word).with(1),
        rw("positionAlign", word, set_word).with(2),
        rw("align", word, set_word).with(3),
        rw(
            "snapToLines",
            |vm, c| Ok(Value::bool(this(vm, c)?.snap)),
            |vm, c| {
                let v = c.arg(vm, 0);
                let v = vm.truthy(v);
                this(vm, c)?.snap = v;
                Ok(Value::UNDEFINED)
            },
        ),
        rw("line", place, set_place).with(0),
        rw("position", place, set_place).with(1),
        rw(
            "size",
            |vm, c| Ok(Value::num(this(vm, c)?.size)),
            |vm, c| {
                this(vm, c)?;
                let v = c.arg(vm, 0);
                let x = conv::double(vm, v)?;
                this(vm, c)?.size = share(vm, x)?;
                Ok(Value::UNDEFINED)
            },
        ),
        rw(
            "text",
            |vm, c| {
                let t = this(vm, c)?.text.clone();
                Ok(conv::value(vm, &t))
            },
            |vm, c| {
                this(vm, c)?;
                let v = c.arg(vm, 0);
                this(vm, c)?.text = conv::text(vm, v)?;
                Ok(Value::UNDEFINED)
            },
        ),
    ],
    methods: &[op("getCueAsHTML", 0, |vm, c| {
        let text = this(vm, c)?.text.to_str();
        let n = marked_up(vm, &text);
        Ok(wrap(vm, n))
    })],
    ..INTERFACE
};

fn this<'a>(vm: &'a mut Vm, c: &Call) -> Res<&'a mut Cue> {
    if is::<Cue>(vm, c.this).is_none() {
        return illegal_this(vm);
    }
    Ok(vm.host_data_mut::<Cue>(c.this).expect("just looked"))
}
/// The end may be never, but not nothing at all.
fn end_time(vm: &mut Vm, v: Value) -> Res<f64> {
    let x = vm.to_number(v)?;
    if x.is_nan() || x == f64::NEG_INFINITY {
        return Err(vm.type_error("The value is no time."));
    }
    Ok(x)
}
fn set_time(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    let v = c.arg(vm, 0);
    if c.data == 0 {
        this(vm, c)?.start = conv::double(vm, v)?;
    } else {
        this(vm, c)?.end = end_time(vm, v)?;
    }
    if let Some(t) = this(vm, c)?.track {
        crate::tracks::sort(vm, t);
    }
    Ok(Value::UNDEFINED)
}
fn word(vm: &mut Vm, c: &Call) -> Res<Value> {
    let i = c.data as usize;
    let at = this(vm, c)?.words[i];
    Ok(vm.new_str(WORDS[i].1[at]))
}
fn set_word(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    let v = c.arg(vm, 0);
    let t = conv::text(vm, v)?.to_str();
    let i = c.data as usize;
    if let Some(at) = WORDS[i].1.iter().position(|w| *w == t) {
        this(vm, c)?.words[i] = at;
    }
    Ok(Value::UNDEFINED)
}
fn share(vm: &mut Vm, x: f64) -> Res<f64> {
    if (0.0..=100.0).contains(&x) {
        return Ok(x);
    }
    Err(dom_error(
        vm,
        "IndexSizeError",
        "The value goes from 0 to 100.",
    ))
}
fn place(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this(vm, c)?;
    let x = if c.data == 0 { s.line } else { s.position };
    Ok(match x {
        Some(x) => Value::num(x),
        None => vm.new_str("auto"),
    })
}
fn set_place(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    let v = c.arg(vm, 0);
    let x = if v.is_string() && conv::text(vm, v)?.to_str() == "auto" {
        None
    } else if v.is_string() || v.as_object().is_some() {
        return Err(vm.type_error("The value is neither a number nor 'auto'."));
    } else {
        Some(conv::double(vm, v)?)
    };
    if c.data == 0 {
        this(vm, c)?.line = x;
    } else {
        let x = x.map(|x| share(vm, x)).transpose()?;
        this(vm, c)?.position = x;
    }
    Ok(Value::UNDEFINED)
}

struct Region {
    id: Text,
    /// Width, lines, and the two anchors.
    numbers: [f64; 6],
    up: bool,
}
host_data!(Region, |_s, _m| {});
pub static VTT_REGION: Interface = Interface {
    name: "VTTRegion",
    make: Some((0, |vm, c| {
        let r = Region {
            id: Text::new(),
            numbers: [100.0, 3.0, 0.0, 100.0, 0.0, 100.0],
            up: false,
        };
        construct(vm, c, &VTT_REGION, r)
    })),
    attrs: &[
        rw(
            "id",
            |vm, c| {
                let t = region(vm, c)?.id.clone();
                Ok(conv::value(vm, &t))
            },
            |vm, c| {
                region(vm, c)?;
                let v = c.arg(vm, 0);
                region(vm, c)?.id = conv::text(vm, v)?;
                Ok(Value::UNDEFINED)
            },
        ),
        rw("width", region_number, set_region_number).with(0),
        rw("lines", region_number, set_region_number).with(1),
        rw("regionAnchorX", region_number, set_region_number).with(2),
        rw("regionAnchorY", region_number, set_region_number).with(3),
        rw("viewportAnchorX", region_number, set_region_number).with(4),
        rw("viewportAnchorY", region_number, set_region_number).with(5),
        rw(
            "scroll",
            |vm, c| {
                let s = if region(vm, c)?.up { "up" } else { "" };
                Ok(vm.new_str(s))
            },
            |vm, c| {
                region(vm, c)?;
                let v = c.arg(vm, 0);
                let t = conv::text(vm, v)?.to_str();
                if t == "up" || t.is_empty() {
                    region(vm, c)?.up = t == "up";
                }
                Ok(Value::UNDEFINED)
            },
        ),
    ],
    ..INTERFACE
};
fn region<'a>(vm: &'a mut Vm, c: &Call) -> Res<&'a mut Region> {
    if is::<Region>(vm, c.this).is_none() {
        return illegal_this(vm);
    }
    Ok(vm.host_data_mut::<Region>(c.this).expect("just looked"))
}
fn region_number(vm: &mut Vm, c: &Call) -> Res<Value> {
    Ok(Value::num(region(vm, c)?.numbers[c.data as usize]))
}
fn set_region_number(vm: &mut Vm, c: &Call) -> Res<Value> {
    region(vm, c)?;
    let v = c.arg(vm, 0);
    let x = if c.data == 1 {
        f64::from(vm.to_uint32(v)?)
    } else {
        let x = conv::double(vm, v)?;
        share(vm, x)?
    };
    region(vm, c)?.numbers[c.data as usize] = x;
    Ok(Value::UNDEFINED)
}

// ---- Files ----

/// `01:02:03.450` or `02:03.450` in seconds, and what follows.
fn time(s: &str) -> Option<(f64, &str)> {
    let s = s.trim_start();
    let end = s
        .find(|c: char| !(c.is_ascii_digit() || c == ':' || c == '.'))
        .unwrap_or(s.len());
    let (whole, thousandths) = s[..end].split_once('.')?;
    if thousandths.len() != 3 {
        return None;
    }
    let parts: Vec<&str> = whole.split(':').collect();
    let (hours, minutes, seconds) = match parts[..] {
        [m, s] => ("0", m, s),
        [h, m, s] if h.len() >= 2 => (h, m, s),
        _ => return None,
    };
    if minutes.len() != 2 || seconds.len() != 2 {
        return None;
    }
    let n = |s: &str| s.parse::<f64>().ok();
    let (m, sec) = (n(minutes)?, n(seconds)?);
    if m > 59.0 || sec > 59.0 {
        return None;
    }
    let x = n(hours)? * 3600.0 + m * 60.0 + sec + n(thousandths)? / 1000.0;
    Some((x, &s[end..]))
}
fn timing(line: &str) -> Option<Cue> {
    let (start, rest) = time(line)?;
    let (end, rest) = time(rest.trim_start().strip_prefix("-->")?)?;
    let mut cue = Cue::new(start, end, Text::new());
    for w in rest.split_ascii_whitespace() {
        let Some((name, value)) = w.split_once(':') else {
            continue;
        };
        let (first, second) = value.split_once(',').unwrap_or((value, ""));
        let percent = || {
            let x: f64 = first.strip_suffix('%')?.parse().ok()?;
            (0.0..=100.0).contains(&x).then_some(x)
        };
        let mut choose = |i: usize, word: &str| {
            if let Some(at) = WORDS[i].1.iter().position(|w| *w == word) {
                cue.words[i] = at;
            }
        };
        match name {
            "vertical" => choose(0, value),
            "align" => choose(3, value),
            "size" => cue.size = percent().unwrap_or(cue.size),
            "position" => {
                choose(2, second);
                cue.position = percent().or(cue.position);
            }
            "line" => {
                choose(1, second);
                let share = percent();
                let line = share.or_else(|| first.parse().ok());
                if line.is_some() {
                    cue.line = line;
                    cue.snap = share.is_none();
                }
            }
            _ => {}
        }
    }
    Some(cue)
}
/// The cues of a file, or `None` when it is no such file.
pub fn read(bytes: &[u8]) -> Option<Vec<Cue>> {
    let text = String::from_utf8_lossy(bytes).replace('\0', "\u{FFFD}");
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(&text);
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let rest = text.strip_prefix("WEBVTT")?;
    if !rest.is_empty() && !rest.starts_with([' ', '\t', '\n']) {
        return None;
    }
    let mut lines = text.split('\n').skip(1).peekable();
    let mut all = Vec::new();
    let mut before = "";
    while let Some(line) = lines.next() {
        if !line.contains("-->") {
            before = line;
            continue;
        }
        let id = std::mem::take(&mut before);
        let Some(mut cue) = timing(line) else {
            continue;
        };
        let mut body = Vec::new();
        while let Some(l) = lines.next_if(|l| !l.is_empty() && !l.contains("-->")) {
            body.push(l);
        }
        cue.id = Text::from(id);
        cue.text = Text::from(body.join("\n"));
        all.push(cue);
    }
    Some(all)
}

/// The few names of characters that such files know.
fn plain(s: &str) -> String {
    [
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&nbsp;", "\u{A0}"),
        ("&lrm;", "\u{200E}"),
        ("&rlm;", "\u{200F}"),
        ("&amp;", "&"),
    ]
    .iter()
    .fold(s.to_string(), |s, (name, c)| s.replace(name, c))
}
/// The text of a cue with its few tags as elements.
fn marked_up(vm: &mut Vm, text: &str) -> NodeId {
    let p = page(vm);
    let doc = p.doc();
    let top = p.dom.make_fragment(doc);
    if text.is_empty() {
        // Without words there is still a text, which is empty.
        let t = p.dom.make_text(doc, Text::new());
        p.dom.append(t, top);
    }
    let mut open: Vec<(String, NodeId)> = vec![(String::new(), top)];
    let mut rest = text;
    while !rest.is_empty() {
        let here = open[open.len() - 1].1;
        let Some(tag) = rest.strip_prefix('<') else {
            let end = rest.find('<').unwrap_or(rest.len());
            let words = plain(&rest[..end]);
            let t = p.dom.make_text(doc, Text::from(words));
            p.dom.append(t, here);
            rest = &rest[end..];
            continue;
        };
        let end = tag.find('>').unwrap_or(tag.len());
        let inside = &tag[..end];
        rest = tag.get(end + 1..).unwrap_or("");
        if let Some(name) = inside.strip_prefix('/') {
            // Tags that do not fit together are left out.
            if open.len() > 1 && open[open.len() - 1].0 == name {
                open.pop();
            }
            continue;
        }
        if let Some((_, "")) = time(inside) {
            let what = (Text::from("timestamp"), Text::from(inside));
            let n = p.dom.make(Some(doc), Data::Instruction(Box::new(what)));
            p.dom.append(n, here);
            continue;
        }
        let (head, note) = inside.split_once([' ', '\t', '\n']).unwrap_or((inside, ""));
        let mut names = head.split('.');
        let name = names.next().unwrap_or("");
        let element = match name {
            "b" | "i" | "u" | "ruby" | "rt" => name,
            "c" | "v" | "lang" => "span",
            _ => continue,
        };
        if name == "rt" && open[open.len() - 1].0 != "ruby" {
            continue;
        }
        let n = p.dom.make_element(doc, html_name(element));
        let classes: Vec<&str> = names.filter(|c| !c.is_empty()).collect();
        if !classes.is_empty() {
            let classes = Text::from(classes.join(" "));
            p.dom.set_attr(n, local_name!("class"), classes);
        }
        if name == "v" {
            p.dom
                .set_attr(n, local_name!("title"), Text::from(note.trim()));
        } else if name == "lang" {
            p.dom
                .set_attr(n, local_name!("lang"), Text::from(note.trim()));
        }
        p.dom.append(n, here);
        open.push((name.to_string(), n));
    }
    top
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_of_subtitles_gives_its_cues_and_skips_what_is_wrong() {
        let file = b"WEBVTT - a title\n\nNOTE nothing\n\nfirst\n00:01.500 --> 01:00:02.000 \
            align:start line:10%\nOne\ntwo\n\n0:1 --> 2\nlost\n\n00:03.000 --> 00:04.000\nThree";
        let all = read(file).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!((all[0].start, all[0].end), (1.5, 3602.0));
        assert_eq!(all[0].id.to_str(), "first");
        assert_eq!(all[0].text.to_str(), "One\ntwo");
        assert_eq!(
            (all[0].line, all[0].snap, all[0].words[3]),
            (Some(10.0), false, 1)
        );
        assert_eq!(all[1].text.to_str(), "Three");
        assert!(read(b"WEBVTTx").is_none());
    }
}
