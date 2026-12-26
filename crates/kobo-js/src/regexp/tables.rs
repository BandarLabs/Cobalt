//! Names and tables that do not come from a dependency.
//!
//! Derived from the Unicode Character Database, version 17, and the property
//! tables of ECMA-262. Generated once; change it by generating it again.

/// Values of General_Category: long name first, then its other spellings.
pub const CATEGORIES: &str = "\
    Cased_Letter,LC Close_Punctuation,Pe Connector_Punctuation,Pc Control,Cc,cntrl Currency_Symbol,Sc \
    Dash_Punctuation,Pd Decimal_Number,Nd,digit Enclosing_Mark,Me Final_Punctuation,Pf Format,Cf \
    Initial_Punctuation,Pi Letter,L Letter_Number,Nl Line_Separator,Zl Lowercase_Letter,Ll \
    Mark,M,Combining_Mark Math_Symbol,Sm Modifier_Letter,Lm Modifier_Symbol,Sk Nonspacing_Mark,Mn \
    Number,N Open_Punctuation,Ps Other,C Other_Letter,Lo Other_Number,No Other_Punctuation,Po \
    Other_Symbol,So Paragraph_Separator,Zp Private_Use,Co Punctuation,P,punct Separator,Z \
    Space_Separator,Zs Spacing_Mark,Mc Surrogate,Cs Symbol,S Titlecase_Letter,Lt Unassigned,Cn \
    Uppercase_Letter,Lu";

/// Values of Script and Script_Extensions, in the same form.
pub const SCRIPTS: &str = "\
    Adlam,Adlm Ahom Anatolian_Hieroglyphs,Hluw Arabic,Arab Armenian,Armn Avestan,Avst Balinese,Bali \
    Bamum,Bamu Bassa_Vah,Bass Batak,Batk Bengali,Beng Beria_Erfe,Berf Bhaiksuki,Bhks Bopomofo,Bopo \
    Brahmi,Brah Braille,Brai Buginese,Bugi Buhid,Buhd Canadian_Aboriginal,Cans Carian,Cari \
    Caucasian_Albanian,Aghb Chakma,Cakm Cham Cherokee,Cher Chorasmian,Chrs Common,Zyyy Coptic,Copt,Qaac \
    Cuneiform,Xsux Cypriot,Cprt Cypro_Minoan,Cpmn Cyrillic,Cyrl Deseret,Dsrt Devanagari,Deva \
    Dives_Akuru,Diak Dogra,Dogr Duployan,Dupl Egyptian_Hieroglyphs,Egyp Elbasan,Elba Elymaic,Elym \
    Ethiopic,Ethi Garay,Gara Georgian,Geor Glagolitic,Glag Gothic,Goth Grantha,Gran Greek,Grek \
    Gujarati,Gujr Gunjala_Gondi,Gong Gurmukhi,Guru Gurung_Khema,Gukh Han,Hani Hangul,Hang \
    Hanifi_Rohingya,Rohg Hanunoo,Hano Hatran,Hatr Hebrew,Hebr Hiragana,Hira Imperial_Aramaic,Armi \
    Inherited,Zinh,Qaai Inscriptional_Pahlavi,Phli Inscriptional_Parthian,Prti Javanese,Java \
    Kaithi,Kthi Kannada,Knda Katakana,Kana Kawi Kayah_Li,Kali Kharoshthi,Khar Khitan_Small_Script,Kits \
    Khmer,Khmr Khojki,Khoj Khudawadi,Sind Kirat_Rai,Krai Lao,Laoo Latin,Latn Lepcha,Lepc Limbu,Limb \
    Linear_A,Lina Linear_B,Linb Lisu Lycian,Lyci Lydian,Lydi Mahajani,Mahj Makasar,Maka Malayalam,Mlym \
    Mandaic,Mand Manichaean,Mani Marchen,Marc Masaram_Gondi,Gonm Medefaidrin,Medf Meetei_Mayek,Mtei \
    Mende_Kikakui,Mend Meroitic_Cursive,Merc Meroitic_Hieroglyphs,Mero Miao,Plrd Modi Mongolian,Mong \
    Mro,Mroo Multani,Mult Myanmar,Mymr Nabataean,Nbat Nag_Mundari,Nagm Nandinagari,Nand \
    New_Tai_Lue,Talu Newa Nko,Nkoo Nushu,Nshu Nyiakeng_Puachue_Hmong,Hmnp Ogham,Ogam Ol_Chiki,Olck \
    Ol_Onal,Onao Old_Hungarian,Hung Old_Italic,Ital Old_North_Arabian,Narb Old_Permic,Perm \
    Old_Persian,Xpeo Old_Sogdian,Sogo Old_South_Arabian,Sarb Old_Turkic,Orkh Old_Uyghur,Ougr Oriya,Orya \
    Osage,Osge Osmanya,Osma Pahawh_Hmong,Hmng Palmyrene,Palm Pau_Cin_Hau,Pauc Phags_Pa,Phag \
    Phoenician,Phnx Psalter_Pahlavi,Phlp Rejang,Rjng Runic,Runr Samaritan,Samr Saurashtra,Saur \
    Sharada,Shrd Shavian,Shaw Siddham,Sidd Sidetic,Sidt SignWriting,Sgnw Sinhala,Sinh Sogdian,Sogd \
    Sora_Sompeng,Sora Soyombo,Soyo Sundanese,Sund Sunuwar,Sunu Syloti_Nagri,Sylo Syriac,Syrc \
    Tagalog,Tglg Tagbanwa,Tagb Tai_Le,Tale Tai_Tham,Lana Tai_Viet,Tavt Tai_Yo,Tayo Takri,Takr \
    Tamil,Taml Tangsa,Tnsa Tangut,Tang Telugu,Telu Thaana,Thaa Thai Tibetan,Tibt Tifinagh,Tfng \
    Tirhuta,Tirh Todhri,Todr Tolong_Siki,Tols Toto Tulu_Tigalari,Tutg Ugaritic,Ugar Unknown,Zzzz \
    Vai,Vaii Vithkuqi,Vith Wancho,Wcho Warang_Citi,Wara Yezidi,Yezi Yi,Yiii Zanabazar_Square,Zanb";

