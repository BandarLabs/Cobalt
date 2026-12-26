//! What is known about languages, scripts and regions by their codes.

/// Each language with the script and region it is most used in.
pub const LANGUAGES: &str = "\
    aa Latn-ET|aae Latn-IT|ab Cyrl-GE|ae Avst-IR|af Latn-ZA|ak Latn-GH|am Ethi-ET|an Latn-ES|ar Arab-EG|\
    arz Arab-EG|as Beng-IN|ast Latn-ES|av Cyrl-RU|ay Latn-BO|az Latn-AZ|ba Cyrl-RU|be Cyrl-BY|\
    bg Cyrl-BG|bi Latn-VU|bm Latn-ML|bn Beng-BD|bo Tibt-CN|br Latn-FR|bs Latn-BA|ca Latn-ES|\
    ce Cyrl-RU|ceb Latn-PH|ch Latn-GU|chr Cher-US|ckb Arab-IQ|co Latn-FR|cr Cans-CA|cs Latn-CZ|\
    csb Latn-PL|cu Cyrl-RU|cv Cyrl-RU|cy Latn-GB|da Latn-DK|de Latn-DE|dsb Latn-DE|dv Thaa-MV|\
    dz Tibt-BT|ee Latn-GH|el Grek-GR|en Latn-US|eo Latn-001|es Latn-ES|et Latn-EE|eu Latn-ES|\
    fa Arab-IR|ff Latn-SN|fi Latn-FI|fil Latn-PH|fj Latn-FJ|fo Latn-FO|fr Latn-FR|frr Latn-DE|\
    fur Latn-IT|fy Latn-NL|ga Latn-IE|gd Latn-GB|gl Latn-ES|gn Latn-PY|gsw Latn-CH|gu Gujr-IN|\
    gv Latn-IM|ha Latn-NG|hak Hans-CN|haw Latn-US|he Hebr-IL|hi Deva-IN|ho Latn-PG|hr Latn-HR|\
    hsb Latn-DE|hsn Hans-CN|ht Latn-HT|hu Latn-HU|hy Armn-AM|hyw Armn-AM|ia Latn-001|id Latn-ID|\
    ie Latn-EE|ig Latn-NG|ii Yiii-CN|ik Latn-US|io Latn-001|is Latn-IS|it Latn-IT|iu Cans-CA|\
    ja Jpan-JP|jbo Latn-001|jv Latn-ID|ka Geor-GE|kab Latn-DZ|kg Latn-CD|ki Latn-KE|kj Latn-NA|\
    kk Cyrl-KZ|kl Latn-GL|km Khmr-KH|kn Knda-IN|ko Kore-KR|kok Deva-IN|kr Latn-NG|ks Arab-IN|\
    ku Latn-TR|kv Cyrl-RU|kw Latn-GB|ky Cyrl-KG|la Latn-VA|lb Latn-LU|lg Latn-UG|li Latn-NL|\
    ln Latn-CD|lo Laoo-LA|lt Latn-LT|lu Latn-CD|lv Latn-LV|mg Latn-MG|mh Latn-MH|mi Latn-NZ|\
    mk Cyrl-MK|ml Mlym-IN|mn Cyrl-MN|mr Deva-IN|ms Latn-MY|mt Latn-MT|my Mymr-MM|na Latn-NR|\
    nan Hans-CN|nb Latn-NO|nd Latn-ZW|nds Latn-DE|ne Deva-NP|ng Latn-NA|nl Latn-NL|nn Latn-NO|\
    no Latn-NO|nr Latn-ZA|nv Latn-US|ny Latn-MW|oc Latn-FR|oj Cans-CA|om Latn-ET|or Orya-IN|\
    os Cyrl-GE|pa Guru-IN|pap Latn-CW|pcm Latn-NG|pi Sinh-IN|pl Latn-PL|ps Arab-AF|pt Latn-BR|qu Latn-PE|\
    rm Latn-CH|rn Latn-BI|ro Latn-RO|ru Cyrl-RU|rw Latn-RW|sa Deva-IN|sah Cyrl-RU|sc Latn-IT|\
    scn Latn-IT|sco Latn-GB|sd Arab-PK|se Latn-NO|sg Latn-CF|si Sinh-LK|sk Latn-SK|sl Latn-SI|\
    sm Latn-WS|sn Latn-ZW|so Latn-SO|sq Latn-AL|sr Cyrl-RS|ss Latn-ZA|st Latn-ZA|su Latn-ID|\
    sv Latn-SE|sw Latn-TZ|szl Latn-PL|ta Taml-IN|te Telu-IN|tg Cyrl-TJ|th Thai-TH|ti Ethi-ET|\
    tk Latn-TM|tlh Latn-001|tn Latn-ZA|to Latn-TO|tok Latn-001|tr Latn-TR|ts Latn-ZA|tt Cyrl-RU|\
    tw Latn-GH|ty Latn-PF|ug Arab-CN|uk Cyrl-UA|ur Arab-PK|uz Latn-UZ|ve Latn-ZA|vi Latn-VN|\
    vo Latn-001|wa Latn-BE|wo Latn-SN|wuu Hans-CN|xh Latn-ZA|yi Hebr-UA|yo Latn-NG|yue Hant-HK|\
    za Latn-CN|zgh Tfng-MA|zh Hans-CN|zu Latn-ZA";

