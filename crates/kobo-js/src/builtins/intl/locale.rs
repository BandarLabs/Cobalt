//! `Intl.Locale`: a language tag as an object.

use super::data;
use super::tag::{self, Tag};
use super::{
    alloc, bad_tag, coerce_options, instance, not_a_choice, proto_for_new, Options, Report,
};
use crate::value::{Res, Value};
use crate::vm::{Call, NativeFn, Vm};
use std::rc::Rc;

pub struct Data {
    pub tag: Tag,
}

pub const METHODS: &[(&str, u8, NativeFn)] = &[
    ("toString", 0, to_string),
    ("maximize", 0, maximize),
    ("minimize", 0, minimize),
    ("getCalendars", 0, get_calendars),
    ("getCollations", 0, get_collations),
    ("getHourCycles", 0, get_hour_cycles),
    ("getNumberingSystems", 0, get_numbering_systems),
    ("getTimeZones", 0, get_time_zones),
    ("getTextInfo", 0, get_text_info),
    ("getWeekInfo", 0, get_week_info),
];

/// The getters that read a keyword of the tag.
const KEYWORDS: [(&str, &str); 7] = [
    ("calendar", "ca"),
    ("caseFirst", "kf"),
    ("collation", "co"),
    ("firstDayOfWeek", "fw"),
    ("hourCycle", "hc"),
    ("numberingSystem", "nu"),
    ("numeric", "kn"),
];

pub fn define_getters(vm: &mut Vm) {
    let proto = vm.intr.intl_locale_proto;
    let getters: [(&str, NativeFn); 12] = [
        ("baseName", |vm, c| part(vm, c, "baseName", |t| t.base())),
        ("language", |vm, c| {
            part(vm, c, "language", |t| t.language.clone())
        }),
        ("script", |vm, c| {
            part(vm, c, "script", |t| t.script.clone())
        }),
        ("region", |vm, c| {
            part(vm, c, "region", |t| t.region.clone())
        }),
        ("variants", |vm, c| {
            part(vm, c, "variants", |t| t.variants.join("-"))
        }),
        ("calendar", |vm, c| keyword(vm, c, 0)),
        ("caseFirst", |vm, c| keyword(vm, c, 1)),
        ("collation", |vm, c| keyword(vm, c, 2)),
        ("firstDayOfWeek", |vm, c| keyword(vm, c, 3)),
        ("hourCycle", |vm, c| keyword(vm, c, 4)),
        ("numberingSystem", |vm, c| keyword(vm, c, 5)),
        ("numeric", |vm, c| keyword(vm, c, 6)),
    ];
    for (name, run) in getters {
        super::getter(vm, proto, name, run);
    }
}

#[inline(never)]
fn this_tag(vm: &mut Vm, c: &Call, method: &str) -> Res<Rc<Data>> {
    instance::<Data>(vm, c, &format!("Locale.prototype.{method}"))
}

/// A part of the tag, undefined when it is not there.
#[inline(never)]
fn part(vm: &mut Vm, c: &Call, name: &str, read: fn(&Tag) -> String) -> Res<Value> {
    let l = this_tag(vm, c, name)?;
    let text = read(&l.tag);
    Ok(if text.is_empty() {
        Value::UNDEFINED
    } else {
        vm.new_str(&text)
    })
}
#[inline(never)]
fn keyword(vm: &mut Vm, c: &Call, which: usize) -> Res<Value> {
    let (name, key) = KEYWORDS[which];
    let l = this_tag(vm, c, name)?;
    let value = l.tag.keyword(key);
    if name == "numeric" {
        return Ok(value.is_some_and(str::is_empty).into());
    }
    Ok(match value {
        Some(v) => vm.new_str(v),
        None => Value::UNDEFINED,
    })
}

