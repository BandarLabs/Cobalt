//! `Intl.DisplayNames`, the names of languages, regions and the like, and
//! `Intl.supportedValuesOf`. The names are English where a language has none of
//! its own, see `words`.

use super::calendars::CALENDARS;
use super::data::{self, Locale};
use super::dates::zone_names;
use super::tag::{self, lookup, Tag};
use super::{
    alloc, currency, instance, proto_for_new, read_locales, resolve, units, words, Report,
};
use crate::value::{Res, Value};
use crate::vm::{Call, Vm};
use std::rc::Rc;

pub struct Names {
    locale: String,
    data: &'static Locale,
    style: &'static str,
    kind: &'static str,
    fallback: &'static str,
    language_display: &'static str,
}

#[inline(never)]
pub fn construct(vm: &mut Vm, c: &Call) -> Res<Value> {
    let proto = proto_for_new(vm, c, "DisplayNames", |i| i.intl_names_proto)?;
    let requested = read_locales(vm, c.arg(vm, 0))?;
    let options = c.arg(vm, 1);
    if options.is_undefined() {
        return Err(vm.type_error("Intl.DisplayNames needs options with a type"));
    }
    let options = super::strict_options(vm, options)?;
    options.matcher(vm)?;
    let style = options.choice(vm, "style", &["narrow", "short", "long"], "long")?;
    let kinds = [
        "language",
        "region",
        "script",
        "currency",
        "calendar",
        "dateTimeField",
    ];
    let Some(kind) = options.one_of(vm, "type", &kinds)? else {
        return Err(vm.type_error("Intl.DisplayNames needs the option type"));
    };
    let fallback = options.choice(vm, "fallback", &["code", "none"], "code")?;
    let displays = ["dialect", "standard"];
    let language_display = options.choice(vm, "languageDisplay", &displays, "dialect")?;
    let found = resolve(vm, &requested, &[]);
    let names = Names {
        locale: found.locale,
        data: found.data,
        style,
        kind,
        fallback,
        language_display,
    };
    Ok(alloc(vm, proto, Rc::new(names)))
}

#[inline(never)]
pub fn resolved_options(vm: &mut Vm, c: &Call) -> Res<Value> {
    let f = instance::<Names>(vm, c, "DisplayNames.prototype.resolvedOptions")?;
    let mut out = Report::new(vm);
    out.text(vm, "locale", &f.locale);
    out.text(vm, "style", f.style);
    out.text(vm, "type", f.kind);
    out.text(vm, "fallback", f.fallback);
    if f.kind == "language" {
        out.text(vm, "languageDisplay", f.language_display);
    }
    Ok(out.done())
}

#[inline(never)]
pub fn of(vm: &mut Vm, c: &Call) -> Res<Value> {
    let f = instance::<Names>(vm, c, "DisplayNames.prototype.of")?;
    let code = vm.to_text(c.arg(vm, 0))?;
    // The code in its proper case, and its name.
    let found = match f.kind {
        "language" => Tag::parse(&code)
            .filter(|t| t.base().len() == t.to_string().len())
            .map(|t| {
                (
                    t.to_string(),
                    language_name(f.data, &t, f.language_display == "dialect"),
                )
            }),
        "region" if tag::valid_region(&code) => {
            let code = code.to_ascii_uppercase();
            let short = match (f.style, code.as_str()) {
                ("long", _) => None,
                _ if !f.data.is_english() => None,
                (_, "US") => Some("US"),
                (_, "GB") => Some("UK"),
                (_, "HK") => Some("Hong Kong"),
                (_, "MO") => Some("Macao"),
                _ => None,
            };
            let name = short.or_else(|| region(f.data, &code)).map(str::to_owned);
            Some((code, name))
        }
        "script" if tag::valid_script(&code) => {
            let code = tag::title(&code);
            let name = lookup(SCRIPTS, &code).map(|name| match code.as_str() {
                "Hans" | "Hant" => format!("{name} Han"),
                _ => name.to_owned(),
            });
            Some((code, name))
        }
        "currency" if code.len() == 3 && code.bytes().all(|b| b.is_ascii_alphabetic()) => {
            let code = code.to_ascii_uppercase();
            let name = match f.style {
                "long" => currency::title(f.data, &code),
                style => {
                    let sign = currency::symbol(f.data, &code, style == "narrow");
                    (sign != code).then_some(sign)
                }
            };
            Some((code, name))
        }
        "calendar" if tag::is_keyword_value(&code) => {
            let code = tag::canonical_value("ca", &code);
            let name = lookup(CALENDAR_NAMES, &code).map(str::to_owned);
            Some((code, name))
        }
        "dateTimeField" => lookup(FIELDS, &code).map(|names| {
            let mut names = names.split(',');
            let long = names.next().unwrap_or_default();
            let short = names.next().unwrap_or(long);
            let name = if f.style == "long" { long } else { short };
            (code.clone(), Some(name.to_owned()))
        }),
        _ => None,
    };
    let Some((code, name)) = found else {
        return Err(vm.range_error(&format!("{code} is not a code for a {}", f.kind)));
    };
    Ok(match name {
        Some(name) => vm.new_str(&name),
        None if f.fallback == "code" => vm.new_str(&code),
        None => Value::UNDEFINED,
    })
}

