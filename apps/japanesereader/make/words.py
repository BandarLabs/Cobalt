"""Cuts a paragraph into the words a learner would look up.

The analyser gives morphemes, which are smaller than words: 食べました is three
of them. An inflected verb or adjective is kept whole here, and a phrase that
the dictionary explains as one thing, such as 気が付く, is kept whole with its
parts behind it.
"""

import copy
import re
from dataclasses import dataclass, field

import placed as by_hand
from dictionary import best, hiragana, is_kana, katakana, score

# Phrases made only of kana, or that begin or end with a particle, are taken
# whole only when they are here. The dictionary has an entry for nearly every
# run of short particles, and most of them are two words standing together.
WHOLE = set("""
ので のに という として というのは けれども ではない じゃない だから それから そうして すると とする そこで だが
までも とは ところが どうしても いけない とか なんだか それに どこか どうして だって いかにも
それでも なければならない しまいに たまらない いつでも にしても ばあさん ちがいない
をもって ところで にとって において について によって に対して に従って に応じて に限って に過ぎない
に依って といって そういう すまない たびに こうして これまで つまらない かもしれない かも知れない どうか
たしかに どこまでも しきりに しかたがない しかたない そうすると ちょうどいい そんなら そのとき これで
なんでも くせに そうしたら いつまでも なんという にしては もうすぐ ほんとうに ほんとに それなら
おまけに それきり それぎり それっきり ばかりでなく じつに そうすれば だけれども これから てならない
なのに なんとも それにしても さえも でさえ そのうちに いまだに やむをえず やむを得ず そのうち それでいて
わけではない ほかない それどころか どころか はては そこら おしまい おじいさん じいさん おばあさん
いつのまにか いつの間にか 何時の間にか とたんに にわかに おとうさん おかあさん どうにか どうにも
なにしろ なるほど ひとりでに おのずから もとより いくらか いくつか いくらも だんだん どんどん
や否や と共に とともに とは言え 不幸にして 何でも 何だか 今でも 今にも 今まで 何時までも 何処か
何処までも 何処にも 誰か 誰も 何か 何も 何とか 何となく 何とも 何時か 何より 少しも 少しでも 一度も
絶間なく 絶え間なく 幾度も 何度も 心から 急に 一緒に 本当に 非常に 互に 互いに 先に 後に 不意に
途端に 同時に 次第に 一度に 一時に 一心に 仕方なしに 俄に 俄かに 遥かに 遙かに 無暗に 常に 別に 実に
実は 次に 殊に 直に 已に 共に 図らずも 思わず 絶えず 残らず 相変らず 相変わらず 我ながら 夜の目も寝ず
この上なく これだけ それだけ あれだけ どれだけ 誰でも 何でもない とにかく ともかく
もしも もしか いっしょに 間もなく まもなく 何気なく 是非ない 片っ端から
よしや じかに 希わくは ふいと やすうり とんだ そこいら おはじき はがみ いっさんに かもしれません 
丁度 わけがない わけもなく 訳がない やいなや かどうか どうも
""".split())

# Entries the dictionary has that are the wrong thing to show in these texts,
# or that hide a more useful word: the title of the story itself, for one.
PARTED = set("""
蜘蛛の糸 そのまた 時に 気になる 中には 上から 二度と 上へ上へ 気が気で 好きになる そうになる ことになる
家の裏 日の出 前に 月の出 空模 男が立つ 金になる 水の面 火の手 声を出す 見る間に 所が 話をする いい子
下さい 十分 今日は 一杯に その中 手が出る その間 その内 今度 小一 一月 大な 四月 二月 十月 五月 何方
その下に その手 その人 その場 人の子 例の 初めは 始めは この人 この手 とき 良い顔 いい顔 顔中 首にする
手にする 事がある 事がない ことがある ことができる 事が出来る 声がする 音がする 手を握る 顔を出す とある
角が取れる 上に立つ 顔が見える 下に出る 大きくなる 手をひく 遊びに行く いい子になる その外 その後 夢を見る 見て来い 見に行く 行って来る やって見る ついて行く 手をかける 方がよい 大開
""".split())

