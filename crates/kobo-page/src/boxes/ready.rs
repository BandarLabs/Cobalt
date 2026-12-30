//! Ways of counting of many scripts and languages, as they are commonly
//! written down for style sheets. They are only read when a page names one.

use super::numerals::System::{self, Alphabetic, Cyclic, Fixed, Numeric, Symbolic};

/// How one puts its signs together, the signs, and what stands before and
/// after a mark. Signs of more than one letter have spaces between them all.
pub type Ready = (System, &'static str, &'static str, &'static str);
/// By name, in the order of the alphabet.
const ALL: &[(&str, Ready)] = &[
    ("adlam", (Numeric, "𞥐𞥑𞥒𞥓𞥔𞥕𞥖𞥗𞥘𞥙", "", ". ")),
    ("afar", (Alphabetic, "ሀለሐመረሰበተነአከወዐየደዸገጸፈ", "", "፦")),
    ("agaw", (Alphabetic, "ሀለሐመረሰሸቀቐበቨተቸነኘጀገጘጠጨጰጸፈፐ", "", "፦")),
    ("arabic-abjad", (Fixed(1), "ا ب ج د ه\u{200d} و ز ح ط ي ك ل م ن س ع ف ص ق ر ش ت ث خ ذ ض ظ غ", "", ". ")),
    ("ari", (Alphabetic, "ሀለመረሰሸበቨተቸነጀገጨፀፐ", "", "፦")),
    ("balinese", (Numeric, "᭐᭑᭒᭓᭔᭕᭖᭗᭘᭙", "", ". ")),
    ("bamum", (Numeric, "ꛯꛦꛧꛨꛩꛪꛫꛬꛭꛮ", "", ". ")),
    ("bangla", (Alphabetic, "ক খ গ ঘ ঙ চ ছ জ ঝ ঞ ট ঠ ড ড\u{9bc} ঢ ঢ\u{9bc} ণ ত ৎ থ দ ধ ন প ফ ব ভ ম য য\u{9bc} র ল শ ষ স হ", "", ") ")),
    ("binary", (Numeric, "01", "", ". ")),
    ("blin", (Alphabetic, "ሀለሐመሰሸረቀቐበተነጀገጘጠጨፈቸኘጸጰፐ", "", "፦")),
    ("bodo", (Alphabetic, "कखगघङचछजझञटठडढणतथदधनपफबभमयरलवशषसह", "", ") ")),
    ("circled-decimal", (Fixed(0), "⓪①②③④⑤⑥⑦⑧⑨⑩⑪⑫⑬⑭⑮⑯⑰⑱⑲⑳㉑㉒㉓㉔㉕㉖㉗㉘㉙㉚㉛㉜㉝㉞㉟㊱㊲㊳㊴㊵㊶㊷㊸㊹㊺㊻㊼㊽㊾㊿", "", " ")),
    ("circled-ideograph", (Fixed(1), "㊀㊁㊂㊃㊄㊅㊆㊇㊈㊉", "", " ")),
    ("circled-katakana", (Fixed(1), "㋐㋑㋒㋓㋔㋕㋖㋗㋘㋙㋚㋛㋜㋝㋞㋟㋠㋡㋢㋣㋤㋥㋦㋧㋨㋩㋪㋫㋬㋭㋮㋯㋰㋱㋲㋳㋴㋵㋶㋷㋸㋹㋺㋻㋼㋽㋾", "", " ")),
    ("circled-korean-consonant", (Fixed(1), "㉠㉡㉢㉣㉤㉥㉦㉧㉨㉩㉪㉫㉬㉭", "", " ")),
    ("circled-korean-syllable", (Fixed(1), "㉮㉯㉰㉱㉲㉳㉴㉵㉶㉷㉸㉹㉺㉻", "", " ")),
    ("circled-lower-latin", (Fixed(1), "ⓐⓑⓒⓓⓔⓕⓖⓗⓘⓙⓚⓛⓜⓝⓞⓟⓠⓡⓢⓣⓤⓥⓦⓧⓨⓩ", "", " ")),
    ("circled-upper-latin", (Fixed(1), "ⒶⒷⒸⒹⒺⒻⒼⒽⒾⒿⓀⓁⓂⓃⓄⓅⓆⓇⓈⓉⓊⓋⓌⓍⓎⓏ", "", " ")),
    ("cjk-stem-branch", (Cyclic, "甲子 乙丑 丙寅 丁卯 戊辰 己巳 庚午 辛未 壬申 癸酉 甲戌 乙亥 丙子 丁丑 戊寅 己卯 庚辰 辛巳 壬午 癸未 甲申 乙酉 丙戌 丁亥 戊子 己丑 庚寅 辛卯 壬辰 癸巳 甲午 乙未 丙申 丁酉 戊戌 己亥 庚子 辛丑 壬寅 癸卯 甲辰 乙巳 丙午 丁未 戊申 己酉 庚戌 辛亥 壬子 癸丑 甲寅 乙卯 丙辰 丁巳 戊午 己未 庚申 辛酉 壬戌 癸亥", "", "、")),
    ("dizi", (Alphabetic, "ሀለመረሰሸቀበተቸነኘጀገጠጨጸፀፈ", "", "፦")),
    ("dogri", (Alphabetic, "कखगघङचछजझञटठडढणतथदधनपफबभमयरलवशषसह", "", ") ")),
    ("dotted-decimal", (Fixed(1), "⒈⒉⒊⒋⒌⒍⒎⒏⒐⒑⒒⒓⒔⒕⒖⒗⒘⒙⒚⒛", "", " ")),
    ("double-circled-decimal", (Fixed(1), "⓵⓶⓷⓸⓹⓺⓻⓼⓽⓾", "", " ")),
    ("filled-circled-decimal", (Fixed(1), "❶❷❸❹❺❻❼❽❾❿⓫⓬⓭⓮⓯⓰⓱⓲⓳⓴", "", " ")),
    ("fullwidth-decimal", (Numeric, "０１２３４５６７８９", "", "．")),
    ("fullwidth-lower-alpha", (Alphabetic, "ａｂｃｄｅｆｇｈｉｊｋｌｍｎｏｐｑｒｓｔｕｖｗｘｙｚ", "", "．")),
    ("fullwidth-lower-roman", (Fixed(1), "ⅰⅱⅲⅳⅴⅵⅶⅷⅸⅹⅺⅻ", "", " ")),
    ("fullwidth-upper-alpha", (Alphabetic, "ＡＢＣＤＥＦＧＨＩＪＫＬＭＮＯＰＱＲＳＴＵＶＷＸＹＺ", "", "．")),
    ("fullwidth-upper-roman", (Fixed(1), "ⅠⅡⅢⅣⅤⅥⅦⅧⅨⅩⅪⅫ", "", " ")),
    ("gedeo", (Alphabetic, "ሀለመረሰሸቀበተቸነጀገጠጨጰጸፈፐ", "", "፦")),
    ("gujarati-alpha", (Alphabetic, "કખગઘઙચછજઝઞટઠડઢણતથદધનપફબભમયરલવશષસહળ", "( ", " ) ")),
    ("gumuz", (Alphabetic, "ሀሐለሐመረሰሸቀበቨተቸነኘገጨጰፀፐ", "", "፦")),
    ("hadiyya", (Alphabetic, "ሀለመረሰሸቀበተቸነጀገጠጨጰፈፐ", "", "፦")),
    ("hanifi-rohingya", (Numeric, "𐴰𐴱𐴲𐴳𐴴𐴵𐴶𐴷𐴸𐴹", "", ". ")),
    ("harari", (Alphabetic, "ሐለመረሰሸቀበተቸነኘጀገጠጨፈ", "", "፦")),
    ("hindi", (Alphabetic, "कखगघङचछजझञटठडढणतथदधनपफबभमयरलवशषसह", "", ". ")),
    ("javanese", (Numeric, "꧐꧑꧒꧓꧔꧕꧖꧗꧘꧙", "", ". ")),
    ("kaffa", (Alphabetic, "ሀለሐመሠረሰሸቀበተቸኀነጀገጠጨጰፈፐ", "", "፦")),
    ("kannada-alpha", (Alphabetic, "ಅಆಇಈಉಊಋಎಏಐಒಓಔಕಖಗಘಙ", "", ") ")),
    ("kashmiri", (Alphabetic, "اآبپتٹثجچحخدڈذرڑزژسشصضطظعغفقکگلمنںوہھءیےۄؠ", "", ") ")),
    ("kayah-li", (Numeric, "꤁꤂꤃꤄꤅꤆꤇꤈꤉꤀", "", ". ")),
    ("kebena", (Alphabetic, "ሀለመረሰሸቀበተቸነጀገጠጨጰፈፐ", "", "፦")),
    ("kembata", (Alphabetic, "ሀለመረሰሸቀበቨተቸነጀገጠጨጰፈ", "", "፦")),
    ("khmer-consonant", (Alphabetic, "កខគឃងចឆជឈញដឋឌឍណតថទធនបផពភមយរលវសហឡអ", "", ". ")),
    ("konkani", (Alphabetic, "कखगघङचछजझञटठडढणतथदधनपफबभमयरलवशषसहळ", "", ") ")),
    ("konso", (Alphabetic, "ሀለመረሰሸቀበተቸነኘጀፈፐ", "", "፦")),
    ("korean-consonant", (Alphabetic, "ㄱㄴㄷㄹㅁㅂㅅㅇㅈㅊㅋㅌㅍㅎ", "", ". ")),
    ("korean-syllable", (Alphabetic, "가나다라마바사아자차카타파하", "", ". ")),
    ("kunama", (Alphabetic, "ሀለመረሰሸበተቸነኘጀገ", "", "፦")),
    ("lanna-hora", (Numeric, "᪀᪁᪂᪃᪄᪅᪆᪇᪈᪉", "", ". ")),
    ("lanna-tham", (Numeric, "᪐᪑᪒᪓᪔᪕᪖᪗᪘᪙", "", ". ")),
    ("lepcha", (Numeric, "᱀᱁᱂᱃᱄᱅᱆᱇᱈᱉", "", ". ")),
    ("limbu", (Numeric, "᥆᥇᥈᥉᥊᥋᥌᥍᥎᥏", "", ". ")),
    ("lower-alpha-symbolic", (Symbolic, "abcdefghijklmnopqrstuvwxyz", "", ". ")),
    ("lower-belorussian", (Alphabetic, "абвгдеёжзійклмнопрстуўфхцчшыьэюя", "", ") ")),
    ("lower-bulgarian", (Alphabetic, "абвгдежзийклмнопрстуфхцчшщъьюя", "", ") ")),
    ("lower-hexadecimal", (Numeric, "0123456789abcdef", "", ". ")),
    ("lower-macedonian", (Alphabetic, "абвгдѓежзѕијклљмнњопрстќуфхцчџш", "", ") ")),
    ("lower-oromo-qubee", (Alphabetic, "a aa b c d e ee f g h i ii j k l m n o oo p q r s t u uu v w x y z ch dh kh ny ph sh", "", ". ")),
    ("lower-russian", (Alphabetic, "абвгдежзиклмнопрстуфхцчшщэюя", "", ") ")),
    ("lower-russian-full", (Alphabetic, "абвгдеёжзийклмнопрстуфхцчшщъыьэюя", "", ") ")),
    ("lower-serbian", (Alphabetic, "абвгдђежзијклљмнњопрстћуфхцчџш", "", ") ")),
    ("lower-ukrainian", (Alphabetic, "абвгдеєжзиіклмнопрстуфхцчшюя", "", ") ")),
    ("lower-ukrainian-full", (Alphabetic, "абвгґдеєжзиіїйклмнопрстуфхцчшщьюя", "", ") ")),
    ("maghrebi-abjad", (Fixed(1), "ا ب ج د ه\u{200d} و ز ح ط ي ك ل م ن ض ع ف ص ق ر س ت ث خ ذ ظ غ ش", "", ". ")),
    ("maithili", (Alphabetic, "कखगघङचछजझञटठडढणतथदधनपफबभमयरलवशषसह", "", ") ")),
    ("malayalam-alpha", (Alphabetic, "കൿഖഗഘങചഛജഝഞടഠഡഢണൺതഥദധനൻപഫബഭമയരർലൽവശഷസഹളൾഴറ", "(", ") ")),
    ("manipuri", (Alphabetic, "ꯀꯁꯂꯃꯄꯅꯆꯇꯈꯉꯊꯋꯌꯍꯎꯏꯐꯑꯒꯓꯔꯕꯖꯗꯘꯙꯚ", "", ". ")),
    ("marathi", (Alphabetic, "कखगघङचछजझञटठडढणतथदधनपफबभमयरलवशषसहळ", "", ") ")),
    ("meen", (Alphabetic, "ሀለመረሰሸቀበተቸኀነኘጀገጠጨጰፐፀ", "", "፦")),
    ("meetei", (Numeric, "꯰꯱꯲꯳꯴꯵꯶꯷꯸꯹", "", ") ")),
    ("mro", (Numeric, "𖩠𖩡𖩢𖩣𖩤𖩥𖩦𖩧𖩨𖩩", "", ". ")),
    ("nag-mundari", (Numeric, "𞓰𞓱𞓲𞓳𞓴𞓵𞓶𞓷𞓸𞓹", "", ". ")),
    ("new-base-60", (Numeric, "0123456789ABCDEFGHJKLMNPQRSTUVWXYZ_abcdefghijkmnopqrstuvwxyz", "", ". ")),
    ("newa", (Numeric, "𑑐𑑑𑑒𑑓𑑔𑑕𑑖𑑗𑑘𑑙", "", ". ")),
    ("nko-cardinal", (Numeric, "߁߂߃߄߅߆߇߈߉߀", "", " - ")),
    ("octal", (Numeric, "01234567", "", ". ")),
    ("odia", (Alphabetic, "କ ଖ ଗ ଘ ଙ ଚ ଛ ଜ ଝ ଞ ଟ ଠ ଡ ଡ\u{b3c} ଢ ଢ\u{b3c} ଣ ତ ଥ ଦ ଧ ନ ପ ଫ ବ ଭ ମ ଯ ୟ ର ଲ ଳ ୱ ଶ ଷ ସ ହ", "(", ") ")),
    ("ol-chiki", (Numeric, "᱐᱑᱒᱓᱔᱕᱖᱗᱘᱙", "", ". ")),
    ("oromo", (Alphabetic, "ሀለመረሰሸቀበተቸነኘአከወየደዸጀገጠጨጰጸፈ", "", "፦")),
    ("parenthesized-decimal", (Fixed(1), "⑴⑵⑶⑷⑸⑹⑺⑻⑼⑽⑾⑿⒀⒁⒂⒃⒄⒅⒆⒇", "", " ")),
    ("parenthesized-hangul-consonant", (Fixed(1), "㈀㈁㈂㈃㈄㈅㈆㈇㈈㈉㈊㈋㈌㈍", "", " ")),
    ("parenthesized-hangul-syllable", (Fixed(1), "㈎㈏㈐㈑㈒㈓㈔㈕㈖㈗㈘㈙㈚", "", " ")),
    ("parenthesized-ideograph", (Fixed(1), "㈠㈡㈢㈣㈤㈥㈦㈧㈨㈩", "", " ")),
    ("parenthesized-lower-latin", (Fixed(1), "⒜⒝⒞⒟⒠⒡⒢⒣⒤⒥⒦⒧⒨⒩⒪⒫⒬⒭⒮⒯⒰⒱⒲⒳⒴⒵", "", " ")),
    ("persian-abjad", (Fixed(1), "ا ب ج د ه\u{200d} و ز ح ط ی ک ل م ن س ع ف ص ق ر ش ت ث خ ذ ض ظ غ", "", ". ")),
    ("persian-alphabetic", (Fixed(1), "ا ب پ ت ث ج چ ح خ د ذ ر ز ژ س ش ص ض ط ظ ع غ ف ق ک گ ل م ن و ه\u{200d} ی", "", ". ")),
    ("punjabi", (Alphabetic, "ੳਅੲਸਹਕਖਗਘਙਚਛਜਝਞਟਠਡਢਣਤਥਦਧਨਪਫਬਭਮਯਰਲਵੜ", "", ") ")),
    ("saho", (Alphabetic, "ሀለሐመረሰቀበተነገጠጨጰጸፈ", "", "፦")),
    ("sanskrit", (Alphabetic, "कखगघङचछजझञटठडढणतथदधनपफबभमयरलवशषसह", "", ") ")),
    ("santali", (Alphabetic, "ᱚᱛᱜᱝᱞᱟᱠᱡᱢᱣᱤᱥᱦᱧᱨᱩᱪᱫᱬᱭᱮᱯᱰᱱᱲᱳᱴᱵᱶᱷ", "(", ") ")),
    ("shan", (Numeric, "႐႑႒႓႔႕႖႗႘႙", "(", ") ")),
    ("sidama", (Alphabetic, "ሀለመረሰሸቀበተቸነኘአከወየደዸጀገጠጨጰጸፈ", "", "፦")),
    ("silti", (Alphabetic, "ሀለመረሰሸቀበተቸነኘጀገጠጨጰፈ", "", "፦")),
    ("sindhi", (Alphabetic, "क ख ख\u{93c} ग ॻ ग\u{93c} घ ङ च छ ज ॼ ज\u{93c} झ ञ ट ठ ड ॾ ड\u{93c} ढ ढ\u{93c} ण त थ द ध न प फ फ\u{93c} ब ॿ भ म य र ल व श ष स ह", "", ") ")),
    ("sundanese", (Numeric, "᮰᮱᮲᮳᮴᮵᮶᮷᮸᮹", "", ". ")),
    ("super-decimal", (Numeric, "⁰¹²³⁴⁵⁶⁷⁸⁹", "", ". ")),
    ("tai-lue", (Numeric, "᧐᧑᧒᧓᧔᧕᧖᧗᧘᧙", "", ". ")),
    ("telugu-alpha", (Alphabetic, "కఖగఘఙచౘఛజఝఞటఠడఢణతథదధనపఫబభమయరఱలళఴవశషసహ", "", ") ")),
    ("thai-alpha", (Alphabetic, "กขคงจฉชซฌญฎฏฐฑฒณดตถทธนบปผฝพฟภมยรลวศษสหฬอฮ", "", ". ")),
    ("tigre", (Alphabetic, "ሀለሐመረሰሸቀበተቸነአከወዐዘየደጀገጠጨጰጸፈፐ", "", "፦")),
    ("upper-alpha-symbolic", (Symbolic, "ABCDEFGHIJKLMNOPQRSTUVWXYZ", "", ". ")),
    ("upper-belorussian", (Alphabetic, "АБВГДЕЁЖЗІЙКЛМНОПРСТУЎФХЦЧШЫЬЭЮЯ", "", ". ")),
    ("upper-bulgarian", (Alphabetic, "АБВГДЕЖЗИЙКЛМНОПРСТУФХЦЧШЩЪЬЮЯ", "", ". ")),
    ("upper-hexadecimal", (Numeric, "0123456789ABCDEF", "", ". ")),
    ("upper-macedonian", (Alphabetic, "АБВГДЃЕЖЗЅИЈКЛЉМНЊОПРСТЌУФХЦЧЏШ", "", ". ")),
    ("upper-oromo-qubee", (Alphabetic, "A AA B C D E EE F G H I II J K L M N O OO P Q R S T U UU V W X Y Z CH DH KH NY PH SH", "", ". ")),
    ("upper-russian", (Alphabetic, "АБВГДЕЖЗИКЛМНОПРСТУФХЦЧШЩЭЮЯ", "", ". ")),
    ("upper-russian-full", (Alphabetic, "АБВГДЕЁЖЗИЙКЛМНОПРСТУФХЦЧШЩЪЫЬЭЮЯ", "", ". ")),
    ("upper-serbian", (Alphabetic, "АБВГДЂЕЖЗИЈКЛЉМНЊОПРСТЋУФХЦЧЏШ", "", ". ")),
    ("upper-ukrainian", (Alphabetic, "АБВГДЕЄЖЗИІКЛМНОПРСТУФХЦЧШЮЯ", "", ". ")),
    ("upper-ukrainian-full", (Alphabetic, "АБВГҐДЕЄЖЗИІЇЙКЛМНОПРСТУФХЦЧШЩЬЮЯ", "", ". ")),
    ("urdu-abjad", (Fixed(1), "ابجدہوزحطیکلمنسعفصقرشتثخذضظغ", "", ". ")),
    ("urdu-alphabetic", (Fixed(1), "ابپتٹثجچحخدڈذرڑزژسشصضطظعغفقکگلمنںوہھءی", "", ". ")),
    ("warang-citi", (Numeric, "𑣠𑣡𑣢𑣣𑣤𑣥𑣦𑣧𑣨𑣩", "", ". ")),
    ("wolaita", (Alphabetic, "ሀለመረሰሸቀበተቸነኘሰገጠጨጰጸፀፈፐ", "", "፦")),
    ("yemsa", (Alphabetic, "ሀለመረሰሸቀበቨተቸነኘጀገጘጠጨጰፈፐ", "", "፦")),
    ("zhuyin", (Alphabetic, "ㄅㄆㄇㄈㄉㄊㄋㄌㄍㄎㄏㄐㄑㄒㄓㄔㄕㄖㄗㄘㄙㄚㄛㄜㄝㄞㄟㄠㄡㄢㄣㄤㄥㄦㄧㄨㄩ", "", "、")),
];
/// Signs that are added up, each with what it is worth, the most that can be
/// written, and what stands after a mark.
pub type Added = (&'static [(i32, &'static str)], i32, &'static str);
const ADDED: &[(&str, Added)] = &[
    (
        "cjk-tally-mark",
        (
            &[(5, "𝍶"), (4, "𝍵"), (3, "𝍴"), (2, "𝍳"), (1, "𝍲")],
            i32::MAX,
            " ",
        ),
    ),
    (
        "simple-lower-roman",
        (
            &[
                (1000, "m"),
                (500, "d"),
                (100, "c"),
                (50, "l"),
                (10, "x"),
                (5, "v"),
                (1, "i"),
            ],
            4999,
            ". ",
        ),
    ),
    (
        "simple-upper-roman",
        (
            &[
                (1000, "M"),
                (500, "D"),
                (100, "C"),
                (50, "L"),
                (10, "X"),
                (5, "V"),
                (1, "I"),
            ],
            4999,
            ". ",
        ),
    ),
    ("tally-mark", (&[(5, "𝍸"), (1, "𝍷")], i32::MAX, " ")),
];

pub fn ready(name: &str) -> Option<Ready> {
    let at = ALL.binary_search_by_key(&name, |r| r.0).ok()?;
    ALL.get(at).map(|r| r.1)
}
pub fn added(name: &str) -> Option<Added> {
    ADDED.iter().find(|r| r.0 == name).map(|r| r.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn those_that_are_found_by_halves_stand_in_order() {
        assert!(ALL.windows(2).all(|w| w[0].0 < w[1].0));
        assert!(ready("adlam").is_some() && ready("zhuyin").is_some());
        assert_eq!(ready("decimal"), None);
    }
}
