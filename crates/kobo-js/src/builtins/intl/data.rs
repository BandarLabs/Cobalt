//! How the most used languages write numbers and dates.
//!
//! The table is kept by hand and small. English is told in full. The other
//! languages have their separators, the order of their dates and the names of
//! months and days; their words for units, lengths of time and other
//! calendars are packed apart, see `words`. What is in neither comes out in
//! English.

use super::tag::Tag;

/// The names a language uses in dates and lists, in all its regions.
pub struct Words {
    pub months: &'static str,
    pub short_months: &'static str,
    /// Without a day beside them, where that makes a difference.
    pub alone: &'static str,
    pub short_alone: &'static str,
    /// From Sunday.
    pub days: &'static str,
    pub short_days: &'static str,
    pub and: &'static str,
    pub or: &'static str,
}

/// One language, or the way one region writes it.
pub struct Locale {
    pub language: &'static str,
    /// Given where the language is written in more than one.
    pub script: &'static str,
    /// Every region this holds for; the first is where the numbers are from.
    pub regions: &'static str,
    pub decimal: &'static str,
    pub group: &'static str,
    pub minus: &'static str,
    /// Digits before the first separator shows up, less three.
    pub least_group: u8,
    /// Groups of two after the first group of three.
    pub pairs: bool,
    /// `#` stands for the number and `¤` for the currency.
    pub percent: &'static str,
    pub currency: &'static str,
    /// Whether accounts put negative amounts in brackets.
    pub brackets: bool,
    /// Signs of currencies that are written differently here.
    pub symbols: &'static str,
    /// Zeros a word stands for, and the word; `~` is a space that holds.
    pub compact: &'static str,
    pub compact_long: &'static str,
    pub numbering: &'static str,
    pub calendar: &'static str,
    /// Whether a clock runs to twelve by custom.
    pub h12: bool,
    pub time: &'static str,
    /// An hour alone on a clock of 24.
    pub hour: &'static str,
    pub time12: &'static str,
    pub am: &'static str,
    pub pm: &'static str,
    /// Patterns parted by `|`: year, month and day in digits; year and month;
    /// month and day; the same three with a short month name; the same with a
    /// long one; a weekday `E` beside such a date `@`, for long weekdays after
    /// a `^`; then the full, medium and short styles.
    pub dates: &'static str,
    /// Between a date and a time; `<` when the time comes first.
    pub join: &'static str,
    /// The same with a long date.
    pub join_long: &'static str,
    pub words: &'static Words,
}

/// Places in [`Locale::dates`].
pub mod pattern {
    pub const NUMERIC: usize = 0;
    pub const SHORT_NAME: usize = 3;
    pub const LONG_NAME: usize = 6;
    pub const WEEKDAY: usize = 9;
    pub const FULL: usize = 10;
    pub const MEDIUM: usize = 11;
    pub const SHORT: usize = 12;
}

impl Locale {
    #[inline(never)]
    pub fn date(&self, which: usize) -> &'static str {
        self.dates.split('|').nth(which).unwrap_or("y-MM-dd")
    }
    #[inline(never)]
    pub fn is_english(&self) -> bool {
        self.language == "en"
    }
}

