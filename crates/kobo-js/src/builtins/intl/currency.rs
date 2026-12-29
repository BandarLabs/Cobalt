//! Currencies by their three letters.

use super::data::Locale;
use super::tag::{self, lookup};
use super::words;

/// The code, the English name, and its plural where that is not an added `s`
/// (`=` when there is no difference). Sorted.
const NAMES: &str = "\
    AED United Arab Emirates dirham|AFN Afghan Afghani;=|ALL Albanian lek;Albanian lekë|\
    AMD Armenian dram|ANG Netherlands Antillean guilder|AOA Angolan kwanza|ARS Argentine peso|\
    AUD Australian dollar|AWG Aruban florin;=|AZN Azerbaijani manat|\
    BAM Bosnia-Herzegovina convertible mark|BBD Barbadian dollar|BDT Bangladeshi taka|\
    BGN Bulgarian lev;Bulgarian leva|BHD Bahraini dinar|BIF Burundian franc|BMD Bermudan dollar|\
    BND Brunei dollar|BOB Bolivian boliviano|BRL Brazilian real|BSD Bahamian dollar|\
    BTN Bhutanese ngultrum|BWP Botswanan pula|BYN Belarusian ruble|BZD Belize dollar|\
    CAD Canadian dollar|CDF Congolese franc|CHF Swiss franc|CLP Chilean peso|CNY Chinese yuan;=|\
    COP Colombian peso|CRC Costa Rican colón|CUP Cuban peso|CVE Cape Verdean escudo|\
    CZK Czech koruna|DJF Djiboutian franc|DKK Danish krone;Danish kroner|DOP Dominican peso|\
    DZD Algerian dinar|EGP Egyptian pound|ERN Eritrean nakfa|ETB Ethiopian birr|EUR euro|\
    FJD Fijian dollar|FKP Falkland Islands pound|GBP British pound|GEL Georgian lari|\
    GHS Ghanaian cedi|GIP Gibraltar pound|GMD Gambian dalasi|GNF Guinean franc|\
    GTQ Guatemalan quetzal|GYD Guyanaese dollar|HKD Hong Kong dollar|HNL Honduran lempira|\
    HTG Haitian gourde|HUF Hungarian forint|IDR Indonesian rupiah|ILS Israeli new shekel|\
    INR Indian rupee|IQD Iraqi dinar|IRR Iranian rial|ISK Icelandic króna;Icelandic krónur|\
    JMD Jamaican dollar|JOD Jordanian dinar|JPY Japanese yen;=|KES Kenyan shilling|\
    KGS Kyrgystani som|KHR Cambodian riel|KMF Comorian franc|KPW North Korean won;=|\
    KRW South Korean won;=|KWD Kuwaiti dinar|KYD Cayman Islands dollar|KZT Kazakhstani tenge|\
    LAK Laotian kip|LBP Lebanese pound|LKR Sri Lankan rupee|LRD Liberian dollar|\
    LSL Lesotho loti|LYD Libyan dinar|MAD Moroccan dirham|MDL Moldovan leu;Moldovan lei|\
    MGA Malagasy ariary|MKD Macedonian denar;Macedonian denari|MMK Myanmar kyat|\
    MNT Mongolian tugrik|MOP Macanese pataca|MRU Mauritanian ouguiya|MUR Mauritian rupee|\
    MVR Maldivian rufiyaa|MWK Malawian kwacha|MXN Mexican peso|MYR Malaysian ringgit|\
    MZN Mozambican metical|NAD Namibian dollar|NGN Nigerian naira|NIO Nicaraguan córdoba|\
    NOK Norwegian krone;Norwegian kroner|NPR Nepalese rupee|NZD New Zealand dollar|\
    OMR Omani rial|PAB Panamanian balboa|PEN Peruvian sol;Peruvian soles|\
    PGK Papua New Guinean kina;=|PHP Philippine peso|PKR Pakistani rupee|PLN Polish zloty|\
    PYG Paraguayan guarani|QAR Qatari riyal|RON Romanian leu;Romanian lei|RSD Serbian dinar|\
    RUB Russian ruble|RWF Rwandan franc|SAR Saudi riyal|SBD Solomon Islands dollar|\
    SCR Seychellois rupee|SDG Sudanese pound|SEK Swedish krona;Swedish kronor|\
    SGD Singapore dollar|SHP St. Helena pound|SLE Sierra Leonean leone|SOS Somali shilling|\
    SRD Surinamese dollar|SSP South Sudanese pound|STN São Tomé & Príncipe dobra|\
    SVC Salvadoran colón|SYP Syrian pound|SZL Swazi lilangeni;Swazi emalangeni|THB Thai baht;=|\
    TJS Tajikistani somoni|TMT Turkmenistani manat;=|TND Tunisian dinar|TOP Tongan paʻanga;=|\
    TRY Turkish lira;=|TTD Trinidad & Tobago dollar|TWD New Taiwan dollar|\
    TZS Tanzanian shilling|UAH Ukrainian hryvnia|UGX Ugandan shilling|USD US dollar|\
    UYU Uruguayan peso|UZS Uzbekistani som;=|VED Bolívar Soberano;Bolívar Soberanos|\
    VES Venezuelan bolívar|VND Vietnamese dong;=|VUV Vanuatu vatu|WST Samoan tala;=|\
    XAF Central African CFA franc|XCD East Caribbean dollar|XOF West African CFA franc|\
    XPF CFP franc|YER Yemeni rial|ZAR South African rand;=|ZMW Zambian kwacha|\
    ZWG Zimbabwean gold;=";