#[inline(never)]
pub fn construct(vm: &mut Vm, c: &Call) -> Res<Value> {
    let proto = proto_for_new(vm, c, "Locale", |i| i.intl_locale_proto)?;
    let given = c.arg(vm, 0);
    if !given.is_string() && !given.is_object() {
        let shown = vm.show(given);
        return Err(vm.type_error(&format!("A locale must be a string or object, not {shown}")));
    }
    let mut tag = super::read_locale(vm, given)?;
    let options = coerce_options(vm, c.arg(vm, 1))?;
    change_language(vm, &options, &mut tag)?;

    let calendar = options.keyword(vm, "calendar")?;
    let collation = options.keyword(vm, "collation")?;
    let first_day = match options.text(vm, "firstDayOfWeek")? {
        Some(day) => {
            let days = ["sun", "mon", "tue", "wed", "thu", "fri", "sat", "sun"];
            let named = day.parse::<usize>().ok().filter(|_| day.len() == 1);
            let day = match named.and_then(|i| days.get(i)) {
                Some(name) => (*name).to_owned(),
                None => day,
            };
            if !tag::is_keyword_value(&day) {
                return Err(not_a_choice(vm, "firstDayOfWeek", &day));
            }
            Some(day)
        }
        None => None,
    };
    let cycles = ["h11", "h12", "h23", "h24"];
    let cycle = options.one_of(vm, "hourCycle", &cycles)?.map(str::to_owned);
    let firsts = ["upper", "lower", "false"];
    let case_first = options.one_of(vm, "caseFirst", &firsts)?.map(str::to_owned);
    let numeric = options.switch(vm, "numeric")?;
    let numeric = numeric.map(|n| if n { "true" } else { "false" }.to_owned());
    let numbering = options.keyword(vm, "numberingSystem")?;
    let all = [
        ("ca", calendar),
        ("co", collation),
        ("fw", first_day),
        ("hc", cycle),
        ("kf", case_first),
        ("kn", numeric),
        ("nu", numbering),
    ];
    for (key, value) in all {
        if let Some(value) = value {
            tag.set_keyword(key, &value);
        }
    }
    Ok(alloc(vm, proto, Rc::new(Data { tag })))
}

/// `UpdateLanguageId`
fn change_language(vm: &mut Vm, options: &Options, tag: &mut Tag) -> Res<()> {
    let read = |vm: &mut Vm, name: &str, valid: fn(&str) -> bool| -> Res<Option<String>> {
        let text = options.text(vm, name)?;
        match text {
            Some(text) if !valid(&text) => Err(not_a_choice(vm, name, &text)),
            text => Ok(text.map(|t| t.to_ascii_lowercase())),
        }
    };
    let language = read(vm, "language", tag::valid_language)?;
    let script = read(vm, "script", tag::valid_script)?;
    let region = read(vm, "region", tag::valid_region)?;
    let variants = read(vm, "variants", tag::valid_variants)?;
    if language.is_none() && script.is_none() && region.is_none() && variants.is_none() {
        return Ok(());
    }
    if let Some(language) = language {
        tag.language = language;
    }
    if let Some(script) = script {
        tag.script = tag::title(&script);
    }
    if let Some(region) = region {
        tag.region = region.to_ascii_uppercase();
    }
    if let Some(variants) = variants {
        tag.variants = variants.split('-').map(str::to_owned).collect();
    }
    tag.canonicalize_language();
    // Putting parts together can make something that is not a tag any more.
    let text = tag.to_string();
    match Tag::parse(&text) {
        Some(sound) => *tag = sound,
        None => return Err(bad_tag(vm, &text)),
    }
    Ok(())
}

#[inline(never)]
fn to_string(vm: &mut Vm, c: &Call) -> Res<Value> {
    let l = this_tag(vm, c, "toString")?;
    Ok(vm.new_str(&l.tag.to_string()))
}
#[inline(never)]
fn changed(vm: &mut Vm, tag: Tag) -> Res<Value> {
    let proto = vm.intr.intl_locale_proto;
    Ok(alloc(vm, proto, Rc::new(Data { tag })))
}
#[inline(never)]
fn maximize(vm: &mut Vm, c: &Call) -> Res<Value> {
    let mut tag = this_tag(vm, c, "maximize")?.tag.clone();
    tag.maximize();
    changed(vm, tag)
}
#[inline(never)]
fn minimize(vm: &mut Vm, c: &Call) -> Res<Value> {
    let mut tag = this_tag(vm, c, "minimize")?.tag.clone();
    tag.minimize();
    changed(vm, tag)
}