/// Item `i` of a list parted by commas.
#[inline(never)]
pub fn nth(list: &'static str, i: usize) -> &'static str {
    list.split(',').nth(i).unwrap_or_default()
}

macro_rules! words {
    ($name:ident, $months:literal, $short:literal, $alone:literal, $short_alone:literal,
     $days:literal, $short_days:literal, $and:literal, $or:literal) => {
        const $name: Words = Words {
            months: $months,
            short_months: $short,
            alone: $alone,
            short_alone: $short_alone,
            days: $days,
            short_days: $short_days,
            and: $and,
            or: $or,
        };
    };
}

words!(
    EN_WORDS,
    "January,February,March,April,May,June,July,August,September,October,November,December",
    "Jan,Feb,Mar,Apr,May,Jun,Jul,Aug,Sep,Oct,Nov,Dec",
    "",
    "",
    "Sunday,Monday,Tuesday,Wednesday,Thursday,Friday,Saturday",
    "Sun,Mon,Tue,Wed,Thu,Fri,Sat",
    "and",
    "or"
);
words!(
    GB_WORDS,
    "January,February,March,April,May,June,July,August,September,October,November,December",
    "Jan,Feb,Mar,Apr,May,Jun,Jul,Aug,Sept,Oct,Nov,Dec",
    "",
    "",
    "Sunday,Monday,Tuesday,Wednesday,Thursday,Friday,Saturday",
    "Sun,Mon,Tue,Wed,Thu,Fri,Sat",
    "and",
    "or"
);
words!(
    DE_WORDS,
    "Januar,Februar,März,April,Mai,Juni,Juli,August,September,Oktober,November,Dezember",
    "Jan.,Feb.,März,Apr.,Mai,Juni,Juli,Aug.,Sept.,Okt.,Nov.,Dez.",
    "",
    "Jan,Feb,Mär,Apr,Mai,Jun,Jul,Aug,Sep,Okt,Nov,Dez",
    "Sonntag,Montag,Dienstag,Mittwoch,Donnerstag,Freitag,Samstag",
    "So.,Mo.,Di.,Mi.,Do.,Fr.,Sa.",
    "und",
    "oder"
);
words!(
    AT_WORDS,
    "Jänner,Februar,März,April,Mai,Juni,Juli,August,September,Oktober,November,Dezember",
    "Jän.,Feb.,März,Apr.,Mai,Juni,Juli,Aug.,Sep.,Okt.,Nov.,Dez.",
    "",
    "Jän,Feb,Mär,Apr,Mai,Jun,Jul,Aug,Sep,Okt,Nov,Dez",
    "Sonntag,Montag,Dienstag,Mittwoch,Donnerstag,Freitag,Samstag",
    "So.,Mo.,Di.,Mi.,Do.,Fr.,Sa.",
    "und",
    "oder"
);
words!(
    FR_WORDS,
    "janvier,février,mars,avril,mai,juin,juillet,août,septembre,octobre,novembre,décembre",
    "janv.,févr.,mars,avr.,mai,juin,juil.,août,sept.,oct.,nov.,déc.",
    "",
    "",
    "dimanche,lundi,mardi,mercredi,jeudi,vendredi,samedi",
    "dim.,lun.,mar.,mer.,jeu.,ven.,sam.",
    "et",
    "ou"
);
words!(
    ES_WORDS,
    "enero,febrero,marzo,abril,mayo,junio,julio,agosto,septiembre,octubre,noviembre,diciembre",
    "ene,feb,mar,abr,may,jun,jul,ago,sept,oct,nov,dic",
    "",
    "",
    "domingo,lunes,martes,miércoles,jueves,viernes,sábado",
    "dom,lun,mar,mié,jue,vie,sáb",
    "y",
    "o"
);
words!(
    IT_WORDS,
    "gennaio,febbraio,marzo,aprile,maggio,giugno,luglio,agosto,settembre,ottobre,novembre,dicembre",
    "gen,feb,mar,apr,mag,giu,lug,ago,set,ott,nov,dic",
    "",
    "",
    "domenica,lunedì,martedì,mercoledì,giovedì,venerdì,sabato",
    "dom,lun,mar,mer,gio,ven,sab",
    "e",
    "o"
);
words!(
    PT_WORDS,
    "janeiro,fevereiro,março,abril,maio,junho,julho,agosto,setembro,outubro,novembro,dezembro",
    "jan.,fev.,mar.,abr.,mai.,jun.,jul.,ago.,set.,out.,nov.,dez.",
    "",
    "",
    "domingo,segunda-feira,terça-feira,quarta-feira,quinta-feira,sexta-feira,sábado",
    "dom.,seg.,ter.,qua.,qui.,sex.,sáb.",
    "e",
    "ou"
);
words!(
    NL_WORDS,
    "januari,februari,maart,april,mei,juni,juli,augustus,september,oktober,november,december",
    "jan,feb,mrt,apr,mei,jun,jul,aug,sep,okt,nov,dec",
    "",
    "",
    "zondag,maandag,dinsdag,woensdag,donderdag,vrijdag,zaterdag",
    "zo,ma,di,wo,do,vr,za",
    "en",
    "of"
);
words!(
    SV_WORDS,
    "januari,februari,mars,april,maj,juni,juli,augusti,september,oktober,november,december",
    "jan.,feb.,mars,apr.,maj,juni,juli,aug.,sep.,okt.,nov.,dec.",
    "",
    "",
    "söndag,måndag,tisdag,onsdag,torsdag,fredag,lördag",
    "sön,mån,tis,ons,tors,fre,lör",
    "och",
    "eller"
);
words!(
    DA_WORDS,
    "januar,februar,marts,april,maj,juni,juli,august,september,oktober,november,december",
    "jan.,feb.,mar.,apr.,maj,jun.,jul.,aug.,sep.,okt.,nov.,dec.",
    "",
    "",
    "søndag,mandag,tirsdag,onsdag,torsdag,fredag,lørdag",
    "søn.,man.,tirs.,ons.,tors.,fre.,lør.",
    "og",
    "eller"
);
words!(
    NB_WORDS,
    "januar,februar,mars,april,mai,juni,juli,august,september,oktober,november,desember",
    "jan.,feb.,mars,apr.,mai,juni,juli,aug.,sep.,okt.,nov.,des.",
    "",
    "",
    "søndag,mandag,tirsdag,onsdag,torsdag,fredag,lørdag",
    "søn.,man.,tir.,ons.,tor.,fre.,lør.",
    "og",
    "eller"
);
words!(
    FI_WORDS,
    "tammikuuta,helmikuuta,maaliskuuta,huhtikuuta,toukokuuta,kesäkuuta,heinäkuuta,elokuuta,\
     syyskuuta,lokakuuta,marraskuuta,joulukuuta",
    "tammik.,helmik.,maalisk.,huhtik.,toukok.,kesäk.,heinäk.,elok.,syysk.,lokak.,marrask.,jouluk.",
    "tammikuu,helmikuu,maaliskuu,huhtikuu,toukokuu,kesäkuu,heinäkuu,elokuu,syyskuu,lokakuu,\
     marraskuu,joulukuu",
    "tammi,helmi,maalis,huhti,touko,kesä,heinä,elo,syys,loka,marras,joulu",
    "sunnuntaina,maanantaina,tiistaina,keskiviikkona,torstaina,perjantaina,lauantaina",
    "su,ma,ti,ke,to,pe,la",
    "ja",
    "tai"
);
words!(
    PL_WORDS,
    "stycznia,lutego,marca,kwietnia,maja,czerwca,lipca,sierpnia,września,października,listopada,\
     grudnia",
    "sty,lut,mar,kwi,maj,cze,lip,sie,wrz,paź,lis,gru",
    "styczeń,luty,marzec,kwiecień,maj,czerwiec,lipiec,sierpień,wrzesień,październik,listopad,\
     grudzień",
    "",
    "niedziela,poniedziałek,wtorek,środa,czwartek,piątek,sobota",
    "niedz.,pon.,wt.,śr.,czw.,pt.,sob.",
    "i",
    "lub"
);
words!(
    CS_WORDS,
    "ledna,února,března,dubna,května,června,července,srpna,září,října,listopadu,prosince",
    "led,úno,bře,dub,kvě,čvn,čvc,srp,zář,říj,lis,pro",
    "leden,únor,březen,duben,květen,červen,červenec,srpen,září,říjen,listopad,prosinec",
    "",
    "neděle,pondělí,úterý,středa,čtvrtek,pátek,sobota",
    "ne,po,út,st,čt,pá,so",
    "a",
    "nebo"
);
words!(
    SK_WORDS,
    "januára,februára,marca,apríla,mája,júna,júla,augusta,septembra,októbra,novembra,decembra",
    "jan,feb,mar,apr,máj,jún,júl,aug,sep,okt,nov,dec",
    "január,február,marec,apríl,máj,jún,júl,august,september,október,november,december",
    "",
    "nedeľa,pondelok,utorok,streda,štvrtok,piatok,sobota",
    "ne,po,ut,st,št,pi,so",
    "a",
    "alebo"
);
words!(
    HU_WORDS,
    "január,február,március,április,május,június,július,augusztus,szeptember,október,november,\
     december",
    "jan.,febr.,márc.,ápr.,máj.,jún.,júl.,aug.,szept.,okt.,nov.,dec.",
    "",
    "",
    "vasárnap,hétfő,kedd,szerda,csütörtök,péntek,szombat",
    "V,H,K,Sze,Cs,P,Szo",
    "és",
    "vagy"
);
words!(
    RO_WORDS,
    "ianuarie,februarie,martie,aprilie,mai,iunie,iulie,august,septembrie,octombrie,noiembrie,\
     decembrie",
    "ian.,feb.,mar.,apr.,mai,iun.,iul.,aug.,sept.,oct.,nov.,dec.",
    "",
    "",
    "duminică,luni,marți,miercuri,joi,vineri,sâmbătă",
    "dum.,lun.,mar.,mie.,joi,vin.,sâm.",
    "și",
    "sau"
);
words!(
    TR_WORDS,
    "Ocak,Şubat,Mart,Nisan,Mayıs,Haziran,Temmuz,Ağustos,Eylül,Ekim,Kasım,Aralık",
    "Oca,Şub,Mar,Nis,May,Haz,Tem,Ağu,Eyl,Eki,Kas,Ara",
    "",
    "",
    "Pazar,Pazartesi,Salı,Çarşamba,Perşembe,Cuma,Cumartesi",
    "Paz,Pzt,Sal,Çar,Per,Cum,Cmt",
    "ve",
    "veya"
);
words!(
    RU_WORDS,
    "января,февраля,марта,апреля,мая,июня,июля,августа,сентября,октября,ноября,декабря",
    "янв.,февр.,мар.,апр.,мая,июн.,июл.,авг.,сент.,окт.,нояб.,дек.",
    "январь,февраль,март,апрель,май,июнь,июль,август,сентябрь,октябрь,ноябрь,декабрь",
    "янв.,февр.,март,апр.,май,июнь,июль,авг.,сент.,окт.,нояб.,дек.",
    "воскресенье,понедельник,вторник,среда,четверг,пятница,суббота",
    "вс,пн,вт,ср,чт,пт,сб",
    "и",
    "или"
);
words!(
    UK_WORDS,
    "січня,лютого,березня,квітня,травня,червня,липня,серпня,вересня,жовтня,листопада,грудня",
    "січ.,лют.,бер.,квіт.,трав.,черв.,лип.,серп.,вер.,жовт.,лист.,груд.",
    "січень,лютий,березень,квітень,травень,червень,липень,серпень,вересень,жовтень,листопад,\
     грудень",
    "",
    "неділя,понеділок,вівторок,середа,четвер,пʼятниця,субота",
    "нд,пн,вт,ср,чт,пт,сб",
    "і",
    "або"
);
words!(
    EL_WORDS,
    "Ιανουαρίου,Φεβρουαρίου,Μαρτίου,Απριλίου,Μαΐου,Ιουνίου,Ιουλίου,Αυγούστου,Σεπτεμβρίου,\
     Οκτωβρίου,Νοεμβρίου,Δεκεμβρίου",
    "Ιαν,Φεβ,Μαρ,Απρ,Μαΐ,Ιουν,Ιουλ,Αυγ,Σεπ,Οκτ,Νοε,Δεκ",
    "Ιανουάριος,Φεβρουάριος,Μάρτιος,Απρίλιος,Μάιος,Ιούνιος,Ιούλιος,Αύγουστος,Σεπτέμβριος,\
     Οκτώβριος,Νοέμβριος,Δεκέμβριος",
    "",
    "Κυριακή,Δευτέρα,Τρίτη,Τετάρτη,Πέμπτη,Παρασκευή,Σάββατο",
    "Κυρ,Δευ,Τρί,Τετ,Πέμ,Παρ,Σάβ",
    "και",
    "ή"
);
words!(
    BG_WORDS,
    "януари,февруари,март,април,май,юни,юли,август,септември,октомври,ноември,декември",
    "яну,фев,март,апр,май,юни,юли,авг,сеп,окт,ное,дек",
    "",
    "",
    "неделя,понеделник,вторник,сряда,четвъртък,петък,събота",
    "нд,пн,вт,ср,чт,пт,сб",
    "и",
    "или"
);
words!(
    HR_WORDS,
    "siječnja,veljače,ožujka,travnja,svibnja,lipnja,srpnja,kolovoza,rujna,listopada,studenoga,\
     prosinca",
    "sij,velj,ožu,tra,svi,lip,srp,kol,ruj,lis,stu,pro",
    "siječanj,veljača,ožujak,travanj,svibanj,lipanj,srpanj,kolovoz,rujan,listopad,studeni,\
     prosinac",
    "",
    "nedjelja,ponedjeljak,utorak,srijeda,četvrtak,petak,subota",
    "ned,pon,uto,sri,čet,pet,sub",
    "i",
    "ili"
);
words!(
    CA_WORDS,
    "de gener,de febrer,de març,d’abril,de maig,de juny,de juliol,d’agost,de setembre,d’octubre,\
     de novembre,de desembre",
    "de gen.,de febr.,de març,d’abr.,de maig,de juny,de jul.,d’ag.,de set.,d’oct.,de nov.,de des.",
    "gener,febrer,març,abril,maig,juny,juliol,agost,setembre,octubre,novembre,desembre",
    "gen.,febr.,març,abr.,maig,juny,jul.,ag.,set.,oct.,nov.,des.",
    "diumenge,dilluns,dimarts,dimecres,dijous,divendres,dissabte",
    "dg.,dl.,dt.,dc.,dj.,dv.,ds.",
    "i",
    "o"
);
words!(
    ID_WORDS,
    "Januari,Februari,Maret,April,Mei,Juni,Juli,Agustus,September,Oktober,November,Desember",
    "Jan,Feb,Mar,Apr,Mei,Jun,Jul,Agu,Sep,Okt,Nov,Des",
    "",
    "",
    "Minggu,Senin,Selasa,Rabu,Kamis,Jumat,Sabtu",
    "Min,Sen,Sel,Rab,Kam,Jum,Sab",
    "dan",
    "atau"
);
words!(
    VI_WORDS,
    "tháng 1,tháng 2,tháng 3,tháng 4,tháng 5,tháng 6,tháng 7,tháng 8,tháng 9,tháng 10,tháng 11,\
     tháng 12",
    "thg 1,thg 2,thg 3,thg 4,thg 5,thg 6,thg 7,thg 8,thg 9,thg 10,thg 11,thg 12",
    "",
    "",
    "Chủ Nhật,Thứ Hai,Thứ Ba,Thứ Tư,Thứ Năm,Thứ Sáu,Thứ Bảy",
    "CN,Th 2,Th 3,Th 4,Th 5,Th 6,Th 7",
    "và",
    "hoặc"
);
words!(
    HE_WORDS,
    "ינואר,פברואר,מרץ,אפריל,מאי,יוני,יולי,אוגוסט,ספטמבר,אוקטובר,נובמבר,דצמבר",
    "ינו׳,פבר׳,מרץ,אפר׳,מאי,יוני,יולי,אוג׳,ספט׳,אוק׳,נוב׳,דצמ׳",
    "",
    "",
    "יום ראשון,יום שני,יום שלישי,יום רביעי,יום חמישי,יום שישי,יום שבת",
    "יום א׳,יום ב׳,יום ג׳,יום ד׳,יום ה׳,יום ו׳,שבת",
    "ו",
    "או"
);
words!(
    FA_WORDS,
    "ژانویهٔ,فوریهٔ,مارس,آوریل,مهٔ,ژوئن,ژوئیهٔ,اوت,سپتامبر,اکتبر,نوامبر,دسامبر",
    "ژانویه,فوریه,مارس,آوریل,مه,ژوئن,ژوئیه,اوت,سپتامبر,اکتبر,نوامبر,دسامبر",
    "ژانویه,فوریه,مارس,آوریل,مه,ژوئن,ژوئیه,اوت,سپتامبر,اکتبر,نوامبر,دسامبر",
    "",
    "یکشنبه,دوشنبه,سه\u{200c}شنبه,چهارشنبه,پنجشنبه,جمعه,شنبه",
    "یکشنبه,دوشنبه,سه\u{200c}شنبه,چهارشنبه,پنجشنبه,جمعه,شنبه",
    "و",
    "یا"
);
words!(
    SR_WORDS,
    "јануар,фебруар,март,април,мај,јун,јул,август,септембар,октобар,новембар,децембар",
    "јан,феб,мар,апр,мај,јун,јул,авг,сеп,окт,нов,дец",
    "",
    "",
    "недеља,понедељак,уторак,среда,четвртак,петак,субота",
    "нед,пон,уто,сре,чет,пет,суб",
    "и",
    "или"
);
words!(
    AR_WORDS,
    "يناير,فبراير,مارس,أبريل,مايو,يونيو,يوليو,أغسطس,سبتمبر,أكتوبر,نوفمبر,ديسمبر",
    "يناير,فبراير,مارس,أبريل,مايو,يونيو,يوليو,أغسطس,سبتمبر,أكتوبر,نوفمبر,ديسمبر",
    "",
    "",
    "الأحد,الاثنين,الثلاثاء,الأربعاء,الخميس,الجمعة,السبت",
    "الأحد,الاثنين,الثلاثاء,الأربعاء,الخميس,الجمعة,السبت",
    "و",
    "أو"
);
words!(
    HI_WORDS,
    "जनवरी,फ़रवरी,मार्च,अप्रैल,मई,जून,जुलाई,अगस्त,सितंबर,अक्टूबर,नवंबर,दिसंबर",
    "जन॰,फ़र॰,मार्च,अप्रैल,मई,जून,जुल॰,अग॰,सित॰,अक्टू॰,नव॰,दिस॰",
    "",
    "",
    "रविवार,सोमवार,मंगलवार,बुधवार,गुरुवार,शुक्रवार,शनिवार",
    "रवि,सोम,मंगल,बुध,गुरु,शुक्र,शनि",
    "और",
    "या"
);
words!(
    TH_WORDS,
    "มกราคม,กุมภาพันธ์,มีนาคม,เมษายน,พฤษภาคม,มิถุนายน,กรกฎาคม,สิงหาคม,กันยายน,ตุลาคม,พฤศจิกายน,ธันวาคม",
    "ม.ค.,ก.พ.,มี.ค.,เม.ย.,พ.ค.,มิ.ย.,ก.ค.,ส.ค.,ก.ย.,ต.ค.,พ.ย.,ธ.ค.",
    "",
    "",
    "วันอาทิตย์,วันจันทร์,วันอังคาร,วันพุธ,วันพฤหัสบดี,วันศุกร์,วันเสาร์",
    "อา.,จ.,อ.,พ.,พฤ.,ศ.,ส.",
    "และ",
    "หรือ"
);
words!(
    JA_WORDS,
    "1月,2月,3月,4月,5月,6月,7月,8月,9月,10月,11月,12月",
    "1月,2月,3月,4月,5月,6月,7月,8月,9月,10月,11月,12月",
    "",
    "",
    "日曜日,月曜日,火曜日,水曜日,木曜日,金曜日,土曜日",
    "日,月,火,水,木,金,土",
    "、",
    "または"
);
words!(
    ZH_WORDS,
    "一月,二月,三月,四月,五月,六月,七月,八月,九月,十月,十一月,十二月",
    "1月,2月,3月,4月,5月,6月,7月,8月,9月,10月,11月,12月",
    "",
    "",
    "星期日,星期一,星期二,星期三,星期四,星期五,星期六",
    "周日,周一,周二,周三,周四,周五,周六",
    "和",
    "或"
);
words!(
    HANT_WORDS,
    "1月,2月,3月,4月,5月,6月,7月,8月,9月,10月,11月,12月",
    "1月,2月,3月,4月,5月,6月,7月,8月,9月,10月,11月,12月",
    "",
    "",
    "星期日,星期一,星期二,星期三,星期四,星期五,星期六",
    "週日,週一,週二,週三,週四,週五,週六",
    "和",
    "或"
);
words!(
    KO_WORDS,
    "1월,2월,3월,4월,5월,6월,7월,8월,9월,10월,11월,12월",
    "1월,2월,3월,4월,5월,6월,7월,8월,9월,10월,11월,12월",
    "",
    "",
    "일요일,월요일,화요일,수요일,목요일,금요일,토요일",
    "일,월,화,수,목,금,토",
    "및",
    "또는"
);

const EN: Locale = Locale {
    language: "en",
    script: "",
    regions: "US AS GU PH PR UM VI",
    decimal: ".",
    group: ",",
    minus: "-",
    least_group: 1,
    pairs: false,
    percent: "#%",
    currency: "¤#",
    brackets: true,
    symbols: "",
    compact: "3=K 6=M 9=B 12=T",
    compact_long: "3=~thousand 6=~million 9=~billion 12=~trillion",
    numbering: "latn",
    calendar: "gregory",
    h12: true,
    time: "HH:mm:ss",
    hour: "HH",
    time12: "h:mm:ss a",
    am: "AM",
    pm: "PM",
    dates: "M/d/y|M/y|M/d|MMM d, y|MMM y|MMM d|MMMM d, y|MMMM y|MMMM d|E, @\
            |EEEE, MMMM d, y|MMM d, y|M/d/yy",
    join: ", ",
    join_long: " at ",
    words: &EN_WORDS,
};

const GB: Locale = Locale {
    regions: "GB 001 150 AT BE CH CY DE DK FI IL IM JE GG MT NL SE SI",
    symbols: "USD=US$",
    h12: false,
    am: "am",
    pm: "pm",
    dates: "dd/MM/y|MM/y|dd/MM|d MMM y|MMM y|d MMM|d MMMM y|MMMM y|d MMMM|E, @^E @\
            |EEEE d MMMM y|d MMM y|dd/MM/y",
    words: &GB_WORDS,
    ..EN
};

const DE: Locale = Locale {
    language: "de",
    regions: "DE BE IT LU",
    decimal: ",",
    group: ".",
    percent: "#\u{a0}%",
    currency: "#\u{a0}¤",
    brackets: false,
    symbols: "USD=$ AUD=AU$ PTE=Esc.",
    compact: "6=~Mio. 9=~Mrd. 12=~Bio.",
    compact_long: "3=~Tausend 6=~Million/~Millionen 9=~Milliarde/~Milliarden \
                   12=~Billion/~Billionen",
    h12: false,
    hour: "HH 'Uhr'",
    dates: "d.M.y|M.y|d.M.|d. MMM y|MMM y|d. MMM|d. MMMM y|MMMM y|d. MMMM|E, @\
            |EEEE, d. MMMM y|dd.MM.y|dd.MM.yy",
    join_long: " um ",
    words: &DE_WORDS,
    ..EN
};

const FR: Locale = Locale {
    language: "fr",
    regions: "FR BE LU MC GP MQ RE",
    decimal: ",",
    group: "\u{202f}",
    percent: "#\u{202f}%",
    currency: "#\u{a0}¤",
    brackets: true,
    symbols: "USD=$US GBP=£GB AUD=$AU CAD=$CA HKD=$HK JPY=JPY MXN=$MX NZD=$NZ TWD=TWD CNY=CNY",
    compact: "3=~k 6=~M 9=~Md 12=~Bn",
    compact_long: "3=~mille 6=~million/~millions 9=~milliard/~milliards 12=~billion/~billions",
    h12: false,
    hour: "HH 'h'",
    dates: "dd/MM/y|MM/y|dd/MM|d MMM y|MMM y|d MMM|d MMMM y|MMMM y|d MMMM|E @\
            |EEEE d MMMM y|d MMM y|dd/MM/y",
    join: " ",
    join_long: " à ",
    words: &FR_WORDS,
    ..EN
};

const ES: Locale = Locale {
    language: "es",
    regions: "ES IC EA",
    decimal: ",",
    group: ".",
    least_group: 2,
    percent: "#\u{a0}%",
    currency: "#\u{a0}¤",
    brackets: false,
    symbols: "USD=US$ GBP=GBP JPY=JPY CNY=CNY CAD=CAD AUD=AUD MXN=MXN HKD=HKD NZD=NZD INR=INR \
              KRW=KRW BRL=BRL",
    compact: "3=~mil 6=~M 12=~B",
    compact_long: "3=~mil 6=~millón/~millones 12=~billón/~billones",
    h12: false,
    time: "H:mm:ss",
    hour: "H",
    am: "a.\u{a0}m.",
    pm: "p.\u{a0}m.",
    dates: "d/M/y|M/y|d/M|d MMM y|MMM y|d MMM|d 'de' MMMM 'de' y|MMMM 'de' y|d 'de' MMMM|E, @\
            |EEEE, d 'de' MMMM 'de' y|d MMM y|d/M/yy",
    join_long: ", ",
    words: &ES_WORDS,
    ..EN
};
const MX: Locale = Locale {
    regions: "MX 419 CU DO GT HN NI PA PE",
    decimal: ".",
    group: ",",
    least_group: 1,
    percent: "#\u{a0}%",
    currency: "¤#",
    symbols: "MXN=$ USD=USD GBP=GBP JPY=JPY CNY=CNY CAD=CAD AUD=AUD EUR=EUR",
    dates: "d/M/y|M/y|d/M|d MMM y|MMM y|d MMM|d 'de' MMMM 'de' y|MMMM 'de' y|d 'de' MMMM|E, @\
            |EEEE, d 'de' MMMM 'de' y|d MMM y|dd/MM/yy",
    time: "HH:mm:ss",
    hour: "HH",
    ..ES
};
const AR_ES: Locale = Locale {
    regions: "AR",
    least_group: 1,
    currency: "¤\u{a0}#",
    symbols: "ARS=$ USD=US$",
    time: "HH:mm:ss",
    hour: "HH",
    ..ES
};

const PT: Locale = Locale {
    language: "pt",
    regions: "BR",
    decimal: ",",
    group: ".",
    currency: "¤\u{a0}#",
    brackets: true,
    symbols: "USD=US$",
    compact: "3=~mil 6=~mi 9=~bi 12=~tri",
    compact_long: "3=~mil 6=~milhão/~milhões 9=~bilhão/~bilhões 12=~trilhão/~trilhões",
    h12: false,
    dates: "dd/MM/y|MM/y|dd/MM|d 'de' MMM 'de' y|MMM 'de' y|d 'de' MMM|d 'de' MMMM 'de' y\
            |MMMM 'de' y|d 'de' MMMM|E, @|EEEE, d 'de' MMMM 'de' y|d 'de' MMM 'de' y|dd/MM/y",
    join_long: " às ",
    words: &PT_WORDS,
    ..EN
};

const NB: Locale = Locale {
    language: "nb",
    regions: "NO SJ",
    decimal: ",",
    group: "\u{a0}",
    minus: "\u{2212}",
    percent: "#\u{a0}%",
    currency: "#\u{a0}¤",
    brackets: false,
    symbols: "NOK=kr USD=USD",
    compact: "3=k 6=~mill. 9=~mrd. 12=~bill.",
    compact_long: "3=~tusen 6=~million/~millioner 9=~milliard/~milliarder 12=~billion/~billioner",
    h12: false,
    am: "a.m.",
    pm: "p.m.",
    dates: "d.M.y|M.y|d.M.|d. MMM y|MMM y|d. MMM|d. MMMM y|MMMM y|d. MMMM|E @\
            |EEEE d. MMMM y|d. MMM y|dd.MM.y",
    join_long: " kl. ",
    words: &NB_WORDS,
    ..EN
};

const AR: Locale = Locale {
    language: "ar",
    regions: "EG BH IQ JO KW LB OM QA SD SY YE PS",
    decimal: "\u{66b}",
    group: "\u{66c}",
    minus: "\u{61c}-",
    percent: "#\u{66a}\u{61c}",
    currency: "\u{200f}#\u{a0}¤",
    brackets: false,
    symbols: "EGP=ج.م.\u{200f} SAR=ر.س.\u{200f} AED=د.إ.\u{200f} USD=US$",
    compact: "3=~ألف 6=~مليون 9=~مليار 12=~ترليون",
    compact_long: "",
    numbering: "arab",
    am: "ص",
    pm: "م",
    dates: "d\u{200f}/M\u{200f}/y|M\u{200f}/y|d/\u{200f}M|d MMM y|MMM y|d MMM|d MMMM y|MMMM y\
            |d MMMM|E، @|EEEE، d MMMM y|dd\u{200f}/MM\u{200f}/y|d\u{200f}/M\u{200f}/y",
    join: "، ",
    join_long: " في ",
    words: &AR_WORDS,
    ..EN
};

const ZH: Locale = Locale {
    language: "zh",
    script: "Hans",
    regions: "CN SG MY",
    symbols: "CNY=¥ JPY=JP¥ USD=US$ AUD=AU$ KRW=￦",
    compact: "4=万 8=亿 12=万亿",
    compact_long: "4=万 8=亿 12=万亿",
    h12: false,
    hour: "HH时",
    time12: "ah:mm:ss",
    am: "上午",
    pm: "下午",
    dates: "y/M/d|y/M|M/d|y年M月d日|y年M月|M月d日|y年M月d日|y年M月|M月d日|@E\
            |y年M月d日EEEE|y年M月d日|y/M/d",
    join: " ",
    join_long: " ",
    words: &ZH_WORDS,
    ..EN
};

/// Where a language appears more than once, its first entry stands for it
/// when no region is given.
pub static LOCALES: &[Locale] = &[
    EN,
    GB,
    Locale {
        regions: "AU",
        symbols: "AUD=$ USD=USD EUR=EUR GBP=GBP JPY=JPY CNY=CNY NZD=NZD CAD=CAD INR=INR",
        h12: true,
        ..GB
    },
    Locale {
        regions: "NZ",
        symbols: "NZD=$ USD=US$",
        h12: true,
        dates: "d/MM/y|MM/y|d/MM|d MMM y|MMM y|d MMM|d MMMM y|MMMM y|d MMMM|E, @\
                |EEEE, d MMMM y|d/MM/y|d/MM/yy",
        ..GB
    },
    Locale {
        regions: "CA",
        symbols: "CAD=$ USD=US$",
        am: "a.m.",
        pm: "p.m.",
        dates: "y-MM-dd|y-MM|MM-dd|MMM d, y|MMM y|MMM d|MMMM d, y|MMMM y|MMMM d|E, @\
                |EEEE, MMMM d, y|MMM d, y|y-MM-dd",
        ..EN
    },
    Locale {
        regions: "IN",
        pairs: true,
        symbols: "USD=$",
        compact: "3=K 5=L 7=Cr",
        compact_long: "3=~thousand 5=~lakh/~lakh 7=~crore",
        h12: true,
        dates: "d/M/y|M/y|d/M|d MMM y|MMM y|d MMM|d MMMM y|MMMM y|d MMMM|E, @\
                |EEEE, d MMMM y|d MMM y|dd/MM/yy",
        ..GB
    },
    Locale {
        regions: "IE",
        dates: "d/M/y|M/y|d/M|d MMM y|MMM y|d MMM|d MMMM y|MMMM y|d MMMM|E, @^E @\
                |EEEE d MMMM y|d MMM y|dd/MM/y",
        ..GB
    },
    Locale {
        regions: "ZA",
        decimal: ",",
        group: "\u{a0}",
        symbols: "ZAR=R USD=US$",
        dates: "y/MM/dd|MM/y|MM/dd|dd MMM y|MMM y|dd MMM|dd MMMM y|MMMM y|d MMMM|E, @\
                |EEEE, dd MMMM y|dd MMM y|y/MM/dd",
        ..GB
    },
    Locale {
        regions: "HK SG",
        h12: true,
        symbols: "USD=US$",
        ..GB
    },
    DE,
    Locale {
        regions: "AT",
        group: "\u{a0}",
        currency: "¤\u{a0}#",
        words: &AT_WORDS,
        ..DE
    },
    Locale {
        regions: "CH LI",
        decimal: ".",
        group: "’",
        percent: "#%",
        currency: "¤\u{a0}#",
        ..DE
    },
    FR,
    Locale {
        regions: "CA",
        group: "\u{a0}",
        percent: "#\u{a0}%",
        symbols: "CAD=$ USD=$\u{a0}US GBP=£",
        am: "a.m.",
        pm: "p.m.",
        dates: "y-MM-dd|y-MM|MM-dd|d MMM y|MMM y|d MMM|d MMMM y|MMMM y|d MMMM|E @\
                |EEEE d MMMM y|d MMM y|y-MM-dd",
        ..FR
    },
    Locale {
        regions: "CH",
        percent: "#%",
        dates: "dd.MM.y|MM.y|dd.MM.|d MMM y|MMM y|d MMM|d MMMM y|MMMM y|d MMMM|E @\
                |EEEE, d MMMM y|d MMM y|dd.MM.yy",
        ..FR
    },
    ES,
    MX,
    Locale {
        regions: "US PR",
        symbols: "USD=$",
        h12: true,
        ..MX
    },
    AR_ES,
    Locale {
        regions: "CL",
        currency: "¤#",
        symbols: "CLP=$ USD=US$",
        dates: "dd-MM-y|MM-y|dd-MM|d MMM y|MMM y|d MMM|d 'de' MMMM 'de' y|MMMM 'de' y\
                |d 'de' MMMM|E, @|EEEE, d 'de' MMMM 'de' y|dd-MM-y|dd-MM-yy",
        ..AR_ES
    },
    Locale {
        regions: "CO",
        symbols: "COP=$ USD=US$",
        h12: true,
        ..AR_ES
    },
    Locale {
        regions: "BO EC PY UY VE",
        symbols: "USD=US$",
        ..AR_ES
    },
    Locale {
        language: "it",
        regions: "IT CH SM VA",
        symbols: "USD=USD JPY=JPY CNY=CN¥",
        percent: "#%",
        least_group: 1,
        compact: "6=~Mln 9=~Mrd 12=~Bln",
        compact_long: "3=~mille/mila 6=~milione/~milioni 9=~miliardo/~miliardi \
                       12=~mille~miliardi/mila~miliardi",
        time: "HH:mm:ss",
        hour: "HH",
        am: "AM",
        pm: "PM",
        dates: "d/M/y|M/y|d/M|d MMM y|MMM y|d MMM|d MMMM y|MMMM y|d MMMM|E @\
                |EEEE d MMMM y|d MMM y|dd/MM/yy",
        join_long: " alle ore ",
        words: &IT_WORDS,
        ..ES
    },
    PT,
    Locale {
        regions: "PT AO CV MZ GW",
        group: "\u{a0}",
        least_group: 2,
        currency: "#\u{a0}¤",
        symbols: "USD=US$ BRL=R$",
        compact: "3=~mil 6=~M 12=~Bi",
        compact_long: "3=~mil 6=~milhão/~milhões 12=~bilião/~biliões",
        am: "da manhã",
        pm: "da tarde",
        dates: "dd/MM/y|MM/y|dd/MM|d/MM/y|MM/y|d/MM|d 'de' MMMM 'de' y\
                |MMMM 'de' y|d 'de' MMMM|E, @|EEEE, d 'de' MMMM 'de' y|dd/MM/y|dd/MM/yy",
        ..PT
    },
    Locale {
        language: "nl",
        regions: "NL BE SR CW",
        decimal: ",",
        group: ".",
        currency: "¤\u{a0}-#",
        symbols: "USD=US$ AUD=AU$ CAD=C$",
        compact: "3=K 6=~mln. 9=~mld. 12=~bln.",
        compact_long: "3=~duizend 6=~miljoen 9=~miljard 12=~biljoen",
        h12: false,
        am: "a.m.",
        pm: "p.m.",
        dates: "d-M-y|M-y|d-M|d MMM y|MMM y|d MMM|d MMMM y|MMMM y|d MMMM|E @\
                |EEEE d MMMM y|d MMM y|dd-MM-y",
        join_long: " om ",
        words: &NL_WORDS,
        ..EN
    },
    Locale {
        language: "sv",
        regions: "SE FI AX",
        symbols: "SEK=kr USD=US$ NOK=NOK DKK=Dkr",
        compact: "3=~tn 6=~mn 9=~md 12=~bn",
        compact_long: "3=~tusen 6=~miljon/~miljoner 9=~miljard/~miljarder 12=~biljon/~biljoner",
        am: "fm",
        pm: "em",
        dates: "y-MM-dd|y-MM|d/M|d MMM y|MMM y|d MMM|d MMMM y|MMMM y|d MMMM|E @\
                |EEEE d MMMM y|d MMM y|y-MM-dd",
        join: " ",
        words: &SV_WORDS,
        ..NB
    },
    Locale {
        language: "da",
        regions: "DK GL",
        group: ".",
        minus: "-",
        symbols: "DKK=kr. USD=$",
        compact: "3=~t 6=~mio. 9=~mia. 12=~bio.",
        compact_long: "3=~tusind 6=~million/~millioner 9=~milliard/~milliarder \
                       12=~billion/~billioner",
        time: "HH.mm.ss",
        am: "AM",
        pm: "PM",
        time12: "h.mm.ss a",
        dates: "d.M.y|M.y|d.M|d. MMM y|MMM y|d. MMM|d. MMMM y|MMMM y|d. MMMM|E @^E 'den' @\
                |EEEE 'den' d. MMMM y|d. MMM y|dd.MM.y",
        join: " ",
        words: &DA_WORDS,
        ..NB
    },
    NB,
    Locale {
        language: "no",
        ..NB
    },
    Locale {
        language: "fi",
        regions: "FI",
        symbols: "USD=$ AUD=AUD CAD=CAD GBP=£ JPY=¥",
        compact: "3=~t. 6=~milj. 9=~mrd. 12=~bilj.",
        compact_long: "3=~tuhat/~tuhatta 6=~miljoona/~miljoonaa 9=~miljardi/~miljardia \
                       12=~biljoona/~biljoonaa",
        time: "H.mm.ss",
        hour: "H",
        time12: "h.mm.ss a",
        am: "ap.",
        pm: "ip.",
        dates: "d.M.y|M.y|d.M.|d. MMM y|LLL y|d. MMM|d. MMMM y|LLLL y|d. MMMM|E @\
                |EEEE d. MMMM y|d.M.y|d.M.y",
        join: " klo ",
        join_long: " klo ",
        words: &FI_WORDS,
        ..NB
    },
    Locale {
        language: "pl",
        regions: "PL",
        group: "\u{a0}",
        percent: "#%",
        symbols: "PLN=zł USD=USD GBP=GBP JPY=JPY",
        compact: "3=~tys. 6=~mln 9=~mld 12=~bln",
        compact_long: "",
        time: "HH:mm:ss",
        hour: "HH",
        am: "AM",
        pm: "PM",
        dates: "d.MM.y|MM.y|d.MM|d MMM y|LLL y|d MMM|d MMMM y|LLLL y|d MMMM|E, @\
                |EEEE, d MMMM y|d MMM y|d.MM.y",
        words: &PL_WORDS,
        ..ES
    },
    Locale {
        language: "cs",
        regions: "CZ",
        group: "\u{a0}",
        least_group: 1,
        symbols: "CZK=Kč USD=US$",
        compact: "3=~tis. 6=~mil. 9=~mld. 12=~bil.",
        compact_long: "",
        am: "dop.",
        pm: "odp.",
        dates: "d. M. y|M/y|d. M.|d. MMM y|LLL y|d. MMM|d. MMMM y|LLLL y|d. MMMM|E @\
                |EEEE d. MMMM y|d. M. y|dd.MM.yy",
        join: " ",
        join_long: " v ",
        words: &CS_WORDS,
        ..ES
    },
    Locale {
        language: "sk",
        regions: "SK",
        group: "\u{a0}",
        least_group: 1,
        symbols: "USD=USD",
        compact: "3=~tis. 6=~mil. 9=~mld. 12=~bil.",
        compact_long: "",
        am: "AM",
        pm: "PM",
        dates: "d. M. y|M/y|d. M.|d. M. y|M/y|d. M.|d. MMMM y|LLLL y|d. MMMM|E @\
                |EEEE d. MMMM y|d. M. y|d. M. y",
        join: " ",
        join_long: " o ",
        words: &SK_WORDS,
        ..ES
    },
    Locale {
        language: "hu",
        regions: "HU",
        group: "\u{a0}",
        percent: "#%",
        symbols: "HUF=Ft EUR=EUR USD=USD",
        compact: "3=~E 6=~M 9=~Mrd 12=~B",
        compact_long: "3=~ezer 6=~millió 9=~milliárd 12=~billió",
        am: "de.",
        pm: "du.",
        time12: "a h:mm:ss",
        dates: "y. MM. dd.|y. MM.|MM. dd.|y. MMM d.|y. MMM|MMM d.|y. MMMM d.|y. MMMM|MMMM d.|@, E\
                |y. MMMM d., EEEE|y. MMM d.|y. MM. dd.",
        join: " ",
        join_long: " ",
        words: &HU_WORDS,
        ..ES
    },
    Locale {
        language: "ro",
        regions: "RO MD",
        least_group: 1,
        symbols: "RON=RON USD=USD GBP=GBP",
        compact: "3=~K 6=~mil. 9=~mld. 12=~tril.",
        compact_long: "",
        time: "HH:mm:ss",
        hour: "HH",
        am: "a.m.",
        pm: "p.m.",
        dates: "dd.MM.y|MM.y|dd.MM|d MMM y|MMM y|d MMM|d MMMM y|MMMM y|d MMMM|E, @\
                |EEEE, d MMMM y|d MMM y|dd.MM.y",
        join_long: " la ",
        words: &RO_WORDS,
        ..ES
    },
    Locale {
        language: "tr",
        regions: "TR CY",
        least_group: 1,
        percent: "%#",
        currency: "¤#",
        brackets: true,
        symbols: "TRY=₺ USD=$",
        compact: "3=~B 6=~Mn 9=~Mr 12=~Tn",
        compact_long: "3=~bin 6=~milyon 9=~milyar 12=~trilyon",
        time: "HH:mm:ss",
        hour: "HH",
        time12: "a h:mm:ss",
        am: "ÖÖ",
        pm: "ÖS",
        dates: "dd.MM.y|MM/y|dd/MM|d MMM y|MMM y|d MMM|d MMMM y|MMMM y|d MMMM|@ E\
                |d MMMM y EEEE|d MMM y|d.MM.y",
        join: " ",
        join_long: " ",
        words: &TR_WORDS,
        ..ES
    },
    Locale {
        language: "ru",
        regions: "RU BY KZ KG MD UA",
        group: "\u{a0}",
        least_group: 1,
        symbols: "RUB=₽ USD=$ UAH=₴",
        compact: "3=~тыс. 6=~млн 9=~млрд 12=~трлн",
        compact_long: "",
        time: "HH:mm:ss",
        hour: "HH",
        am: "AM",
        pm: "PM",
        dates: "dd.MM.y|MM.y|dd.MM|d MMM y 'г'.|LLL y 'г'.|d MMM|d MMMM y 'г'.|LLLL y 'г'.\
                |d MMMM|E, @|EEEE, d MMMM y 'г'.|d MMM y 'г'.|dd.MM.y",
        join_long: " в ",
        words: &RU_WORDS,
        ..ES
    },
    Locale {
        language: "uk",
        regions: "UA",
        group: "\u{a0}",
        least_group: 1,
        percent: "#%",
        symbols: "UAH=₴ USD=USD",
        compact: "3=~тис. 6=~млн 9=~млрд 12=~трлн",
        compact_long: "",
        time: "HH:mm:ss",
        hour: "HH",
        am: "дп",
        pm: "пп",
        dates: "dd.MM.y|MM.y|dd.MM|d MMM y 'р'.|LLL y 'р'.|d MMM|d MMMM y 'р'.|LLLL y 'р'.\
                |d MMMM|E, @|EEEE, d MMMM y 'р'.|d MMM y 'р'.|dd.MM.yy",
        join_long: " о ",
        words: &UK_WORDS,
        ..ES
    },
    Locale {
        language: "el",
        regions: "GR CY",
        least_group: 1,
        percent: "#%",
        symbols: "USD=$",
        compact: "3=~χιλ. 6=~εκ. 9=~δισ. 12=~τρισ.",
        compact_long: "",
        h12: true,
        time: "HH:mm:ss",
        hour: "HH",
        am: "π.μ.",
        pm: "μ.μ.",
        dates: "d/M/y|M/y|d/M|d MMM y|LLL y|d MMM|d MMMM y|LLLL y|d MMMM|E, @\
                |EEEE, d MMMM y|d MMM y|d/M/yy",
        join_long: " στις ",
        words: &EL_WORDS,
        ..ES
    },
    Locale {
        language: "bg",
        regions: "BG",
        group: "\u{a0}",
        percent: "#%",
        symbols: "BGN=лв. USD=щ.д.",
        compact: "3=~хил. 6=~млн. 9=~млрд. 12=~трлн.",
        compact_long: "",
        time: "H:mm:ss 'ч'.",
        hour: "H 'ч'.",
        am: "пр.об.",
        pm: "сл.об.",
        dates: "d.MM.y 'г'.|MM.y 'г'.|d.MM|d MMM y 'г'.|MMM y 'г'.|d MMM|d MMMM y 'г'.\
                |MMMM y 'г'.|d MMMM|E, @|EEEE, d MMMM y 'г'.|d.MM.y 'г'.|d.MM.yy 'г'.",
        join_long: " в ",
        words: &BG_WORDS,
        ..ES
    },
    Locale {
        language: "hr",
        regions: "HR BA",
        least_group: 1,
        minus: "\u{2212}",
        symbols: "USD=USD GBP=GBP",
        compact: "3=~tis. 6=~mil. 9=~mlr. 12=~bil.",
        compact_long: "",
        time: "HH:mm:ss",
        hour: "HH",
        am: "AM",
        pm: "PM",
        dates: "dd. MM. y.|MM. y.|dd. MM.|d. MMM y.|LLL y.|d. MMM|d. MMMM y.|LLLL y.|d. MMMM\
                |E, @|EEEE, d. MMMM y.|d. MMM y.|dd. MM. y.",
        join: " ",
        join_long: " u ",
        words: &HR_WORDS,
        ..ES
    },
    Locale {
        language: "sr",
        regions: "RS ME XK",
        least_group: 1,
        symbols: "USD=US$ BAM=КМ KRW=KRW AUD=AUD",
        compact: "3=~хиљ. 6=~мил. 9=~млрд. 12=~бил.",
        compact_long: "3=~хиљада 6=~милион/~милиона 9=~милијарда/~милијарди 12=~билион/~билиона",
        time: "HH:mm:ss",
        hour: "HH",
        am: "AM",
        pm: "PM",
        dates: "d. M. y.|M. y.|d. M.|d. MMM y.|LLL y.|d. MMM|d. MMMM y.|LLLL y.|d. MMMM|E, @\
                |EEEE, d. MMMM y.|d. M. y.|d. M. y.",
        join: " ",
        join_long: " ",
        words: &SR_WORDS,
        ..ES
    },
    Locale {
        language: "fa",
        regions: "IR",
        decimal: "\u{66b}",
        group: "\u{66c}",
        minus: "\u{200e}\u{2212}",
        percent: "#\u{66a}",
        currency: "\u{200e}¤\u{a0}#",
        symbols: "CNY=¥CN CAD=$CA IRR=ریال AFN=؋",
        compact: "3=~هزار 6=~میلیون 9=~میلیارد 12=~تریلیون",
        compact_long: "3=~هزار 6=~میلیون 9=~میلیارد 12=~هزارمیلیارد",
        numbering: "arabext",
        calendar: "persian",
        h12: false,
        time: "H:mm:ss",
        hour: "H",
        am: "ق.ظ.",
        pm: "ب.ظ.",
        dates: "y/M/d|y/M|M/d|d MMM y|LLL y|d MMM|d MMMM y|LLLL y|d MMMM|E @\
                |EEEE d MMMM y|d MMM y|y/M/d",
        join: "،\u{200f} ",
        join_long: " ساعت ",
        words: &FA_WORDS,
        ..EN
    },
    Locale {
        language: "ca",
        regions: "ES AD FR IT",
        least_group: 1,
        symbols: "USD=USD",
        compact: "3=m 6=~M 9=~000~M 12=~B",
        compact_long: "",
        dates: "d/M/y|M/y|d/M|d MMM y|LLL y|d MMM|d MMMM 'del' y|LLLL 'del' y|d MMMM|E, @\
                |EEEE, d MMMM 'del' y|d MMM y|d/M/yy",
        join_long: " a les ",
        words: &CA_WORDS,
        ..ES
    },
    Locale {
        language: "id",
        regions: "ID",
        least_group: 1,
        percent: "#%",
        currency: "¤\u{a0}#",
        symbols: "IDR=Rp USD=US$",
        compact: "3=~rb 6=~jt 9=~M 12=~T",
        compact_long: "3=~ribu 6=~juta 9=~miliar 12=~triliun",
        time: "HH.mm.ss",
        hour: "HH",
        time12: "h.mm.ss a",
        am: "AM",
        pm: "PM",
        dates: "d/M/y|M/y|d/M|d MMM y|MMM y|d MMM|d MMMM y|MMMM y|d MMMM|E, @\
                |EEEE, dd MMMM y|d MMM y|dd/MM/yy",
        join_long: " pukul ",
        words: &ID_WORDS,
        ..ES
    },
    Locale {
        language: "vi",
        regions: "VN",
        least_group: 1,
        percent: "#%",
        symbols: "VND=₫ USD=US$",
        compact: "3=~N 6=~Tr 9=~T 12=~NT",
        compact_long: "3=~nghìn 6=~triệu 9=~tỷ 12=~nghìn~tỷ",
        time: "HH:mm:ss",
        hour: "HH",
        am: "SA",
        pm: "CH",
        dates: "d/M/y|M/y|d/M|d MMM, y|MMM y|d MMM|d MMMM, y|MMMM, y|d MMMM|E, @\
                |EEEE, d MMMM, y|d MMM, y|d/M/yy",
        join: "< ",
        join_long: "< ",
        words: &VI_WORDS,
        ..ES
    },
    Locale {
        language: "he",
        regions: "IL",
        minus: "\u{200e}-",
        currency: "\u{200f}#\u{a0}¤",
        brackets: false,
        symbols: "ILS=₪ USD=$",
        compact: "3=K\u{200f} 6=M\u{200f} 9=B\u{200f} 12=T\u{200f}",
        compact_long: "",
        h12: false,
        time: "H:mm:ss",
        hour: "H",
        am: "לפנה״צ",
        pm: "אחה״צ",
        dates: "d.M.y|M.y|d.M|d בMMM y|MMM y|d בMMM|d בMMMM y|MMMM y|d בMMMM|E, @\
                |EEEE, d בMMMM y|d בMMM y|d.M.y",
        join_long: " בשעה ",
        words: &HE_WORDS,
        ..EN
    },
    AR,
    Locale {
        regions: "SA",
        calendar: "islamic-umalqura",
        ..AR
    },
    Locale {
        regions: "AE DZ EH LY MA TN",
        decimal: ".",
        group: ",",
        minus: "\u{200e}-",
        percent: "#\u{200e}%\u{200e}",
        numbering: "latn",
        ..AR
    },
    Locale {
        language: "hi",
        regions: "IN",
        pairs: true,
        symbols: "USD=$",
        compact: "3=~हज़ार 5=~लाख 7=~क॰ 9=~अ॰ 11=~ख॰",
        compact_long: "3=~हज़ार 5=~लाख 7=~करोड़ 9=~अरब 11=~खरब",
        am: "am",
        pm: "pm",
        dates: "d/M/y|M/y|d/M|d MMM y|MMM y|d MMM|d MMMM y|MMMM y|d MMMM|E, @\
                |EEEE, d MMMM y|d MMM y|d/M/yy",
        join_long: " को ",
        words: &HI_WORDS,
        ..EN
    },
    Locale {
        language: "th",
        regions: "TH",
        symbols: "THB=฿ USD=US$",
        compact: "3=K 6=M 9=B 12=T",
        compact_long: "3=~พัน 4=~หมื่น 5=~แสน 6=~ล้าน 9=~พันล้าน 12=~ล้านล้าน",
        calendar: "buddhist",
        h12: false,
        hour: "HH",
        am: "ก่อนเที่ยง",
        pm: "หลังเที่ยง",
        dates: "d/M/y|M/y|d/M|d MMM y|MMM y|d MMM|d MMMM y|MMMM y|d MMMM|E @\
                |EEEEที่ d MMMM พุทธศักราช y|d MMM y|d/M/yy",
        join: " ",
        join_long: " เวลา ",
        words: &TH_WORDS,
        ..EN
    },
    Locale {
        language: "ja",
        script: "",
        regions: "JP",
        symbols: "JPY=￥ CNY=元 USD=$",
        compact: "4=万 8=億 12=兆",
        compact_long: "4=万 8=億 12=兆",
        time: "H:mm:ss",
        hour: "H時",
        am: "午前",
        pm: "午後",
        dates: "y/M/d|y/M|M/d|y年M月d日|y年M月|M月d日|y年M月d日|y年M月|M月d日|@(E)^@E\
                |y年M月d日EEEE|y/MM/dd|y/MM/dd",
        words: &JA_WORDS,
        ..ZH
    },
    ZH,
    Locale {
        script: "Hant",
        regions: "TW",
        symbols: "TWD=$ USD=US$ KRW=￦ CNY=CN¥ JPY=¥",
        compact: "4=萬 8=億 12=兆",
        compact_long: "4=萬 8=億 12=兆",
        h12: true,
        dates: "y/M/d|y/M|M/d|y年M月d日|y年M月|M月d日|y年M月d日|y年M月|M月d日|@（E）^@ E\
                |y年M月d日 EEEE|y年M月d日|y/M/d",
        words: &HANT_WORDS,
        ..ZH
    },
    Locale {
        script: "Hant",
        regions: "HK MO",
        symbols: "USD=US$ HKD=HK$ KRW=￦ CNY=CN¥ JPY=JP¥",
        compact: "3=K 6=M 9=B 12=T",
        compact_long: "4=萬 8=億 12=兆",
        h12: true,
        dates: "d/M/y|M/y|d/M|y年M月d日|y年M月|M月d日|y年M月d日|y年M月|M月d日|@（E）^@E\
                |y年M月d日EEEE|y年M月d日|d/M/y",
        words: &HANT_WORDS,
        ..ZH
    },
    Locale {
        language: "ko",
        script: "",
        regions: "KR KP",
        symbols: "KRW=₩ USD=US$",
        compact: "3=천 4=만 8=억 12=조",
        compact_long: "3=천 4=만 8=억 12=조",
        h12: true,
        hour: "H시",
        time12: "a h:mm:ss",
        am: "오전",
        pm: "오후",
        dates: "y. M. d.|y. M.|M. d.|y년 MMM d일|y년 MMM|MMM d일|y년 MMMM d일|y년 MMMM|MMMM d일\
                |@ (E)^@ E|y년 MMMM d일 EEEE|y. M. d.|yy. M. d.",
        words: &KO_WORDS,
        ..ZH
    },
];

/// The entry for a tag with its extensions left aside, exactly as given: a
/// region that is not in the table is not found.
pub fn exact(tag: &Tag) -> Option<&'static Locale> {
    if !tag.variants.is_empty() {
        return None;
    }
    LOCALES.iter().find(|l| {
        l.language == tag.language
            && (tag.script.is_empty() || l.script == tag.script)
            && (tag.region.is_empty() || l.regions.split(' ').any(|r| r == tag.region))
    })
}