# Kanji the analyser reads the learned way when standing alone, where these
# texts mean the everyday word.
READ = {"抱く": "だく", "前": "まえ", "室": "へや", "後": "あと", "表": "おもて"}

# Old spellings the analyser takes for another word, found by reading the
# results through. The left side is the form it reports; the right is the
# headword and reading to look up, or None where the dictionary has no entry
# and a guess would mislead: names, mostly.
FIXES = {
    "斑入": ("斑入り", "ふいり"), "譃": ("嘘", "うそ"), "魄": None, "落ち魄れる": ("落ちぶれる", "おちぶれる"),
    "照": ("照らす", "てらす"), "趙州": None, "全伽": None, "一顆": None, "鎰屋": None, "織場": None,
    "運慶": None, "綯う": ("撚る", "よる"), "四隣": ("辺り", "あたり"), "四辺": ("辺り", "あたり"),
    "健": None, "気作": ("気さく", "きさく"), "怯": ("おずおず", "おずおず"),
    "挂": ("掛かる", "かかる"), "吠": ("唸る", "うなる"), "寒": ("寒い", "さむい"), "拾円": None,
    "蔵す": ("隠す", "かくす"), "蔵する": ("隠す", "かくす"), "透": ("透き通る", "すきとおる"), "塵労": None,
    "御化粧": ("化粧", "けしょう"), "希": ("希う", "こいねがう"), "悲": ("悲しい", "かなしい"),
    "擲つ": ("殴る", "なぐる"), "擲る": ("殴る", "なぐる"), "蘇": ("蘇る", "よみがえる"),
    "執拗": ("しつこい", "しつこい"), "数限": None, "打遣": ("打っちゃる", "うっちゃる"),
    "簔帽子": None, "発矢": ("発止", "はっし"),
    "白河楽翁侯": None, "肝心綯": None, "難有": ("有り難う", "ありがとう"), "智恩院": None,
    "堀田原": None, "居堪": ("居たたまれない", "いたたまれない"), "午飯": ("昼飯", "ひるめし"),
    "断れる": ("切れる", "きれる"), "往く": ("行く", "いく"), "挾む": ("挟む", "はさむ"),
    "柔か": ("柔らか", "やわらか"), "製る": ("拵える", "こしらえる"), "跳る": ("躍る", "おどる"),
    "聞せる": ("聞かせる", "きかせる"), "描ける": ("描く", "かく"), "ゎ": None, "ッと": None, "ッ": None,
    "じゃア": ("じゃあ", "じゃあ"), "なア": None, "なあ": None, "借": ("貸す", "かす"),
    "怪しからん": ("怪しからん", "けしからん"), "ひと思": ("一思いに", "ひとおもいに"),
    "肝心綯": ("観世縒り", "かんぜより"), "くる": ("来る", "くる"), "つく": ("付く", "つく"), "つき": ("付き", "つき"),
    "そば": ("側", "そば"), "あんな": ("あんな", "あんな", "that sort of"), "ござる": ("ございます", "ございます", "to be"), "カーン": None, "ちんちん": None, "チンチン": None, "ぐう": None,
    "ツウ": None, "つう": None, "つ": None, "いら": None, "はた": None, "くうくう": None, "がみ": None, "ありたけ": None,
    "ふるう": ("震える", "ふるえる"), "とん": None, "わく": None, "コロン": None, "オード": None, "ひる": None, "ふい": None, "せつ": None, "びん": None, "ふ": None,
    "う": None, "ま": None, "そい": None, "ぼん": None, "たい": None, "ちょ": None, "ちょッ": None, "はじき": None,
    "さす": ("差す", "さす"), "やむ": ("止む", "やむ"), "たび": ("度", "たび"), "さらう": ("復習う", "さらう"),
    "うつる": ("映る", "うつる"), "こわい": ("怖い", "こわい"), "かえり": ("帰り", "かえり"), "トロ": ("トロッコ", "トロッコ"),
    "しのぶ": ("忍ばせる", "しのばせる"), "まげて": ("曲げる", "まげる"), "はじ": ("端", "はじ"), "なん": ("何", "なん"),
    "さく": ("咲く", "さく"), "うつ": ("撃つ", "うつ"), "しく": None, "とおり": ("通り", "とおり"), "ふち": ("縁", "ふち"),
    "たつ": ("経つ", "たつ"), "だれ": ("誰", "だれ"), "とき": ("時", "とき"), "なれる": ("なれる", "なれる"),
    "ふう": ("風", "ふう"), "はげる": ("剥げる", "はげる"), "とる": ("取る", "とる"), "つれる": ("連れる", "つれる"),
    "はやる": ("流行る", "はやる"), "くら": None, "おかみ": ("お上さん", "おかみさん"), "つめる": ("詰める", "つめる"),
    "ぬれ": ("塗る", "ぬる"), "いける": ("いけない", "いけない"), "あやまる": ("謝る", "あやまる"), "ろく": None,
    "くせ": ("くせに", "くせに"), "みち": ("道", "みち"), "うそ": ("嘘", "うそ"),
    "きょう": ("今日", "きょう"), "ひとり": ("一人", "ひとり"), "そりゃ": ("其れ", "それ"),
    "そりゃあ": ("其れ", "それ"), "わし": ("私", "わし"), "うとい": None, "がら": ("殻", "から"), "あと": ("後", "あと"),
    "匹": ("匹", "ひき"), "なし": ("無い", "ない"),
    "網": ("網", "あみ"), "互": ("互い", "たがい"), "お互": ("お互い", "おたがい"), "戸口": ("戸口", "とぐち"),
    "報": ("報い", "むくい"), "御前": ("お前", "おまえ"), "束": ("柄", "つか"), "懸物": ("掛け物", "かけもの"), "蔵": None,
    "庄": None, "一時": ("一時", "いちじ"), "一声": ("一声", "ひとこえ"), "戦": None,
    "御佇む": ("佇む", "たたずむ"), "編残す": ("残す", "のこす"), "居堪る": ("居たたまれない", "いたたまれない"), "可愛いい": ("可愛い", "かわいい"), "その後": ("後ろ", "うしろ"), "わん": ("ワンワン", "ワンワン"),
}