// ---- What people of a language are used to ----

#[inline(never)]
fn list(vm: &mut Vm, words: &[&str]) -> Value {
    let words = words.iter().map(|w| vm.new_str(w)).collect();
    vm.new_array(words).into()
}
/// The value of a keyword alone, or else what is usual there.
#[inline(never)]
fn preferred(
    vm: &mut Vm,
    c: &Call,
    method: &str,
    key: &str,
    usual: fn(&Tag) -> Vec<&'static str>,
) -> Res<Value> {
    let l = this_tag(vm, c, method)?;
    if let Some(value) = l.tag.keyword(key) {
        return Ok(list(vm, &[value]));
    }
    let words = usual(&l.tag);
    Ok(list(vm, &words))
}

/// The region whose customs apply: the one asked for in the extensions, the
/// tag's own, or the likely one.
#[inline(never)]
fn region(tag: &Tag) -> String {
    let within = |key| {
        let value = tag.keyword(key)?;
        // Two letters or three digits, then a part of the region.
        let n = if value.as_bytes().first()?.is_ascii_digit() {
            3
        } else {
            2
        };
        value.get(..n).map(str::to_ascii_uppercase)
    };
    let own = Some(&tag.region).filter(|r| !r.is_empty()).cloned();
    let found = within("rg").or(own).or_else(|| within("sd"));
    found.unwrap_or_else(|| {
        let mut full = tag.clone();
        full.maximize();
        full.region
    })
}
#[inline(never)]
fn among(list: &str, region: &str) -> bool {
    list.split(' ').any(|r| r == region)
}

/// Calendars in use beside or before the common one, which is `=`.
const CALENDARS: &str = "\
    BD DJ DZ EH ER ID IQ JO KM LB LY MA MR MY NE OM PK PS SD SY TN YE\
    := islamic-civil islamic-tbla|AL AZ MV TJ TM TR UZ XK:= islamic-civil islamic-tbla|\
    AE BH KW QA:= islamic-umalqura islamic-civil islamic-tbla|\
    AF IR:persian = islamic-civil islamic-tbla|CN CX HK MO SG:= chinese|\
    EG:= coptic islamic-civil islamic-tbla|ET:= ethiopic|\
    IL:= hebrew islamic-civil islamic-tbla|IN:= indian|JP:= japanese|KR:= dangi|\
    SA:islamic-umalqura =|TH:buddhist =|TW:= roc chinese";

fn get_calendars(vm: &mut Vm, c: &Call) -> Res<Value> {
    preferred(vm, c, "getCalendars", "ca", |tag| {
        let region = region(tag);
        let found = CALENDARS.split('|').find_map(|line| {
            let (regions, words) = line.split_once(':')?;
            among(regions, &region).then_some(words)
        });
        let words = found.unwrap_or("=").split(' ');
        words
            .map(|w| if w == "=" { "gregory" } else { w })
            .collect()
    })
}
fn get_collations(vm: &mut Vm, c: &Call) -> Res<Value> {
    preferred(vm, c, "getCollations", "co", |tag| {
        // CollationsOfLocale specifies the root list when no prefix
        // matches a locale available to the collator.
        match data::best(tag) {
            Some((_, matched)) => super::collator::collations(&matched.language).to_vec(),
            None => vec!["emoji", "eor"],
        }
    })
}
/// Regions where a clock runs to twelve.
const TWELVE: &str = "\
    AE AG AL AS AU BB BD BH BM BN BS BT CA CO CY DJ DM DO DZ EG EH ER ET FJ FM GD GH GM GR GU GY \
    HK IN IQ JM JO KH KI KN KP KR KW KY LB LC LR LS LY MH MO MP MR MW MY NA NZ OM PA PG PH PK PR \
    PS PW QA SA SB SD SG SL SO SS SY SZ TC TD TN TO TT TW UM US VC VE VG VI VU WS YE ZM";