/// Where the script and region depend on each other: language, script, region
/// and what they stand for. An empty one fits all. The first that fits wins.
pub const LIKELY_SCRIPTS: &str = "\
    zh,Hant,,zh-Hant-TW|zh,Bopo,,zh-Bopo-TW|zh,,TW,zh-Hant-TW|zh,,HK,zh-Hant-HK|\
    zh,,MO,zh-Hant-MO|zh,,AU,zh-Hant-AU|zh,,GB,zh-Hant-GB|zh,,US,zh-Hant-US|zh,,TH,zh-Hant-TH|\
    yue,Hans,,yue-Hans-CN|yue,,CN,yue-Hans-CN|en,Shaw,,en-Shaw-GB|sr,,ME,sr-Latn-ME|\
    sr,,RO,sr-Latn-RO|sr,,RU,sr-Latn-RU|sr,,TR,sr-Latn-TR|pa,Arab,,pa-Arab-PK|pa,,PK,pa-Arab-PK|\
    uz,Arab,,uz-Arab-AF|uz,,AF,uz-Arab-AF|az,Arab,,az-Arab-IR|az,,IR,az-Arab-IR|\
    az,,RU,az-Cyrl-RU|ku,Arab,,ku-Arab-IQ|ku,,IQ,ku-Arab-IQ|mn,Mong,,mn-Mong-CN|\
    mn,,CN,mn-Mong-CN|kk,Arab,,kk-Arab-CN|kk,,CN,kk-Arab-CN|ky,,CN,ky-Arab-CN|ky,,TR,ky-Latn-TR|\
    tg,,PK,tg-Arab-PK|ug,,KZ,ug-Cyrl-KZ|ha,,SD,ha-Arab-SD|ha,,CM,ha-Arab-CM";

/// The language of a tag that only gives a region.
pub const LIKELY_REGIONS: &str = "\
    001 en|150 en|419 es|AD ca|AE ar|AF fa|AL sq|AM hy|AR es|AT de|AU en|AZ az|BA bs|BD bn|\
    BE nl|BG bg|BH ar|BO es|BR pt|BY be|CA en|CH de|CL es|CN zh|CO es|CR es|CU es|CY el|CW pap|CZ cs|\
    DE de|DK da|DO es|DZ ar|EC es|EE et|EG ar|ES es|ET am|FI fi|FR fr|GB en|GE ka|GR el|GT es|\
    HK zh|HR hr|HU hu|ID id|IE en|IL he|IN hi|IQ ar|IR fa|IS is|IT it|JO ar|JP ja|KE sw|KH km|\
    KR ko|KW ar|KZ ru|LA lo|LB ar|LK si|LT lt|LU fr|LV lv|LY ar|MA ar|MD ro|ME sr|MK mk|MM my|\
    MN mn|MO zh|MT mt|MX es|MY ms|NI es|NL nl|NO nb|NP ne|NZ en|OM ar|PA es|PE es|PH fil|PK ur|\
    PL pl|PR es|PT pt|PY gn|QA ar|RO ro|RS sr|RU ru|SA ar|SE sv|SG en|SI sl|SK sk|SV es|SY ar|\
    TH th|TN ar|TR tr|TW zh|TZ sw|UA uk|US en|UY es|UZ uz|VE es|VN vi|YE ar|ZA en";