/// Signs as English writes them, which keeps dollars apart.
const SIGNS: &str = "AUD=A$ BRL=R$ CAD=CA$ CNY=CN¥ EUR=€ GBP=£ HKD=HK$ ILS=₪ INR=₹ JPY=¥ \
                     KRW=₩ MXN=MX$ NZD=NZ$ PHP=₱ TWD=NT$ USD=$ VND=₫ XAF=FCFA XCD=EC$ \
                     XOF=F\u{202f}CFA XPF=CFPF";
/// Signs that leave it to the page which dollar is meant.
const NARROW: &str = "AMD=֏ ARS=$ AUD=$ AZN=₼ BBD=$ BDT=৳ BMD=$ BND=$ BOB=Bs BRL=R$ BSD=$ \
                      BZD=$ CAD=$ CLP=$ CNY=¥ COP=$ CRC=₡ CUP=$ CZK=Kč DKK=kr DOP=$ EGP=E£ \
                      EUR=€ FJD=$ GBP=£ GEL=₾ GHS=GH₵ GTQ=Q GYD=$ HKD=$ HNL=L HUF=Ft IDR=Rp \
                      ILS=₪ INR=₹ ISK=kr JMD=$ JPY=¥ KHR=៛ KRW=₩ KYD=$ KZT=₸ LAK=₭ LBP=L£ \
                      LKR=Rs LRD=$ MNT=₮ MUR=Rs MXN=$ MYR=RM NAD=$ NGN=₦ NIO=C$ NOK=kr NPR=Rs \
                      NZD=$ PHP=₱ PKR=Rs PLN=zł PYG=₲ RON=lei RUB=₽ SBD=$ SEK=kr SGD=$ SRD=$ \
                      THB=฿ TRY=₺ TTD=$ TWD=$ UAH=₴ USD=$ UYU=$ VND=₫ XCD=$ ZAR=R ZMW=ZK";

#[inline(never)]
fn sign(list: &'static str, code: &str) -> Option<&'static str> {
    list.split(' ')
        .find_map(|w| w.strip_prefix(code)?.strip_prefix('='))
}

/// The sign for a currency, or its code when it has none.
#[inline(never)]
pub fn symbol(data: &Locale, code: &str, narrow: bool) -> String {
    let own = sign(data.symbols, code);
    let found = match (narrow, own) {
        (true, own) => sign(NARROW, code).or(own),
        // Some languages have signs for few, and write the others as codes.
        (false, None) if data.symbols.starts_with('*') => Some(code),
        (false, own) => own,
    };
    found
        .or_else(|| sign(SIGNS, code))
        .unwrap_or(code)
        .to_owned()
}

/// The name and what is said about its plural.
#[inline(never)]
fn entry(code: &str) -> Option<(&'static str, &'static str)> {
    let names = lookup(NAMES, code)?;
    Some(names.split_once(';').unwrap_or((names, "")))
}

/// `US dollars`, or the code.
#[inline(never)]
pub fn words(data: &Locale, code: &str, category: &str) -> String {
    if let Some(own) = words::name(data, words::CURRENCY, code) {
        let forms = own.split_once('=').map_or(own, |(_, forms)| forms);
        return words::form(forms, category).to_owned();
    }
    let one = category == "one";
    match entry(code) {
        Some((name, "")) if !one => format!("{name}s"),
        Some((name, plural)) => match plural {
            "" | "=" => name,
            _ if one => name,
            _ => plural,
        }
        .to_owned(),
        None => code.to_owned(),
    }
}

/// `US Dollar`, as it stands in a list.
#[inline(never)]
pub fn title(data: &Locale, code: &str) -> Option<String> {
    if let Some(own) = words::name(data, words::CURRENCY, code) {
        let bare = own.split_once('=').map(|(name, _)| name);
        return Some(bare.unwrap_or_else(|| words::form(own, "one")).to_owned());
    }
    let mut out = String::new();
    let mut starts = true;
    for c in entry(code)?.0.chars() {
        if starts {
            out.extend(c.to_uppercase());
        } else {
            out.push(c);
        }
        starts = c == ' ';
    }
    Some(out)
}

#[inline(never)]
pub fn all() -> impl Iterator<Item = &'static str> {
    tag::words(NAMES)
}

/// Digits after the point, by ISO 4217.
#[inline(never)]
pub fn digits(code: &str) -> usize {
    match code {
        "BIF" | "CLP" | "DJF" | "GNF" | "ISK" | "JPY" | "KMF" | "KRW" | "PYG" | "RWF" | "UGX"
        | "UYI" | "VND" | "VUV" | "XAF" | "XOF" | "XPF" => 0,
        "BHD" | "IQD" | "JOD" | "KWD" | "LYD" | "OMR" | "TND" => 3,
        "CLF" | "UYW" => 4,
        _ => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn currencies_have_their_names_and_signs() {
        assert!(all().is_sorted());
        let english = super::super::data::english();
        let words = |code, category| super::words(english, code, category);
        assert_eq!(words("USD", "other"), "US dollars");
        assert_eq!(words("JPY", "other"), "Japanese yen");
        assert_eq!(words("XYZ", "one"), "XYZ");
        assert_eq!(
            title(english, "BAM").as_deref(),
            Some("Bosnia-Herzegovina Convertible Mark")
        );
        assert_eq!(symbol(english, "CAD", false), "CA$");
        assert_eq!(symbol(english, "CAD", true), "$");
        assert_eq!(symbol(english, "CHF", false), "CHF");
    }
}
