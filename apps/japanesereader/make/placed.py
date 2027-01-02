"""Places where the words were cut or matched wrongly, found by reading.

Each line is a piece of one story with the words of it in brackets, as they
should be cut. A word is followed by the headword and reading to look up and,
where the entry has several meanings, a few words of the one meant here, which
is then shown first. A word with nothing after it has no entry, and a tilde
begins a note of this app's own. An underscore stands for a space.
"""

import copy

from dictionary import hiragana

PLACED = """
[或=或る:ある 朝=朝:あさ]洞穴
[かあいい=可愛い:かわいい]坊や
[あんな=あんな:あんな:that_sort_of]低い
[とんだ=とんだ:とんだ:terrible め=目:め:experience]にあった
[追いまくられて=追いまくる:おいまくる]
片方[お出し=出す:だす:put_out]」
もの[だ=だ:だ:be;_is って=って:って:says]仰有
[すこうし=少し:すこし]戸
[黄い=黄:き]の
町に[始めて=始めて:はじめて]出て
、[おやおや=おやおや:おやおや]と
って来た[白銅貨=白銅貨:はくどうか]を
[どう=どう:どう:how も=も:も:too しなかった=する:する]もの
も[恐か=恐い:こわい ない=ない:ない:not_ や=や:や:be;_is]
何という[やさしい=優しい:やさしい]
[ねむれ=眠る:ねむる]　[X]
ろう[として=とする:とする:to_try]いる
――[っと]息
、[は]――っと
[駈け廻る=駈け回る:かけまわる]
戸が[一寸=一寸:いっすん]ほど
一、[五月=五月:ごがつ]
[五六=~five_or_six]粒
[一ぺん=一遍:いっぺん]
[ツウと=つうと:つうと]戻
[透とおり=透きとおる:すきとおる]
[はく=吐く:はく:breathe]よ
見て[おいで=おいで:おいで:please]
[大きか=大きい:おおきい ない=ない:ない:not_ や=や:や:be;_is]
僕の[方=方:ほう:one_side]大
[遠めがね=遠眼鏡:とおめがね:telescope]
[ついて行って=ついて行く:ついていく]見よう
[横あるき=横歩き:よこあるき]
[おとのさま=殿様:とのさま]
とって、[いったり=行く:いく]
[ふりつづいた=降り続く:ふりつづく]
[どっと=どっと:どっと:in_a_surge ましていました=増す:ます]
[歩き=歩く:あるく よって=寄る:よる:approach]、そこ
[はりきり=~a_net_stretched_across_a_river_to_catch_fish]という
[はりきり網=~a_net_stretched_across_a_river_to_catch_fish]
びく[を=を:を もって=持つ:もつ]
川から[上り=上がる:あがる:come_up]びく
[ぽんぽん=ぽんぽん:ぽんぽん:one_after_another]なげ
[ポンポン=ぽんぽん:ぽんぽん:tap]
[に=に:に:marks_the_target つッこんで=突っ込む:つっこむ:thrust]
[ぬすと=盗人:ぬすと]狐
まま[はなれません=離れる:はなれる]
[一しょうけんめいに=一生懸命:いっしょうけんめい]
はんの木の[下=下:した]で
髪を[すいて=梳く:すく:comb]
火を[たいて=焚く:たく]
[こわれかけた=壊れる:こわれる]
[ひがん花=彼岸花:ひがんばな]
人々が[通った=通る:とおる:go_past]
[ふみおられて=踏み折る:ふみおる]
[おっ母=おっ母:おっかあ]
道ばた[に=に:に:marks_the_target おいて=置く:おく]
[頬ぺた=頬っぺた:ほっぺた]
[一たい=一体:いったい]だれ
[いわし屋=~sardine_seller]
三[ぼん=本:ほん:counter_for_long]
おいて[かえりました=帰る:かえる]
「[そうそう=そうそう:そうそう:oh,_yes]、
「[ああん]？
[それなり=それなり:それなり]、二人
[言い出しました=言い出す:いいだす]
、[今=今:いま]戸口
[かけよって=駆け寄る:かけよる]
[筒口=~the_mouth_of_a_gun]
おんなじ[こった=こと:こと:thing]
も[でて=出る:でる]いた
それ[あ]そう
できる[さ=さ:さ:indicates_assertion]
さま[がた=方:がた]
髪を[けずって=梳る:けずる]
お[とり=取る:とる]下さい
[ひじょうに=非常に:ひじょうに]
[とりあわせて=取り合わせる:とりあわせる]
[ふう と=と:と:indicates_manner うなって=唸る:うなる]
[とりわけて=取り分け:とりわけ]
[かんかん=カンカン:カンカン:with_a_clang]と
[あの=あの:あの:that;_those]透
[しまって=仕舞う:しまう:put_away]ありました
[そういって=そう言う:そういう]
[なんといって=何と言っても:なんといっても も]見たく
御足の[まわり=周り:まわり:surroundings]
手を[はなす=離す:はなす]と
[のみならず=のみならず:のみならず]
押してく[よう]
腰を起し[たぎり=切り:きり]
[怯ず怯ず=怖ず怖ず:おずおず]
[そら=そら:そら:look!]、そこ
向を[むいた=向く:むく]
[ちゃきちゃき=~the_sound_of_scissors]
ある[たけ=だけ:だけ:as_much_as]の視力
何[が=が:が:indicates_the_subject って=って:って]、
[とも=とも:とも:no_matter]奇体[X]
[からから=からから:からから:laughing]と笑
[もっとも=尤も:もっとも:reasonable]だ
[カンナ=~canna,_a_garden_flower]が咲
[がらんとした=~empty_and_quiet]
[アングル=~Ingres,_the_French_painter]
執拗[かった]
[しかるに=然るに:しかるに]
[ふけて=更ける:ふける]ゆく
ことばを[ついだ=~went_on_speaking]
[からり=からり:からり:completely]と変
[こん度=今度:こんど]
[ふびん=不憫:ふびん]を
寄って[たかって=集る:たかる:to_gather]
お客さん[方=方:がた]、
白い[瀬戸=~glazed_porcelain,_as_from_the_town_of_Seto]
気色を[伺った=窺う:うかがう]
[一時=一時:いちじ:for_a_time]がやがや
[いったいに=一体に:いったいに]
二つ[下=下:した:younger]の
眉の[下=下:した:below]で
[集って=集まる:あつまる]来た
[寒む=寒い:さむい]そう
[曰く=曰く:いわく:..._says]無
"""