/// The language of a tag that gives a script and a region where that script is
/// not the usual one.
pub const LIKELY_BOTH: &str = "\
    Arab-CN ug|Arab-GB ur|Arab-IN ur|Cyrl-AL mk|Cyrl-BA sr|Cyrl-GR mk|Cyrl-MD uk|Cyrl-RO bg|\
    Cyrl-SK uk|Cyrl-XK sr";

/// The language of a tag that only gives a script.
pub const SCRIPT_LANGUAGES: &str = "\
    Arab ar|Armn hy|Beng bn|Cher chr|Cyrl ru|Deva hi|Ethi am|Geor ka|Grek el|Gujr gu|Guru pa|\
    Hans zh|Hant zh|Hebr he|Jpan ja|Khmr km|Knda kn|Kore ko|Laoo lo|Mlym ml|Mymr my|Orya or|\
    Sinh si|Taml ta|Telu te|Thaa dv|Thai th|Tibt bo";

/// Codes that are written differently now: the long ones of languages with a
/// short code, and those given up.
pub const LANGUAGE_ALIASES: &str = "\
    aam aas|aar aa|abk ab|adp dz|afr af|aju jrb|aka ak|alb sq|als sq|amh am|ara ar|arb ar|\
    arg an|arm hy|asm as|aue ktz|ava av|ave ae|aym ay|ayr ay|aze az|azj az|bak ba|bam bm|baq eu|\
    bcc bal|bel be|ben bn|bh bho|bih bho|bis bi|bod bo|bos bs|bre br|bul bg|bur my|cat ca|\
    ces cs|cha ch|che ce|chi zh|chu cu|chv cv|cld syr|cmn zh|cnr sr-ME|cor kw|cos co|cre cr|\
    cwd cr|cym cy|cze cs|dan da|deu de|div dv|drh mn|drw fa-AF|dut nl|dzo dz|ekk et|ell el|\
    emk man|eng en|epo eo|esk ik|est et|eus eu|ewe ee|fao fo|fas fa|fat ak|fij fj|fin fi|fra fr|\
    fre fr|fry fy|fuc ff|ful ff|gaz om|geo ka|ger de|gla gd|gle ga|glg gl|glv gv|gno gon|gre el|\
    grn gn|gug gn|guj gu|hat ht|hau ha|hbs sr-Latn|heb he|her hz|hin hi|hmo ho|hrv hr|hun hu|\
    hye hy|ibo ig|ice is|ido io|iii ii|ike iu|iku iu|ile ie|in id|ina ia|ind id|ipk ik|isl is|\
    ita it|iw he|jav jv|ji yi|jpn ja|jw jv|kal kl|kan kn|kas ks|kat ka|kau kr|kaz kk|khk mn|\
    khm km|kik ki|kin rw|kir ky|kmr ku|knc kr|knn kok|kom kv|kon kg|kor ko|kpv kv|kua kj|kur ku|\
    lao lo|lat la|lav lv|lim li|lin ln|lit lt|ltz lb|lub lu|lug lg|lvs lv|mac mk|mah mh|mal ml|\
    mao mi|mar mr|may ms|mkd mk|mlg mg|mlt mt|mo ro|mol ro|mon mn|mri mi|msa ms|mup raj|mya my|\
    nau na|nav nv|nbl nr|nde nd|ndo ng|nep ne|nld nl|nno nn|nob nb|nor no|npi ne|nya ny|oci oc|\
    ojg oj|oji oj|ori or|orm om|ory or|oss os|pan pa|pbu ps|per fa|pes fa|pli pi|plt mg|pol pl|\
    por pt|prs fa-AF|pus ps|que qu|quz qu|rmy rom|roh rm|ron ro|rum ro|run rn|rus ru|sag sg|\
    san sa|scc sr|scr hr|sh sr-Latn|sin si|slk sk|slo sk|slv sl|sme se|smo sm|sna sn|snd sd|\
    som so|sot st|spa es|spy kln|sqi sq|src sc|srd sc|srp sr|ssw ss|sun su|swa sw|swc sw-CD|\
    swe sv|swh sw|tah ty|tam ta|tat tt|tel te|tgk tg|tgl fil|tha th|tib bo|tir ti|tl fil|ton to|\
    tsn tn|tso ts|tuk tk|tur tr|twi ak|uig ug|ukr uk|urd ur|uzb uz|uzn uz|ven ve|vie vi|vol vo|\
    wel cy|wln wa|wol wo|xho xh|xpe kpe|xsl den|ydd yi|yid yi|yor yo|zha za|zho zh|zsm ms|zul zu";