fn get_hour_cycles(vm: &mut Vm, c: &Call) -> Res<Value> {
    preferred(vm, c, "getHourCycles", "hc", |tag| {
        let region = region(tag);
        // Some languages keep to their own custom.
        let twelve = match (tag.language.as_str(), region.as_str()) {
            ("fr", "CA") | ("ku", "SY") => false,
            ("en" | "ar", "001") => true,
            _ => among(TWELVE, &region),
        };
        vec![if twelve { "h12" } else { "h23" }]
    })
}
/// Languages with digits of their own that are used beside the common ones.
const BESIDE: &str = "\
    ar arab|as beng|ckb arab|dz tibt|gu gujr|hi deva|km khmr|kn knda|ml mlym|my mymr|or orya|\
    pa guru|sa deva|ta tamldec|te telu|th thai|lo laoo|yue hanidec|zh hanidec|ur arabext";
/// Languages that use their own first of all.
const FIRST: &str =
    "bn beng|fa arabext|mr deva|ne deva|ps arabext|ckb arab|dz tibt|my mymr|sd arab";
/// Where Arabic is written with its own digits.
const ARAB_DIGITS: &str = "BH DJ EG ER IL IQ JO KM KW LB MR OM PS QA SA SD SO SS SY TD YE";

fn get_numbering_systems(vm: &mut Vm, c: &Call) -> Res<Value> {
    preferred(vm, c, "getNumberingSystems", "nu", |tag| {
        if tag.language == "ar" && among(ARAB_DIGITS, &tag.region) {
            return vec!["arab"];
        }
        let known = |table| tag::lookup(table, &tag.language).and_then(data::numbering);
        if let Some(own) = known(FIRST) {
            return vec![own];
        }
        ["latn"].into_iter().chain(known(BESIDE)).collect()
    })
}

/// The time zones of a region with only a few of them.
const ZONES: &str = "\
    AT Europe/Vienna|BE Europe/Brussels|BG Europe/Sofia|CH Europe/Zurich|\
    CN Asia/Shanghai Asia/Urumqi|CZ Europe/Prague|DE Europe/Berlin Europe/Busingen|\
    DK Europe/Copenhagen|EG Africa/Cairo|ES Africa/Ceuta Atlantic/Canary Europe/Madrid|\
    FI Europe/Helsinki|FR Europe/Paris|GB Europe/London|GR Europe/Athens|HK Asia/Hong_Kong|\
    HR Europe/Zagreb|HU Europe/Budapest|\
    ID Asia/Jakarta Asia/Jayapura Asia/Makassar Asia/Pontianak|IE Europe/Dublin|\
    IL Asia/Jerusalem|IN Asia/Kolkata|IT Europe/Rome|JP Asia/Tokyo|KR Asia/Seoul|\
    NL Europe/Amsterdam|NO Europe/Oslo|NZ Pacific/Auckland Pacific/Chatham|PL Europe/Warsaw|\
    PT Atlantic/Azores Atlantic/Madeira Europe/Lisbon|RO Europe/Bucharest|SE Europe/Stockholm|\
    SG Asia/Singapore|SK Europe/Bratislava|TH Asia/Bangkok|TR Europe/Istanbul|TW Asia/Taipei|\
    UA Europe/Kyiv|\
    US America/Adak America/Anchorage America/Boise America/Chicago America/Denver America/Detroit America/Indiana/Knox America/Indiana/Marengo America/Indiana/Petersburg America/Indiana/Tell_City America/Indiana/Vevay America/Indiana/Vincennes America/Indiana/Winamac America/Indianapolis America/Juneau America/Kentucky/Monticello America/Los_Angeles America/Louisville America/Menominee America/Metlakatla America/New_York America/Nome America/North_Dakota/Beulah America/North_Dakota/Center America/North_Dakota/New_Salem America/Phoenix America/Sitka America/Yakutat Pacific/Honolulu|\
    VN Asia/Ho_Chi_Minh|ZA Africa/Johannesburg";

fn get_time_zones(vm: &mut Vm, c: &Call) -> Res<Value> {
    let l = this_tag(vm, c, "getTimeZones")?;
    if l.tag.region.is_empty() {
        return Ok(Value::UNDEFINED);
    }
    let zones = tag::lookup(ZONES, &l.tag.region).unwrap_or_default();
    let zones: Vec<&str> = zones.split_whitespace().collect();
    Ok(list(vm, &zones))
}