# Words whose entry depends on the place they stand in. The bracket marks where
# the word begins; what is around it must match the text.
# A plain sentence instead of a headword is this app's own note.
HERE = {
    "百[文": "a coin of small value, in the Edo period", "パパにも[ママ": "mum; mother",
    "罪人が[つく": ("吐く", "つく"), "いろいろ[すかし": ("賺す", "すかす"), "窓を[すかし": ("透かす", "すかす"),
    "方へ[かけて": ("駆ける", "かける"), "舳に[さかれ": ("裂く", "さく"), "よく[きいた": ("効く", "きく"),
    "泡が[たって": ("立つ", "たつ"), "戸が[たって": ("立つ", "たつ"), "、[ふうと長い": None,
    "、[ふうと吹": None, "息を[ふうと": None, "売柑[者": None, "子に[ふびん": ("不憫", "ふびん"), "ふっくらと[弁": ("弁", "べん"),
    "二三[発": ("発", "はつ"), "二つ[位": ("位", "くらい"), "あの[位": ("位", "くらい"), "もう[一分": ("一分", "いちぶ"),
    "手を[ひい": ("引く", "ひく"), "[重かあ": ("重い", "おもい"),
    "身を[空様": None, "身体[中": ("中", "じゅう"), "顔[中": ("中", "じゅう"), "そこら[中": ("中", "じゅう"),
}


def placed(text, start, end):
    """What HERE says of the word at this place: (True, answer) if anything."""
    for pattern, answer in HERE.items():
        before, mark, after = pattern.partition("[")
        if mark and text[:start].endswith(before) and text[start:].startswith(after):
            return True, answer
    return False, None


# The same, for short words whose entry depends on what they are doing.
PINS = {
    ("が", "接続詞"): ("が", "助詞"), ("ん", "助詞"): ("の", "助詞"), ("に", "助動詞"): ("に", "助詞"),
    ("もん", "名詞"): ("もの", "名詞"), ("あたり", "名詞"): ("辺り", "名詞"),
    ("そう", "助動詞"): ("そう", "助動詞"), ("そう", "形状詞"): ("そう", "助動詞"),
}