QUOTES = ("言", "云", "思", "叫", "呼", "聞", "考", "答", "尋", "申", "呟", "いい", "いっ", "いう", "いわ", "いお",
          "おも", "きき", "きい", "つぶや", "たず", "こた")


def read():
    out = []
    for line in PLACED.strip().splitlines():
        line = line.replace("[X]", "")
        before, _, rest = line.partition("[")
        inside, _, after = rest.partition("]")
        words = []
        for item in inside.split(" "):
            surface, has, answer = item.partition("=")
            if not has:
                words.append((surface, None))
            elif answer.startswith("~"):
                words.append((surface, answer[1:].replace("_", " ")))
            else:
                form, reading, *meant = answer.split(":")
                words.append((surface, (form, reading, meant[0].replace("_", " ") if meant else "")))
        out.append((before, words, after, "".join(surface for surface, _ in words)))
    return out


RULES = read()
used = set()


def at(text, start):
    """The words that begin at this place, if it was corrected by hand."""
    for number, (before, words, after, whole) in enumerate(RULES):
        if text.startswith(whole + after, start) and text[:start].endswith(before):
            used.add(number)
            return words
    return None


def meaning_first(entry, meant):
    """The entry with the meaning that holds these words before the others."""
    for place, sense in enumerate(entry.senses):
        if meant in "; ".join(sense[2]):
            if place == 0:
                return entry
            out = copy.copy(entry)
            out.senses = [sense] + entry.senses[:place] + entry.senses[place + 1 :]
            out.seq = f"{entry.seq}:{place}"
            return out
    return None


def entry(dictionary, form, reading, meant):
    """The entry a correction names. One that is not there stops the build."""
    found = [e for e in dictionary.index.get(form, []) if any(hiragana(r) == hiragana(reading) for r, _, _ in e.kana)]
    if meant:
        found = [e for e in (meaning_first(e, meant) for e in found) if e]
    if not found:
        raise SystemExit(f"no entry for {form} {reading} {meant}")
    return found[0]


def is_quoting(text, start):
    """Whether the と at this place closes what someone says or thinks."""
    after = text[start + 1 :]
    return text[start - 1 : start] in ("」", "』") or (after.startswith(QUOTES) and not after.startswith("いっしょ"))


def unused():
    return [f"{b}[{w}]{a}" for n, (b, _, a, w) in enumerate(RULES) if n not in used]