/// Binary properties the specification admits, in the same form.
pub const BINARY: &str = "\
    ASCII ASCII_Hex_Digit,AHex Alphabetic,Alpha Any Assigned Bidi_Control,Bidi_C Bidi_Mirrored,Bidi_M \
    Case_Ignorable,CI Cased Changes_When_Casefolded,CWCF Changes_When_Casemapped,CWCM \
    Changes_When_Lowercased,CWL Changes_When_NFKC_Casefolded,CWKCF Changes_When_Titlecased,CWT \
    Changes_When_Uppercased,CWU Dash Default_Ignorable_Code_Point,DI Deprecated,Dep Diacritic,Dia Emoji \
    Emoji_Component,EComp Emoji_Modifier,EMod Emoji_Modifier_Base,EBase Emoji_Presentation,EPres \
    Extended_Pictographic,ExtPict Extender,Ext Grapheme_Base,Gr_Base Grapheme_Extend,Gr_Ext \
    Hex_Digit,Hex IDS_Binary_Operator,IDSB IDS_Trinary_Operator,IDST ID_Continue,IDC ID_Start,IDS \
    Ideographic,Ideo Join_Control,Join_C Logical_Order_Exception,LOE Lowercase,Lower Math \
    Noncharacter_Code_Point,NChar Pattern_Syntax,Pat_Syn Pattern_White_Space,Pat_WS \
    Quotation_Mark,QMark Radical Regional_Indicator,RI Sentence_Terminal,STerm Soft_Dotted,SD \
    Terminal_Punctuation,Term Unified_Ideograph,UIdeo Uppercase,Upper Variation_Selector,VS \
    White_Space,space XID_Continue,XIDC XID_Start,XIDS";

/// Properties of strings, for the v flag only.
pub const STRINGS: &str = "\
    Basic_Emoji Emoji_Keycap_Sequence RGI_Emoji_Modifier_Sequence RGI_Emoji_Flag_Sequence \
    RGI_Emoji_Tag_Sequence RGI_Emoji_ZWJ_Sequence RGI_Emoji";

/// Flags of regions: a first letter and every second letter that goes with it.
pub const FLAGS: &str = "\
    ACDEFGILMOQRSTUWXZ BABDEFGHIJLMNOQRSTVWYZ CACDFGHIKLMNOPQRUVWXYZ DEGJKMOZ EACEGHRSTU FIJKMOR \
    GABDEFGHILMNPQRSTUWY HKMNRTU ICDELMNOQRST JEMOP KEGHIMNPRWYZ LABCIKRSTUVY MACDEFGHKLMNOPQRSTUVWXYZ \
    NACEFGILOPRUZ OM PAEFGHKLMNRSTWY QA REOSUW SABCDEGHIJKLMNORSTVXYZ TACDFGHJKLMNORTVWZ UAGMNSYZ \
    VACEGINU WFS XK YET ZAMW";