# People, places and one made-up word, which the dictionary does not explain
# or explains as something else. What each is was read from the story.
PERSON, PLACE = "a person in this story", "a place"
NAMES = {
    "良平": PERSON, "兵十": PERSON, "喜助": PERSON, "庄太郎": PERSON, "羽田庄兵衛": PERSON, "庄兵衛": PERSON,
    "犍陀多": PERSON, "加助": PERSON, "新兵衛": PERSON, "吉兵衛": PERSON, "弥助": PERSON, "茂平": PERSON,
    "ごん": "the fox this story is about", "ジム": PERSON, "健さん": PERSON, "中山": PLACE, "護国寺": PLACE,
    "小田原": PLACE, "熱海": PLACE, "岩村": PLACE, "西陣": PLACE, "加茂川": "a river in Kyoto",
    "高瀬川": "a canal in Kyoto", "紙屋川": "a river in Kyoto", "日金山": "a mountain near Atami",
    "クラムボン": "a word the crabs use; the story does not say what it is",
    "同心": "a low-ranking officer of the town magistrate, in the Edo period",
    "やまなし": "wild pear, the fruit this story is named after", "二股": "parted in two; forked",
    "イサド": "a place the crabs talk of; the story does not say where",
}


@dataclass
class Name:
    """An entry of this app's own, for a name."""

    form: str
    meaning: str
    reading: str = ""

    @property
    def seq(self):
        return "n:" + self.form

    @property
    def kanji(self):
        return []

    @property
    def kana(self):
        return [(self.form, [], [])]

    @property
    def senses(self):
        return [(["name"], [], [self.meaning], [], [], [], [])]


INFLECTS = {"動詞", "形容詞", "助動詞"}
COMPOUND = {"名詞", "接尾辞", "接頭辞", "動詞", "形容詞", "形状詞", "代名詞"}
SILENT = {"補助記号", "空白", "記号"}


@dataclass
class Morpheme:
    surface: str
    base: str
    normal: str
    reading: str
    kind: str
    detail: str
    start: int
    end: int
    # Set where HERE speaks of this place: a pair, so that "no entry" can be said.
    placed: tuple = (False, None)
    # Set where placed.py cuts this place: a tuple with the answer in it.
    by_hand: tuple = None


@dataclass
class Word:
    start: int
    end: int
    base: str = ""
    entry: object = None
    parts: list = field(default_factory=list)
    kind: str = ""
    how: str = ""


def morphemes(tokenizer, mode, text):
    out = []
    for m in tokenizer.tokenize(text, mode):
        pos = m.part_of_speech()
        out.append(Morpheme(m.surface(), m.dictionary_form(), m.normalized_form(),
                            m.reading_form(), pos[0], pos[1], m.begin(), m.end()))
    return out


def spoken(ms, ruby):
    """The reading of the morphemes, with the printed reading where there is
    one: it is the author's or the editor's, and the analyser only guesses."""
    out = ""
    for m in ms:
        inside = [r for r in ruby if m.start <= r[0] and r[1] <= m.end and "・" not in r[2]]
        if not inside:
            out += m.reading if m.reading else m.surface
            continue
        at = m.start
        for start, end, reading in inside:
            between = m.surface[at - m.start : start - m.start]
            if not is_kana(between) and between:
                return ""
            out += between + reading
            at = end
        rest = m.surface[at - m.start :]
        if rest and not is_kana(rest):
            return ""
        out += rest
    return hiragana(out)


def base_reading(surface, base, reading):
    """Turns the reading of an inflected form into that of its plain form."""
    if base.endswith("来る") or base.endswith("くる"):
        stem = base[:-2]
        return None if stem else "くる"
    if base in ("する", "為る"):
        return "する"
    if surface == base:
        return reading
    shared = 0
    while shared < min(len(surface), len(base)) and surface[shared] == base[shared]:
        shared += 1
    lost, gained = surface[shared:], base[shared:]
    if not is_kana(lost + gained) or not reading.endswith(hiragana(lost)):
        return None
    return reading[: len(reading) - len(lost)] + hiragana(gained)