#[inline(never)]
fn region(data: &Locale, code: &str) -> Option<&'static str> {
    words::name(data, words::REGION, code).or_else(|| lookup(REGIONS, code))
}

fn language_name(data: &Locale, tag: &Tag, dialect: bool) -> Option<String> {
    let mut script = tag.script.as_str();
    let mut place = tag.region.as_str();
    let own = |code: &str| words::name(data, words::LANGUAGE, code);
    if let Some(name) = own(&tag.to_string()).filter(|_| dialect) {
        return Some(name.to_owned());
    }
    let special = match (&*tag.language, script, place) {
        _ if !dialect || own(&tag.language).is_some() => None,
        ("en", "", "US") => Some("American English"),
        ("en", "", "GB") => Some("British English"),
        ("en", "", "AU") => Some("Australian English"),
        ("en", "", "CA") => Some("Canadian English"),
        ("fr", "", "CA") => Some("Canadian French"),
        ("fr", "", "CH") => Some("Swiss French"),
        ("de", "", "AT") => Some("Austrian German"),
        ("de", "", "CH") => Some("Swiss High German"),
        ("es", "", "419") => Some("Latin American Spanish"),
        ("es", "", "ES") => Some("European Spanish"),
        ("es", "", "MX") => Some("Mexican Spanish"),
        ("pt", "", "BR") => Some("Brazilian Portuguese"),
        ("pt", "", "PT") => Some("European Portuguese"),
        ("nl", "", "BE") => Some("Flemish"),
        ("ar", "", "001") => Some("Modern Standard Arabic"),
        ("fa", "", "AF") => Some("Dari"),
        ("ro", "", "MD") => Some("Moldavian"),
        _ => None,
    };
    if special.is_some() {
        place = "";
    }
    let mut name = match special {
        Some(name) => name.to_owned(),
        None => own(&tag.language)
            .or_else(|| lookup(LANGUAGE_NAMES, &tag.language))?
            .to_owned(),
    };
    if dialect && data.is_english() && tag.language == "zh" && matches!(script, "Hans" | "Hant") {
        let kind = if script == "Hans" {
            "Simplified"
        } else {
            "Traditional"
        };
        name = format!("{kind} Chinese");
        script = "";
    }
    let mut more = Vec::new();
    if !script.is_empty() {
        more.push(lookup(SCRIPTS, script).unwrap_or(script).to_owned());
    }
    if !place.is_empty() {
        more.push(region(data, place).unwrap_or(place).to_owned());
    }
    more.extend(tag.variants.iter().cloned());
    if !more.is_empty() {
        let (open, between, close) = match data.language {
            "zh" => ("（", "，", "）"),
            "ja" => (" (", "、", ")"),
            "ko" => ("(", ", ", ")"),
            _ => (" (", ", ", ")"),
        };
        name = format!("{name}{open}{}{close}", more.join(between));
    }
    Some(name)
}

pub fn supported_values_of(vm: &mut Vm, c: &Call) -> Res<Value> {
    let key = vm.to_text(c.arg(vm, 0))?;
    let words: Vec<String> = match key.as_str() {
        "calendar" => CALENDARS.iter().map(|&s| s.to_owned()).collect(),
        "collation" => vec!["eor".to_owned(), "phonebk".to_owned()],
        "currency" => currency::all().map(str::to_owned).collect(),
        "numberingSystem" => data::DIGITS.iter().map(|d| d.0.to_owned()).collect(),
        "timeZone" => zone_names(),
        "unit" => units::NAMES.map(str::to_owned).to_vec(),
        _ => return Err(vm.range_error(&format!("There is no list of values for {key}"))),
    };
    let words = words.iter().map(|w| vm.new_str(w)).collect();
    Ok(vm.new_array(words).into())
}