/// The longest beginning of a tag that is in the table.
#[inline(never)]
pub fn best(tag: &Tag) -> Option<(&'static Locale, Tag)> {
    let mut short = Tag::of(&tag.language, &tag.script, &tag.region);
    short.variants.clone_from(&tag.variants);
    loop {
        if let Some(found) = exact(&short) {
            return Some((found, short));
        }
        if short.variants.pop().is_some() {
        } else if !short.region.is_empty() {
            short.region.clear();
        } else if !short.script.is_empty() {
            short.script.clear();
        } else {
            return None;
        }
    }
}

/// The numbering systems whose digits are ten characters in a row, by the
/// first of them. Sorted.
pub const DIGITS: &[(&str, u32)] = &[
    ("adlm", 0x1E950),
    ("ahom", 0x11730),
    ("arab", 0x660),
    ("arabext", 0x6F0),
    ("bali", 0x1B50),
    ("beng", 0x9E6),
    ("bhks", 0x11C50),
    ("brah", 0x11066),
    ("cakm", 0x11136),
    ("cham", 0xAA50),
    ("deva", 0x966),
    ("diak", 0x11950),
    ("fullwide", 0xFF10),
    ("gara", 0x10D40),
    ("gong", 0x11DA0),
    ("gonm", 0x11D50),
    ("gujr", 0xAE6),
    ("gukh", 0x16130),
    ("guru", 0xA66),
    ("hanidec", 0),
    ("hmng", 0x16B50),
    ("hmnp", 0x1E140),
    ("java", 0xA9D0),
    ("kali", 0xA900),
    ("kawi", 0x11F50),
    ("khmr", 0x17E0),
    ("knda", 0xCE6),
    ("krai", 0x16D70),
    ("lana", 0x1A80),
    ("lanatham", 0x1A90),
    ("laoo", 0xED0),
    ("latn", 0x30),
    ("lepc", 0x1C40),
    ("limb", 0x1946),
    ("mathbold", 0x1D7CE),
    ("mathdbl", 0x1D7D8),
    ("mathmono", 0x1D7F6),
    ("mathsanb", 0x1D7EC),
    ("mathsans", 0x1D7E2),
    ("mlym", 0xD66),
    ("modi", 0x11650),
    ("mong", 0x1810),
    ("mroo", 0x16A60),
    ("mtei", 0xABF0),
    ("mymr", 0x1040),
    ("mymrepka", 0x116DA),
    ("mymrpao", 0x116D0),
    ("mymrshan", 0x1090),
    ("mymrtlng", 0xA9F0),
    ("nagm", 0x1E4F0),
    ("newa", 0x11450),
    ("nkoo", 0x7C0),
    ("olck", 0x1C50),
    ("onao", 0x1E5F1),
    ("orya", 0xB66),
    ("osma", 0x104A0),
    ("outlined", 0x1CCF0),
    ("rohg", 0x10D30),
    ("saur", 0xA8D0),
    ("segment", 0x1FBF0),
    ("shrd", 0x111D0),
    ("sind", 0x112F0),
    ("sinh", 0xDE6),
    ("sora", 0x110F0),
    ("sund", 0x1BB0),
    ("sunu", 0x11BF0),
    ("takr", 0x116C0),
    ("talu", 0x19D0),
    ("tamldec", 0xBE6),
    ("telu", 0xC66),
    ("thai", 0xE50),
    ("tibt", 0xF20),
    ("tirh", 0x114D0),
    ("tnsa", 0x16AC0),
    ("tols", 0x11DE0),
    ("vaii", 0xA620),
    ("wara", 0x118E0),
    ("wcho", 0x1E2F0),
];