def chosen(dictionary, right, kind):
    """The entry a correction names. One that is not there is an error in the
    tables above, and stops the build."""
    if len(right) == 3:
        return by_hand.entry(dictionary, *right)
    found = dictionary.index.get(right[0])
    if not found:
        raise SystemExit(f"no entry for {right[0]}")
    return max(found, key=lambda e: score(e, right[0], right[1], kind))


def by_hand_entry(dictionary, m):
    answer = m.by_hand[0]
    if answer is None:
        return None
    if isinstance(answer, str):
        return m.surface, Name(m.surface, answer), "by hand"
    return answer[0], by_hand.entry(dictionary, *answer), "by hand"


def recut(ms, text):
    """Cuts the places that placed.py names as it says, whatever the analyser
    made of them. What is left of a morpheme cut in two stands by itself."""
    found, at = [], 0
    while at < len(text):
        words = by_hand.at(text, at)
        for surface, answer in words or []:
            found.append(Morpheme(surface, surface, surface, "", "名詞", "名", at, at + len(surface), by_hand=(answer,)))
            at += len(surface)
        at += not words
    out = list(found)
    for m in ms:
        pieces = [(m.start, m.end)]
        for f in found:
            pieces = [p for a, b in pieces for p in ((a, min(b, f.start)), (max(a, f.end), b)) if p[0] < p[1]]
        for a, b in dict.fromkeys(pieces):
            if (a, b) == (m.start, m.end):
                out.append(m)
                continue
            rest = text[a:b]
            out.append(Morpheme(rest, rest, rest, katakana(rest) if is_kana(rest) else "", m.kind, m.detail, a, b))
    return sorted(out, key=lambda m: m.start)


def fitted(entry, before, m, after):
    """The entry with the meaning first that this place in a sentence asks
    for. Only what the words around it settle is settled here."""

    def first(test):
        ahead = [s for s in entry.senses if test(s)]
        rest = [s for s in entry.senses if not test(s)]
        if not ahead or entry.senses[: len(ahead)] == ahead:
            return entry
        out = copy.copy(entry)
        out.senses = ahead + rest
        out.seq = f"{entry.seq}:{entry.senses.index(ahead[0])}"
        return out

    def meant(words):
        return by_hand.meaning_first(entry, words) or entry

    follows_te = before is not None and before.kind == "助詞" and before.surface in ("て", "で", "ちゃ")
    # 見て|いる: "to be ...-ing", not "to exist". Coming and going are left
    # alone, because after て they are as often a real journey.
    if m.kind == "動詞" and follows_te and m.base not in ("くる", "来る", "いく", "行く", "ゆく"):
        return first(lambda s: "form" in "".join(s[6]) and ("て form" in "".join(s[6]) or "-te" in "".join(s[6])))
    if m.base == "よう" and m.kind == "形状詞":
        return meant("similar to")
    if m.kind == "副詞" and "adv" not in entry.senses[0][0]:
        return first(lambda s: "adv" in s[0])
    if m.kind != "助詞" or before is None:
        return entry
    ended = before.kind in ("動詞", "形容詞", "助動詞") or before.detail == "終助詞"
    if m.surface in ("な", "なあ") and m.detail == "終助詞" and before.kind != "動詞":
        return meant("now, ...")
    if m.surface == "の" and m.detail == "準体助詞":
        return meant("nominalizes")
    if m.surface == "だって":
        return meant("even")
    if m.surface == "が" and m.detail == "接続助詞":
        return meant("but")
    if m.surface == "から":
        return meant("after (doing)") if follows_te else meant("because") if ended else entry
    if m.surface == "と" and m.detail == "格助詞":
        if ended:
            return meant("used for quoting")
        if before.kind == "副詞":
            return meant("indicates manner")
        joins = after is not None and after.kind in ("名詞", "代名詞", "連体詞", "接頭辞") and before.kind in ("名詞", "代名詞", "接尾辞")
        return meant("as well as") if joins else meant("together with")
    return entry