/// The five skin tones.
pub const TONES: [u32; 5] = [0x1F3FB, 0x1F3FC, 0x1F3FD, 0x1F3FE, 0x1F3FF];

/// Emoji made by joining others. `+` is the joiner and `~` the emoji variation
/// selector. `*` is a skin tone, `#` a second one that must differ from the
/// first. `?` is a tone or nothing, `!` a tone or the variation selector.
pub const JOINED: &str = "\
    ⛓~+💥 ⛹!+♀~ ⛹!+♂~ ❤~+🔥 ❤~+🩹 🍄+🟫 🍋+🟩 🏃?+♀~ 🏃?+♀~+➡~ 🏃?+♂~ \
    🏃?+♂~+➡~ 🏃?+➡~ 🏄?+♀~ 🏄?+♂~ 🏊?+♀~ 🏊?+♂~ 🏋!+♀~ 🏋!+♂~ 🏌!+♀~ \
    🏌!+♂~ 🏳~+⚧~ 🏳~+🌈 🏴+☠~ 🐈+⬛ 🐕+🦺 🐦+⬛ 🐦+🔥 🐻+❄~ 👁~+🗨~ 👨*+❤~+👨* \
    👨*+❤~+💋+👨* 👨*+🐰+👨# 👨*+🤝+👨# 👨*+🫯+👨# 👨?+⚕~ 👨?+⚖~ 👨?+✈~ 👨?+🌾 \
    👨?+🍳 👨?+🍼 👨?+🎓 👨?+🎤 👨?+🎨 👨?+🏫 👨?+🏭 👨?+💻 👨?+💼 👨?+🔧 👨?+🔬 👨?+🚀 \
    👨?+🚒 👨?+🦯 👨?+🦯+➡~ 👨?+🦰 👨?+🦱 👨?+🦲 👨?+🦳 👨?+🦼 👨?+🦼+➡~ 👨?+🦽 \
    👨?+🦽+➡~ 👨+❤~+👨 👨+❤~+💋+👨 👨+👦 👨+👦+👦 👨+👧 👨+👧+👦 👨+👧+👧 👨+👨+👦 \
    👨+👨+👦+👦 👨+👨+👧 👨+👨+👧+👦 👨+👨+👧+👧 👨+👩+👦 👨+👩+👦+👦 👨+👩+👧 👨+👩+👧+👦 \
    👨+👩+👧+👧 👩*+❤~+👨* 👩*+❤~+👩* 👩*+❤~+💋+👨* 👩*+❤~+💋+👩* 👩*+🐰+👩# \
    👩*+🤝+👨# 👩*+🤝+👩# 👩*+🫯+👩# 👩?+⚕~ 👩?+⚖~ 👩?+✈~ 👩?+🌾 👩?+🍳 👩?+🍼 \
    👩?+🎓 👩?+🎤 👩?+🎨 👩?+🏫 👩?+🏭 👩?+💻 👩?+💼 👩?+🔧 👩?+🔬 👩?+🚀 👩?+🚒 👩?+🦯 \
    👩?+🦯+➡~ 👩?+🦰 👩?+🦱 👩?+🦲 👩?+🦳 👩?+🦼 👩?+🦼+➡~ 👩?+🦽 👩?+🦽+➡~ \
    👩+❤~+👨 👩+❤~+👩 👩+❤~+💋+👨 👩+❤~+💋+👩 👩+👦 👩+👦+👦 👩+👧 👩+👧+👦 👩+👧+👧 \
    👩+👩+👦 👩+👩+👦+👦 👩+👩+👧 👩+👩+👧+👦 👩+👩+👧+👧 👮?+♀~ 👮?+♂~ 👯?+♀~ 👯?+♂~ \
    👰?+♀~ 👰?+♂~ 👱?+♀~ 👱?+♂~ 👳?+♀~ 👳?+♂~ 👷?+♀~ 👷?+♂~ 💁?+♀~ 💁?+♂~ \
    💂?+♀~ 💂?+♂~ 💆?+♀~ 💆?+♂~ 💇?+♀~ 💇?+♂~ 🕵!+♀~ 🕵!+♂~ 😮+💨 😵+💫 \
    😶+🌫~ 🙂+↔~ 🙂+↕~ 🙅?+♀~ 🙅?+♂~ 🙆?+♀~ 🙆?+♂~ 🙇?+♀~ 🙇?+♂~ 🙋?+♀~ \
    🙋?+♂~ 🙍?+♀~ 🙍?+♂~ 🙎?+♀~ 🙎?+♂~ 🚣?+♀~ 🚣?+♂~ 🚴?+♀~ 🚴?+♂~ 🚵?+♀~ \
    🚵?+♂~ 🚶?+♀~ 🚶?+♀~+➡~ 🚶?+♂~ 🚶?+♂~+➡~ 🚶?+➡~ 🤦?+♀~ 🤦?+♂~ 🤵?+♀~ \
    🤵?+♂~ 🤷?+♀~ 🤷?+♂~ 🤸?+♀~ 🤸?+♂~ 🤹?+♀~ 🤹?+♂~ 🤼?+♀~ 🤼?+♂~ 🤽?+♀~ \
    🤽?+♂~ 🤾?+♀~ 🤾?+♂~ 🦸?+♀~ 🦸?+♂~ 🦹?+♀~ 🦹?+♂~ 🧍?+♀~ 🧍?+♂~ 🧎?+♀~ \
    🧎?+♀~+➡~ 🧎?+♂~ 🧎?+♂~+➡~ 🧎?+➡~ 🧏?+♀~ 🧏?+♂~ 🧑*+❤~+💋+🧑# \
    🧑*+❤~+🧑# 🧑*+🐰+🧑# 🧑*+🤝+🧑* 🧑*+🫯+🧑# 🧑?+⚕~ 🧑?+⚖~ 🧑?+✈~ 🧑?+🌾 \
    🧑?+🍳 🧑?+🍼 🧑?+🎄 🧑?+🎓 🧑?+🎤 🧑?+🎨 🧑?+🏫 🧑?+🏭 🧑?+💻 🧑?+💼 🧑?+🔧 🧑?+🔬 \
    🧑?+🚀 🧑?+🚒 🧑?+🦯 🧑?+🦯+➡~ 🧑?+🦰 🧑?+🦱 🧑?+🦲 🧑?+🦳 🧑?+🦼 🧑?+🦼+➡~ \
    🧑?+🦽 🧑?+🦽+➡~ 🧑?+🩰 🧑+🤝+🧑 🧑+🧑+🧒 🧑+🧑+🧒+🧒 🧑+🧒 🧑+🧒+🧒 🧔?+♀~ 🧔?+♂~ \
    🧖?+♀~ 🧖?+♂~ 🧗?+♀~ 🧗?+♂~ 🧘?+♀~ 🧘?+♂~ 🧙?+♀~ 🧙?+♂~ 🧚?+♀~ 🧚?+♂~ \
    🧛?+♀~ 🧛?+♂~ 🧜?+♀~ 🧜?+♂~ 🧝?+♀~ 🧝?+♂~ 🧞+♀~ 🧞+♂~ 🧟+♀~ 🧟+♂~ \
    🫱*+🫲#";