const CALENDAR_NAMES: &str = "\
    buddhist Buddhist Calendar|chinese Chinese Calendar|coptic Coptic Calendar|\
    dangi Dangi Calendar|ethioaa Ethiopic Amete Alem Calendar|ethiopic Ethiopic Calendar|\
    gregory Gregorian Calendar|hebrew Hebrew Calendar|indian Indian National Calendar|\
    islamic Hijri Calendar|islamic-civil Hijri Calendar (tabular, civil epoch)|\
    islamic-tbla Hijri Calendar (tabular, astronomical epoch)|\
    islamic-umalqura Hijri Calendar (Umm al-Qura)|iso8601 ISO-8601 Calendar|\
    japanese Japanese Calendar|persian Persian Calendar|roc Minguo Calendar";

const FIELDS: &str = "\
    day day|dayPeriod AM/PM|era era|hour hour,hr.|minute minute,min.|month month,mo.|\
    quarter quarter,qtr.|second second,sec.|timeZoneName time zone,zone|weekOfYear week,wk.|\
    weekday day of the week|year year,yr.";

const SCRIPTS: &str = "\
    Adlm Adlam|Arab Arabic|Armn Armenian|Beng Bangla|Bopo Bopomofo|Brai Braille|\
    Cans Unified Canadian Aboriginal Syllabics|Cher Cherokee|Copt Coptic|Cyrl Cyrillic|\
    Deva Devanagari|Egyp Egyptian hieroglyphs|Ethi Ethiopic|Geor Georgian|Goth Gothic|\
    Grek Greek|Gujr Gujarati|Guru Gurmukhi|Hang Hangul|Hani Han|Hans Simplified|\
    Hant Traditional|Hebr Hebrew|Hira Hiragana|Jpan Japanese|Kana Katakana|Khmr Khmer|\
    Knda Kannada|Kore Korean|Laoo Lao|Latn Latin|Mlym Malayalam|Mong Mongolian|Mymr Myanmar|\
    Nkoo N’Ko|Orya Odia|Runr Runic|Shaw Shavian|Sinh Sinhala|Syrc Syriac|Taml Tamil|Telu Telugu|\
    Tfng Tifinagh|Thaa Thaana|Thai Thai|Tibt Tibetan|Yiii Yi|Zmth Mathematical Notation|\
    Zsye Emoji|Zsym Symbols|Zxxx Unwritten|Zyyy Common|Zzzz Unknown Script";