def find(dictionary, ms, ruby, join):
    """The entry for these morphemes read as one word, if there is one."""
    surface = "".join(m.surface for m in ms)
    base = "".join(m.surface for m in ms[:-1]) + ms[-1].base
    reading = spoken(ms, ruby)
    if join:
        if any(m.detail == "名" for m in ms):
            return None
        if surface in PARTED or base in PARTED:
            return None
        listed = surface in WHOLE or base in WHOLE
        # 「…」といいました is と and a verb, not the という of "called".
        if base == "という" and surface != base:
            return None
        if not listed:
            kinds = [m.kind for m in ms]
            if is_kana(base) or kinds[0] in ("助詞", "助動詞") or kinds[-1] in ("助詞", "助動詞", "副詞"):
                return None
            if any(k in SILENT for k in kinds):
                return None
            # Two whole words side by side are a compound only if the
            # dictionary's reading is the one the text has.
            if not all(k in COMPOUND for k in kinds) and not any(k == "助詞" for k in kinds):
                if kinds[0] not in ("連体詞", "副詞"):
                    return None
        counted = ms[0].detail == "数詞"
        forms = [f for f in dict.fromkeys((surface, base)) if not listed or f in WHOLE]
        for form in forms:
            wanted = reading if form == surface else base_reading(surface, base, reading)
            ranked = sorted(dictionary.index.get(form, []), key=lambda e: -score(e, form, wanted, ""))
            for entry in ranked:
                readings = [hiragana(r) for r, _, _ in entry.kana]
                if counted or listed or (wanted and wanted in readings):
                    if set(entry.senses[0][1]) & {"arch", "obs", "rare", "work", "person", "place", "char", "surname", "company", "product"}:
                        continue
                    return form, entry, "joined"
        return None
    m = ms[0]
    if m.by_hand is not None:
        return by_hand_entry(dictionary, m)
    # A lone kana is a stammer or a cry unless it is a particle or an ending.
    if len(m.surface) == 1 and is_kana(m.surface) and m.kind in ("名詞", "副詞"):
        return None
    if m.surface in NAMES:
        return m.surface, Name(m.surface, NAMES[m.surface]), "name"
    if m.placed[0]:
        right = m.placed[1]
        if right is None:
            return None
        if isinstance(right, str):
            return m.surface, Name(m.surface, right), "placed"
        return right[0], chosen(dictionary, right, m.kind), "placed"
    pin = PINS.get((m.surface, m.kind))
    if pin:
        return pin[0], best(dictionary, pin[0], None, pin[1]), "pinned"
    if m.surface in FIXES or m.base in FIXES:
        right = FIXES.get(m.surface, FIXES.get(m.base))
        if right is None:
            return None
        return right[0], chosen(dictionary, right, m.kind), "fixed"
    fixed = READ.get(m.base)
    wanted = base_reading(m.surface, m.base, reading)
    printed = any(m.start <= r[0] and r[1] <= m.end and "・" not in r[2] for r in ruby)
    if fixed and not printed:
        wanted = fixed
    for form, how in ((m.base, ""), (m.surface, ""), (m.normal, "normal")):
        entry = best(dictionary, form, wanted, m.kind)
        if entry:
            return form, entry, how
    # A printed reading that the dictionary does not give for this kanji is
    # the author's own choice of word: 周囲《まわり》 is まわり.
    if wanted and printed:
        for sound in (wanted, katakana(wanted)):
            entry = best(dictionary, sound, wanted, m.kind, least=11)
            if entry:
                return sound, entry, "by sound"
        for form in (m.base, m.normal):
            entry = best(dictionary, form, None, m.kind)
            if entry:
                return form, entry, "other reading"
    entry = best(dictionary, m.base, None, m.kind, least=2)
    if entry and m.detail != "固有名詞":
        return m.base, entry, "unread"
    return None


def merged(ms, ruby):
    """Puts back together the morphemes one printed reading covers."""
    out = []
    for m in ms:
        if out and any(r[0] < m.start < r[1] for r in ruby):
            a = out[-1]
            out[-1] = Morpheme(a.surface + m.surface, a.surface + m.base, a.surface + m.base,
                               a.reading + m.reading, m.kind, m.detail, a.start, m.end)
        else:
            out.append(m)
    return out