/// Scripts by the side a line begins at. Of those that are on neither list
/// nobody can say.
const FROM_RIGHT: &str = "\
    Adlm Arab Aran Armi Avst Chrs Cprt Elym Garh Hatr Hebr Hung Khar Lydi Mand Mani Mend Merc \
    Mero Narb Nbat Nkoo Orkh Ougr Palm Phli Phlp Phnx Prti Rohg Samr Sarb Sidt Sogd Sogo Syrc \
    Syre Syrj Syrn Thaa Yezi";
const FROM_LEFT: &str = "\
    Aghb Ahom Armn Bali Bamu Bass Batk Beng Bhks Bopo Brah Bugi Buhd Cakm Cans Cari Cham Cher \
    Copt Cpmn Cyrl Deva Diak Dogr Dsrt Dupl Egyp Elba Ethi Geor Glag Gong Gonm Goth Gran Grek \
    Gujr Gukh Guru Hang Hani Hano Hans Hant Hira Hluw Hmng Hmnp Hrkt Ital Java Jpan Kali Kana \
    Kawi Khmr Khoj Kits Knda Kore Krai Kthi Lana Laoo Latf Latg Latn Lepc Limb Lina Linb Lisu \
    Lyci Mahj Maka Marc Medf Mlym Modi Mong Mroo Mtei Mult Mymr Nagm Nand Newa Nshu Ogam Olck \
    Onao Orya Osge Osma Pauc Perm Phag Plrd Rjng Runr Saur Sgnw Shaw Shrd Sidd Sind Sinh Sora \
    Soyo Sund Sunu Sylo Tagb Takr Tale Talu Taml Tang Tavt Telu Tfng Tglg Thai Tibt Tirh Tnsa \
    Todr Toto Tutg Ugar Vaii Vith Wara Wcho Xpeo Xsux Yiii Zanb";

fn get_text_info(vm: &mut Vm, c: &Call) -> Res<Value> {
    let mut tag = this_tag(vm, c, "getTextInfo")?.tag.clone();
    if tag.script.is_empty() {
        tag.maximize();
    }
    let mut out = Report::new(vm);
    if among(FROM_RIGHT, &tag.script) {
        out.text(vm, "direction", "rtl");
    } else if among(FROM_LEFT, &tag.script) {
        out.text(vm, "direction", "ltr");
    } else {
        out.value(vm, "direction", Value::UNDEFINED);
    }
    Ok(out.done())
}

/// Regions where the week starts on Sunday, and on Saturday.
const SUNDAY: &str = "\
    AG AS BD BR BS BT BW BZ CA CO DM DO ET GT GU HK HN ID IL IN JM JP KE KH KR LA MH MM MO MT MX \
    MZ NI NP PA PE PH PK PR PT PY SA SG SV TH TT TW UM US VE VI WS YE ZA ZW";
const SATURDAY: &str = "AE AF BH DJ DZ EG IQ IR JO KW LY OM QA SD SY";
/// Regions that rest on Friday and Saturday.
const FRIDAY_REST: &str = "BH DZ EG IL IQ JO KW LY OM QA SA SD SY YE";

fn get_week_info(vm: &mut Vm, c: &Call) -> Res<Value> {
    let l = this_tag(vm, c, "getWeekInfo")?;
    let days = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
    let asked = l
        .tag
        .keyword("fw")
        .and_then(|v| days.iter().position(|d| *d == v));
    let region = region(&l.tag);
    let first = match asked {
        Some(i) => i + 1,
        None if among(SUNDAY, &region) => 7,
        None if among(SATURDAY, &region) => 6,
        None if region == "MV" => 5,
        None => 1,
    };
    let rest: &[i32] = match region.as_str() {
        "AF" => &[4, 5],
        "IR" => &[5],
        "IN" | "UG" => &[7],
        _ if among(FRIDAY_REST, &region) => &[5, 6],
        _ => &[6, 7],
    };
    let rest = rest.iter().map(|d| Value::int(*d)).collect();
    let rest = vm.new_array(rest);
    let mut out = Report::new(vm);
    out.number(vm, "firstDay", first);
    out.value(vm, "weekend", rest.into());
    Ok(out.done())
}