/// Regions that are gone, and what became of them: the usual answer first.
pub const REGION_ALIASES: &str = "\
    004 AF|008 AL|010 AQ|012 DZ|016 AS|020 AD|024 AO|028 AG|031 AZ|032 AR|036 AU|040 AT|044 BS|\
    048 BH|050 BD|051 AM|052 BB|056 BE|060 BM|064 BT|068 BO|070 BA|072 BW|074 BV|076 BR|084 BZ|\
    086 IO|090 SB|092 VG|096 BN|100 BG|104 MM|108 BI|112 BY|116 KH|120 CM|124 CA|132 CV|136 KY|\
    140 CF|144 LK|148 TD|152 CL|156 CN|158 TW|162 CX|166 CC|170 CO|\
    172 RU/AM/AZ/BY/GE/KG/KZ/MD/TJ/TM/UA/UZ|174 KM|175 YT|178 CG|180 CD|184 CK|188 CR|191 HR|\
    192 CU|196 CY|203 CZ|204 BJ|208 DK|212 DM|214 DO|218 EC|222 SV|226 GQ|231 ET|232 ER|233 EE|\
    234 FO|238 FK|239 GS|242 FJ|246 FI|248 AX|250 FR|254 GF|258 PF|260 TF|262 DJ|266 GA|268 GE|\
    270 GM|275 PS|276 DE|278 DE|280 DE|288 GH|292 GI|296 KI|300 GR|304 GL|308 GD|312 GP|316 GU|\
    320 GT|324 GN|328 GY|332 HT|334 HM|336 VA|340 HN|344 HK|348 HU|352 IS|356 IN|360 ID|364 IR|\
    368 IQ|372 IE|376 IL|380 IT|384 CI|388 JM|392 JP|398 KZ|400 JO|404 KE|408 KP|410 KR|414 KW|\
    417 KG|418 LA|422 LB|426 LS|428 LV|430 LR|434 LY|438 LI|440 LT|442 LU|446 MO|450 MG|454 MW|\
    458 MY|462 MV|466 ML|470 MT|474 MQ|478 MR|480 MU|484 MX|492 MC|496 MN|498 MD|499 ME|500 MS|\
    504 MA|508 MZ|512 OM|516 NA|520 NR|524 NP|528 NL|531 CW|533 AW|534 SX|535 BQ|540 NC|548 VU|\
    554 NZ|558 NI|562 NE|566 NG|570 NU|574 NF|578 NO|580 MP|581 UM|583 FM|584 MH|585 PW|586 PK|\
    591 PA|598 PG|600 PY|604 PE|608 PH|612 PN|616 PL|620 PT|624 GW|626 TL|630 PR|634 QA|638 RE|\
    642 RO|643 RU|646 RW|652 BL|654 SH|659 KN|660 AI|662 LC|663 MF|666 PM|670 VC|674 SM|678 ST|\
    682 SA|686 SN|688 RS|690 SC|694 SL|702 SG|703 SK|704 VN|705 SI|706 SO|710 ZA|716 ZW|724 ES|\
    728 SS|729 SD|732 EH|740 SR|744 SJ|748 SZ|752 SE|756 CH|760 SY|762 TJ|764 TH|768 TG|772 TK|\
    776 TO|780 TT|784 AE|788 TN|792 TR|795 TM|796 TC|798 TV|800 UG|804 UA|807 MK|\
    810 RU/AM/AZ/BY/EE/GE/KZ/KG/LV/LT/MD/TJ/TM/UA/UZ|818 EG|826 GB|831 GG|832 JE|833 IM|834 TZ|\
    840 US|850 VI|854 BF|858 UY|860 UZ|862 VE|876 WF|882 WS|887 YE|894 ZM|AN CW/SX/BQ|BU MM|\
    CS RS/ME|CT KI|DD DE|DY BJ|FQ AQ/TF|FX FR|HV BF|JT UM|MI UM|NH VU|NQ AQ|NT SA/IQ|\
    PC FM/MH/MP/PW|PU UM|PZ PA|QU EU|RH ZW|SU RU/AM/AZ/BY/EE/GE/KZ/KG/LV/LT/MD/TJ/TM/UA/UZ|TP TL|\
    UK GB|VD VN|WK UM|YD YE|YU RS/ME|ZR CD";