def named(ms):
    """Makes one morpheme of each name, however the analyser cut it."""
    out, i = [], 0
    while i < len(ms):
        for size in range(min(5, len(ms) - i), 0, -1):
            whole = "".join(m.surface for m in ms[i : i + size])
            if whole in NAMES:
                out.append(Morpheme(whole, whole, whole, "", "名詞", "名", ms[i].start, ms[i + size - 1].end))
                i += size
                break
        else:
            out.append(ms[i])
            i += 1
    return out


def words(dictionary, ms, ruby, text):
    ms = recut(ms, text)
    for m in ms:
        m.placed = placed(text, m.start, m.end)
    apart, ms = ms, merged(named(ms), ruby)
    out, i = [], 0
    while i < len(ms):
        if ms[i].kind in SILENT:
            out.append(Word(ms[i].start, ms[i].end))
            i += 1
            continue
        found, size = None, 1
        for j in range(min(len(ms), i + 7), i + 1, -1):
            found = find(dictionary, ms[i:j], ruby, True)
            if found:
                size = j - i
                break
        if not found:
            found = find(dictionary, ms[i : i + 1], ruby, False)
        # ぽっと is in the dictionary with its と, ぽっ is not.
        if not found and ms[i].kind == "副詞" and i + 1 < len(ms) and ms[i + 1].surface == "と":
            entry = best(dictionary, ms[i].surface + "と", None, "副詞")
            if entry:
                found, size = (ms[i].surface + "と", entry, "joined"), 2
        if found and size == 1 and ms[i].surface == "と" and ms[i].kind == "助詞" and by_hand.is_quoting(text, ms[i].start):
            found = found[0], by_hand.entry(dictionary, "と", "と", "used for quoting"), "pinned"
        elif found and found[0] == "どうも":
            # Nobody in these stories says thank you with a bare どうも.
            found = found[0], by_hand.entry(dictionary, "どうも", "どうも", "somehow"), "pinned"
        elif found and size == 1 and ms[i].by_hand is None and hasattr(found[1], "kana"):
            near = [ms[n] if 0 <= n < len(ms) else None for n in (i - 1, i + 1)]
            found = found[0], fitted(found[1], near[0], ms[i], near[1]), found[2]
        word = Word(ms[i].start, ms[i + size - 1].end, kind=ms[i + size - 1].kind)
        if found:
            word.base, word.entry, word.how = found
            if size > 1:
                for m in ms[i : i + size]:
                    if m.kind in ("助詞", "助動詞") or m.kind in SILENT:
                        continue
                    part = find(dictionary, [m], ruby, False)
                    if part and part[1].seq != word.entry.seq:
                        word.parts.append(part[1])
        else:
            word.base = ms[i].base
        i += size
        last = ms[i - 1]
        whole = "".join(m.surface for m in ms[i - size : i])
        # Endings belong to the word they end. て and で are taken too, and
        # what follows them starts a word of its own: 見て|いる.
        if last.kind in INFLECTS and whole not in WHOLE:
            while i < len(ms):
                m = ms[i]
                ending = m.kind == "助動詞" or (
                    m.kind == "助詞" and m.detail == "接続助詞" and m.surface in ("て", "で", "ば", "ちゃ", "じゃ")
                )
                if not ending or (last.kind == "助動詞" and m.surface in ("です", "でしょ", "だろう", "だ") and last.base in ("だ", "です")):
                    break
                word.end = m.end
                i += 1
                if m.kind == "助詞":
                    break
        elif last.kind == "形状詞" and i < len(ms) and ms[i].kind == "助動詞" and ms[i].surface in ("な", "に"):
            word.end = ms[i].end
            i += 1
        out.append(word)
    for word in out:
        # Nothing for the whole: what the analyser made of its pieces is
        # still worth showing, piece by piece.
        if word.entry or not word.kind:
            continue
        inside = [m for m in apart if word.start <= m.start and m.end <= word.end]
        if len(inside) > 1:
            found = [find(dictionary, [m], ruby, False) for m in inside if m.kind not in ("助動詞", "助詞")]
            entries = [f[1] for f in found if f]
            if entries:
                word.entry, word.parts, word.how = entries[0], entries[1:], "pieces"
    return out