/// What Unicode 17 changed since version 16. Each line names the properties
/// it applies to (`g` category, `s` script, `x` script extensions, `b` binary;
/// a semicolon between kinds) and lists the code points that joined or left, as hexadecimal distances:
/// from the end of the previous range, and after `+` the length less one.
pub const NEWER: &str = "\
b,Alphabetic:88f 3cd 80 9af2+1 3 2 1d 614f+19 56c+2 33+1 c65+7 249+2b 50c5+18 3+18 11f+4 1802+7 \
    50a+15 62+72 58ce+1e 2+15 9+1 d03b+5 1763+b 5503+10c9\n\
b,Case_Ignorable:1acf+e 3+b 8d06 66d4 35+1 c65 2+2 2 273 5219+1 76f0 3 8+1 6 a\n\
b,Cased:295 a539+1 3 2 1d c6af+18 3+18\n\
b,Changes_When_Casefolded,Changes_When_Lowercased,Uppercase;g,Uppercase_Letter:a7ce 4 2 c6cc+18\n\
b,Changes_When_Casemapped:a7ce+1 3+3 c6cb+18 3+18\n\
b,Changes_When_Titlecased,Changes_When_Uppercased:a7cf 4 2 c6e6+18\n\
b,Diacritic:5a2 23 2 1508+e 3+b 2b0+23 8a33 6709 edf\n\
b,Emoji,Emoji_Presentation:1f6d8 3b2 4 3a 5 1d 5\n\
b,Extended_Pictographic:2388 27d 2+6 2+1 2 4+1 2+3 2+1 2 3+1 2+2 2+2 3+7 4+4 2 2+4 d+a 3+1 2 3 \
    2+11 2+1 3+5 b+1 7 2 3+2 3+4 2+1 3+3 3+a 3+4 3+1 2+4 3 2 3+13 3+4 7 5+1 2+3 2+1 a 2+1 54+2 \
    1c899+3 2+26 5+63 d+e 3+e 2+d 3+24 18+2 20 3d+3 3e b3+5 bd+1 71+1 3 4+1 54+1 4 108 48+2 7 19+6 \
    3+1 9+b 2+1 5+1 2+3 3+c 3+1 2+7 3+8 2+4 4+b 4+7 4+1 2 2+3 2+5 2+2 2+5 cd+4 9+1 12+2 2 7+1 82+b \
    56+4 d7+b 5+1 f+8 128+57 9+d\n\
b,Extender:11dd9 5219+1\n\
g,Currency_Symbol:20c1\n\
g,Decimal_Number:11de0+9\n\
g,Letter_Number:16ff4+2\n\
g,Lowercase_Letter:295 a53a c6ec+18\n\
g,Math_Symbol;b,Math:1cef0 29e0+8\n\
g,Modifier_Letter:a7f1 66d4 f14 5219+1 770c\n\
g,Nonspacing_Mark;b,Grapheme_Extend:1acf+e 3+b f40f+1 c65 2+2 2 cb7d 3 8+1 6\n\
g,Other_Letter:295 5fa 3cd 80 fc64+19 56d+1 ee9+28 2+1 6a1d+7 50a+15 62+72 58ce+1e 2+2 2+1 2+6 \
    3+4 a d03c+5 1763+b 5503+10c9\n\
g,Other_Punctuation:10ed0\n\
g,Other_Symbol:2b96 d02d+f 1be+1 37+6 1103+7 be22+2 1be+16 10+f 27e9 9f+3 2da+3 33 4 3a 5 1d 5 \
    10b\n\
g,Spacing_Mark:11b61 4 2\n\
g,Unassigned:88f 3cd 80 df3+e 3+b 5d6 ad5 7c38+1 3 2 1d 53d2+f 1be+1 37+6 b72+19 56c+2 9+8 22+1 \
    c65+7 249+2b 5+9 50b7+18 3+18 11f+4 1802+7 50a+15 62+72 3f08+2 1be+16 10+10 17d0+1e 2+15 9+1 \
    fd9 9f+3 156+8 17c+3 33 4 3a 5 1d 5 10b bb40+5 1763+b 5503+10c9\n\
b,Grapheme_Base:88f 3cd 80 13e5 ad5 7c38+1 3 2 1d 53d2+f 1be+1 37+6 b72+19 56c+2 9+8 c89 4 2 \
    249+2b 5+9 50b7+18 3+18 11f+4 1802+7 50a+15 62+72 3f08+2 1be+16 10+10 17d0+1e 2+2 2+1 2+6 3+4 \
    a+1 fd9 9f+3 156+8 17c+3 33 4 3a 5 1d 5 10b bb40+5 1763+b 5503+10c9\n\
b,ID_Continue,XID_Continue:88f 3cd 80 df3+e 3+b 8ce3+1 3 2 1d 614f+19 56c+2 33+1 c65+7 249+2b \
    5+9 50b7+18 3+18 11f+4 1802+7 50a+15 62+72 58ce+1e 2+15 9+1 d03b+5 1763+b 5503+10c9\n\
b,ID_Start,XID_Start:88f 3cd 80 9af2+1 3 2 1d 614f+19 56c+2 ee9+2b 50c5+18 3+18 11f+4 1802+7 \
    50a+15 62+72 58ce+1e 2+2 2+1 2+6 3+4 a+1 d03b+5 1763+b 5503+10c9\n\
b,Ideographic:16ff2+4 1802+7 50a+15 62+72 12948+5 1763+b 5503+10c9\n\
b,Lowercase:295 a53a 22 c6ca+18\n\
s,Arabic;x,Arabic:88f f334+f 1be+1 37+6 10f7+2 9+8 22+1\n\
s,Beria_Erfe;x,Beria_Erfe:16ea0+18 3+18\n\
s,Common;x,Common:20c1 ad5 1a164+2 1be+16 10+10 27e8 9f+3 156+8 17c+3 33 4 3a 5 1d 5 10b\n\
s,Han;x,Han:16ff2+4 14744+5 1763+b 5503+10c9\n\
s,Inherited:1acf+e 3+b\n\
s,Kannada;x,Kannada:cdc\n\
s,Latin:a7ce+1 3 2 1d\n\
s,Sharada:11b60+7\n\
s,Sidetic;x,Sidetic:10940+19\n\
s,Tai_Yo;x,Tai_Yo:1e6c0+1e 2+15 9+1\n\
s,Tangut;x,Tangut:187f8+7 50a+15 62+72\n\
s,Telugu:c5c\n\
s,Tolong_Siki;x,Tolong_Siki:11db0+2b 5+9\n\
x,Inherited:320 17af+e 3+b\n\
x,Latin:320 a4ae+1 3 2 1d\n\
x,Nandinagari:951\n\
x,Newa:951+1 1383 2+1 a 7 2 2\n\
x,Sharada:1cea 3 fe73+7\n\
x,Syriac:320 11\n\
x,Telugu:c5c 1079+1 2\n\
x,Tifinagh:306 2 1b\n\
x,Tirhuta:1cd5 d\n\
b,Unified_Ideograph:2b73a+5 1763+b 5503+10c9\n\
b,Changes_When_NFKC_Casefolded:a0 8 2 5 3+2 4+2 2+2 75 d 86 3 3 27 bd+8 20+5 3+4 5c+1 2+1 30 6 \
    4 6+1 2 4b+2 1e 283+3 2e0+7 7d+1 2 54 3 23+2 3 fe+1 2d6 80 29+1 2f 37 a 5 5 5 d a 2+4 8 12 a 5 \
    5 5 d 143 c30+2 2+a 2+11 2+1b e 23+24 1b2 2 2 2 2 2 2 40+4 c+2 4 a+2 4 a+2 e+1 2+a 7 6 d+2 9 \
    4+1 2+1 5 2 9+2 e 8 11+1 3+1a 2+c c 58+3 2+2 2+a 2+1 3+4 3+2 2 4 4+1 2+2 2+6 2+5 5+4 7+f 11+f a \
    a3+1 2+1 f9+1 136+55 1b+1a 522 68+2 66 1a0+1 f2 130 54 d+d5 2b 36 2+2 61+1 3 60 32+32 2+29 4+d \
    61+1e 2+27 9+2e 2+17f 729d+1 d3 81+3 4+1 363+3 a 4d97+10d 3 2 3+9 2 2 3+1 4+43 3+69 44 2+17 2+4 \
    2 2+1 2+1 2+6b 22+16a 13+3f 3+35 29+c 14+9 17+14 3+b 2+12 2+3 5+2 2 2+86 5+1f 1b+64 2+1d 4+5 \
    3+5 3+5 3+2 4+6 2+6 793+4 2+29 2+8 c51c+23 465+6 57+5 240+54 2+46 2+1 3 3+1 3+3 2+b 2 2+6 2+40 \
    2+3 3+7 2+6 2+1b 2+3 2+4 2 4+6 2+153 3+123 3+31 831+3d d93+3 2+1a 2+1 2 3 2+9 2+3 2 2 7 5 2 2 \
    2+2 2+1 2 3 2 2 2 2 2+1 2 3+3 2+6 2+3 2+3 2 2+9 2+10 6+2 2+4 2+10 245+a 6+1e 2+1f 1b+2 24 70+2 \
    e+2b 5+8 8+1 99f+9 fc07+21d";

/// Letters Unicode 17 added in both cases: the first uppercase one, the first
/// lowercase one, and how many pairs follow each other.
pub const NEWER_CASE: &[(u32, u32, u32)] = &[
    (0xA7CE, 0xA7CF, 1),
    (0xA7D2, 0xA7D3, 1),
    (0xA7D4, 0xA7D5, 1),
    (0x16EA0, 0x16EBB, 25),
];