const LANGUAGE_NAMES: &str = "\
    aa Afar|ab Abkhazian|af Afrikaans|ak Akan|am Amharic|an Aragonese|ar Arabic|\
    arz Egyptian Arabic|as Assamese|ast Asturian|av Avaric|ay Aymara|az Azerbaijani|ba Bashkir|\
    be Belarusian|bg Bulgarian|bi Bislama|bm Bambara|bn Bangla|bo Tibetan|br Breton|bs Bosnian|\
    ca Catalan|ce Chechen|ceb Cebuano|ch Chamorro|chr Cherokee|ckb Central Kurdish|co Corsican|\
    cr Cree|cs Czech|cu Church Slavic|cv Chuvash|cy Welsh|da Danish|de German|dsb Lower Sorbian|\
    dv Divehi|dz Dzongkha|ee Ewe|el Greek|en English|eo Esperanto|es Spanish|et Estonian|\
    eu Basque|fa Persian|ff Fula|fi Finnish|fil Filipino|fj Fijian|fo Faroese|fr French|\
    frr Northern Frisian|fur Friulian|fy Western Frisian|ga Irish|gd Scottish Gaelic|\
    gl Galician|gn Guarani|grc Ancient Greek|gsw Swiss German|gu Gujarati|gv Manx|ha Hausa|\
    hak Hakka Chinese|haw Hawaiian|he Hebrew|hi Hindi|hmn Hmong|hr Croatian|hsb Upper Sorbian|\
    ht Haitian Creole|hu Hungarian|hy Armenian|ia Interlingua|id Indonesian|ie Interlingue|\
    ig Igbo|ii Sichuan Yi|io Ido|is Icelandic|it Italian|iu Inuktitut|ja Japanese|jbo Lojban|\
    jv Javanese|ka Georgian|kab Kabyle|ki Kikuyu|kk Kazakh|kl Kalaallisut|km Khmer|kn Kannada|\
    ko Korean|kok Konkani|ks Kashmiri|ku Kurdish|kw Cornish|ky Kyrgyz|la Latin|lb Luxembourgish|\
    lg Ganda|li Limburgish|ln Lingala|lo Lao|lt Lithuanian|lv Latvian|mg Malagasy|mi Māori|\
    mk Macedonian|ml Malayalam|mn Mongolian|mr Marathi|ms Malay|mt Maltese|my Burmese|\
    nan Min Nan Chinese|nb Norwegian Bokmål|nds Low German|ne Nepali|nl Dutch|\
    nn Norwegian Nynorsk|no Norwegian|nv Navajo|ny Nyanja|oc Occitan|om Oromo|or Odia|\
    os Ossetic|pa Punjabi|pl Polish|ps Pashto|pt Portuguese|qu Quechua|rm Romansh|rn Rundi|\
    ro Romanian|ru Russian|rw Kinyarwanda|sa Sanskrit|sah Yakut|sc Sardinian|scn Sicilian|\
    sco Scots|sd Sindhi|se Northern Sami|si Sinhala|sk Slovak|sl Slovenian|sm Samoan|sn Shona|\
    so Somali|sq Albanian|sr Serbian|st Southern Sotho|su Sundanese|sv Swedish|sw Swahili|\
    syr Syriac|ta Tamil|te Telugu|tg Tajik|th Thai|ti Tigrinya|tk Turkmen|tlh Klingon|tn Tswana|\
    to Tongan|tr Turkish|ts Tsonga|tt Tatar|ty Tahitian|ug Uyghur|uk Ukrainian|\
    und Unknown language|ur Urdu|uz Uzbek|vi Vietnamese|vo Volapük|wa Walloon|wo Wolof|\
    wuu Wu Chinese|xh Xhosa|yi Yiddish|yo Yoruba|yue Cantonese|za Zhuang|zh Chinese|zu Zulu";