pub fn numbering(name: &str) -> Option<&'static str> {
    let i = DIGITS.binary_search_by(|(n, _)| (*n).cmp(name)).ok()?;
    Some(DIGITS[i].0)
}

/// Text with its digits written in another system.
#[inline(never)]
pub fn with_digits(text: String, numbering: &str) -> String {
    if numbering == "latn" {
        return text;
    }
    let zero = DIGITS
        .iter()
        .find(|(n, _)| *n == numbering)
        .map_or(0x30, |d| d.1);
    text.chars()
        .map(|c| match c.to_digit(10) {
            Some(d) if zero == 0 => "〇一二三四五六七八九".chars().nth(d as usize).unwrap_or(c),
            Some(d) => char::from_u32(zero + d).unwrap_or(c),
            None => c,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_has_all_its_names_and_patterns() {
        assert!(DIGITS.is_sorted());
        for l in LOCALES {
            let what = l.language;
            assert_eq!(l.dates.split('|').count(), 13, "{what}");
            let w = l.words;
            for months in [w.months, w.short_months, w.alone, w.short_alone] {
                assert!(
                    months.is_empty() || months.split(',').count() == 12,
                    "{what}: {months}"
                );
            }
            for days in [w.days, w.short_days] {
                assert_eq!(days.split(',').count(), 7, "{what}");
            }
            for words in [l.compact, l.compact_long] {
                for word in words.split(' ').filter(|w| !w.is_empty()) {
                    let (zeros, _) = word.split_once('=').expect("a number and a word");
                    assert!(zeros.parse::<u8>().is_ok(), "{what}: {word}");
                }
            }
        }
    }

    #[test]
    fn a_tag_is_shortened_until_it_is_known() {
        let found = |text: &str| {
            let tag = Tag::parse(text).expect("the tag is valid");
            best(&tag).map(|(l, t)| (l.regions.split(' ').next().unwrap_or(""), t.base()))
        };
        assert_eq!(found("de-DE-1996"), Some(("DE", "de-DE".into())));
        assert_eq!(found("de-US"), Some(("DE", "de".into())));
        assert_eq!(found("zh-TW"), Some(("TW", "zh-TW".into())));
        assert_eq!(found("zh-Hant"), Some(("TW", "zh-Hant".into())));
        assert_eq!(found("en-Latn-GB"), Some(("US", "en".into())));
        assert_eq!(found("tlh"), None);
    }
}