const REGIONS: &str = "\
    001 world|002 Africa|003 North America|005 South America|009 Oceania|013 Central America|\
    019 Americas|142 Asia|150 Europe|419 Latin America|AC Ascension Island|AD Andorra|\
    AE United Arab Emirates|AF Afghanistan|AG Antigua & Barbuda|AI Anguilla|AL Albania|\
    AM Armenia|AO Angola|AQ Antarctica|AR Argentina|AS American Samoa|AT Austria|AU Australia|\
    AW Aruba|AX Åland Islands|AZ Azerbaijan|BA Bosnia & Herzegovina|BB Barbados|BD Bangladesh|\
    BE Belgium|BF Burkina Faso|BG Bulgaria|BH Bahrain|BI Burundi|BJ Benin|BL St. Barthélemy|\
    BM Bermuda|BN Brunei|BO Bolivia|BQ Caribbean Netherlands|BR Brazil|BS Bahamas|BT Bhutan|\
    BV Bouvet Island|BW Botswana|BY Belarus|BZ Belize|CA Canada|CC Cocos (Keeling) Islands|\
    CD Congo - Kinshasa|CF Central African Republic|CG Congo - Brazzaville|CH Switzerland|\
    CI Côte d’Ivoire|CK Cook Islands|CL Chile|CM Cameroon|CN China|CO Colombia|CR Costa Rica|\
    CU Cuba|CV Cape Verde|CW Curaçao|CX Christmas Island|CY Cyprus|CZ Czechia|DE Germany|\
    DJ Djibouti|DK Denmark|DM Dominica|DO Dominican Republic|DZ Algeria|EC Ecuador|EE Estonia|\
    EG Egypt|EH Western Sahara|ER Eritrea|ES Spain|ET Ethiopia|EU European Union|FI Finland|\
    FJ Fiji|FK Falkland Islands|FM Micronesia|FO Faroe Islands|FR France|GA Gabon|\
    GB United Kingdom|GD Grenada|GE Georgia|GF French Guiana|GG Guernsey|GH Ghana|GI Gibraltar|\
    GL Greenland|GM Gambia|GN Guinea|GP Guadeloupe|GQ Equatorial Guinea|GR Greece|\
    GS South Georgia & South Sandwich Islands|GT Guatemala|GU Guam|GW Guinea-Bissau|GY Guyana|\
    HK Hong Kong SAR China|HM Heard & McDonald Islands|HN Honduras|HR Croatia|HT Haiti|\
    HU Hungary|IC Canary Islands|ID Indonesia|IE Ireland|IL Israel|IM Isle of Man|IN India|\
    IO British Indian Ocean Territory|IQ Iraq|IR Iran|IS Iceland|IT Italy|JE Jersey|JM Jamaica|\
    JO Jordan|JP Japan|KE Kenya|KG Kyrgyzstan|KH Cambodia|KI Kiribati|KM Comoros|\
    KN St. Kitts & Nevis|KP North Korea|KR South Korea|KW Kuwait|KY Cayman Islands|\
    KZ Kazakhstan|LA Laos|LB Lebanon|LC St. Lucia|LI Liechtenstein|LK Sri Lanka|LR Liberia|\
    LS Lesotho|LT Lithuania|LU Luxembourg|LV Latvia|LY Libya|MA Morocco|MC Monaco|MD Moldova|\
    ME Montenegro|MF St. Martin|MG Madagascar|MH Marshall Islands|MK North Macedonia|ML Mali|\
    MM Myanmar (Burma)|MN Mongolia|MO Macao SAR China|MP Northern Mariana Islands|MQ Martinique|\
    MR Mauritania|MS Montserrat|MT Malta|MU Mauritius|MV Maldives|MW Malawi|MX Mexico|\
    MY Malaysia|MZ Mozambique|NA Namibia|NC New Caledonia|NE Niger|NF Norfolk Island|NG Nigeria|\
    NI Nicaragua|NL Netherlands|NO Norway|NP Nepal|NR Nauru|NU Niue|NZ New Zealand|OM Oman|\
    PA Panama|PE Peru|PF French Polynesia|PG Papua New Guinea|PH Philippines|PK Pakistan|\
    PL Poland|PM St. Pierre & Miquelon|PN Pitcairn Islands|PR Puerto Rico|\
    PS Palestinian Territories|PT Portugal|PW Palau|PY Paraguay|QA Qatar|RE Réunion|RO Romania|\
    RS Serbia|RU Russia|RW Rwanda|SA Saudi Arabia|SB Solomon Islands|SC Seychelles|SD Sudan|\
    SE Sweden|SG Singapore|SH St. Helena|SI Slovenia|SJ Svalbard & Jan Mayen|SK Slovakia|\
    SL Sierra Leone|SM San Marino|SN Senegal|SO Somalia|SR Suriname|SS South Sudan|\
    ST São Tomé & Príncipe|SV El Salvador|SX Sint Maarten|SY Syria|SZ Eswatini|\
    TC Turks & Caicos Islands|TD Chad|TF French Southern Territories|TG Togo|TH Thailand|\
    TJ Tajikistan|TK Tokelau|TL Timor-Leste|TM Turkmenistan|TN Tunisia|TO Tonga|TR Türkiye|\
    TT Trinidad & Tobago|TV Tuvalu|TW Taiwan|TZ Tanzania|UA Ukraine|UG Uganda|\
    UM U.S. Outlying Islands|UN United Nations|US United States|UY Uruguay|UZ Uzbekistan|\
    VA Vatican City|VC St. Vincent & Grenadines|VE Venezuela|VG British Virgin Islands|\
    VI U.S. Virgin Islands|VN Vietnam|VU Vanuatu|WF Wallis & Futuna|WS Samoa|XK Kosovo|YE Yemen|\
    YT Mayotte|ZA South Africa|ZM Zambia|ZW Zimbabwe|ZZ Unknown Region";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_are_named_with_their_place() {
        let all = [CALENDAR_NAMES, FIELDS, SCRIPTS, LANGUAGE_NAMES, REGIONS];
        assert!(all.iter().all(|t| tag::words(t).is_sorted()));
        let name = |text: &str, dialect| {
            language_name(
                data::english(),
                &Tag::parse(text).expect("the tag is valid"),
                dialect,
            )
        };
        assert_eq!(name("en-US", true).as_deref(), Some("American English"));
        assert_eq!(
            name("en-US", false).as_deref(),
            Some("English (United States)")
        );
        assert_eq!(
            name("zh-Hant", true).as_deref(),
            Some("Traditional Chinese")
        );
        assert_eq!(
            name("sr-Latn-RS", true).as_deref(),
            Some("Serbian (Latin, Serbia)")
        );
        assert_eq!(name("xtg", true), None);
    }
}
