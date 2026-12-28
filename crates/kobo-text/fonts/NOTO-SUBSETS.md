# Page view fallback subsets

Sources: Debian fonts-noto-core 20201225-1build1, NotoSans-Regular.ttf and
NotoSansDevanagari-Regular.ttf. Licence: SIL OFL 1.1, LICENSE-Noto.txt.

Original SHA-256 values:

- NotoSans-Regular.ttf: 89c3c497f618fdaa0b2d1e98fef93582f28c71debd2c4a8cdf41f190ced2909d
- NotoSansDevanagari-Regular.ttf: 79a470365ccb210fa3c7d8d8ff2e005ef9d983cfd067f735a0caf7e15070ca9f

The modified fonts are renamed Kobo Page Cyrillic and Kobo Page Devanagari.
All layout features are retained. These fonts supply regular fallback glyphs;
matching bold and italic fallback cuts are not bundled.

Rebuild using fontTools subset with layout_features=['*'], name_IDs=['*']:

- Cyrillic: U+0020-007E, U+0400-052F.
- Devanagari: U+0020-007E, U+0900-097F, U+A8E0-A8FF, U+2000-206F.

After subsetting, replace name IDs 1, 4, 6 and 16 with the new family name.
Name ID 6 has spaces removed and a -Regular suffix. Save as TrueType.
Checksums and sizes can differ across fontTools versions; the checked-in bytes
are the build inputs. Do not regenerate from an arbitrary newer font version.

CJK is intentionally not bundled: the broad Japanese subset costs 13.38 MB.
Callers may install an external face through PageFontSession::add_fallback.

For the bundled Hindi and Russian fixtures, no external face is needed.
The Japanese fixture intentionally exercises the optional fallback path.
A zero skipped-block count alone is not proof of glyph coverage or shaping.

Additional style cuts use the same ranges and naming rules: NotoSans-Bold,
NotoSans-Italic, NotoSans-BoldItalic and NotoSansDevanagari-Bold, from the
same Debian distribution. These are selected by actual weight and slant.
No Devanagari italic is synthesized. Catalog capacity is 16 explicit faces.

Arabic and Hebrew regular are derived from NotoSansArabic-Regular.ttf and
NotoSansHebrew-Regular.ttf in the same Debian distribution. Arabic ranges:
U+0020-007E, U+0600-06FF, U+0750-077F, U+08A0-08FF, U+FB50-FDFF,
U+FE70-FEFF. Hebrew ranges: U+0020-007E, U+0590-05FF, U+FB1D-FB4F.
Modified names are Kobo Page Arabic and Kobo Page Hebrew. These sources have
no italic cuts; none is synthesized.

Arabic bold and Hebrew bold use the same ranges as their regular cuts, from
NotoSansArabic-Bold.ttf and NotoSansHebrew-Bold.ttf, same source distribution.
Renamed families stay Kobo Page Arabic and Kobo Page Hebrew, style Bold.

## Emoji, signs and more scripts (folder `world`)

Fourteen faces for what no other face here has. Licence: SIL OFL 1.1,
`world/OFL.txt`, which also has the copyright notice of each source. The
modified fonts are renamed Cobalt Emoji, Cobalt Text and so on; two of the
sources reserve the name "Source".

Sources: the font files of the Noto project as published by Google Fonts, one
static or variable TrueType file each, taken on 26 December 2026. Their SHA-256
values are in `subset_world.py`, which refuses any other file. `NotoSansSans`
there is the plain Noto Sans.

Rebuild with fontTools 4.25.0 and its brotli module:

    python subset_world.py FOLDER_WITH_THE_SOURCES world

What the script does to each: takes the characters below, pins the variable
ones to weight 400 and width 100, drops hinting, vertical metrics and layout,
the `MATH` table and pair kerning, keeps all other layout features that shaping
needs, renames, and writes WOFF 2. Latin letters are left out of the faces for
one script, as the text around them has its own.

| File | Source | Characters | Plain | Packed | SHA-256 |
|---|---|---|---|---|---|
| CobaltEmoji.woff2 | NotoEmoji | 1489 | 827668 | 459896 | 4e6b63eca3c8b3b0289e1dcd2312a0e199136d546b52cd24bea0c465830fbd3d |
| CobaltEthiopic.woff2 | NotoSansEthiopic | 569 | 107096 | 22060 | 89056d7d298af3270ef5390da9cb98df5d735eacbe46f4cf2fe29b671f9127b7 |
| CobaltHangul.woff2 | NotoSansKR | 11746 | 2713964 | 625216 | fdd085f5a23dcc467028bde4b5842fd5566ea9d8f2b4cd46e9a24b5a0f45657b |
| CobaltHanzi.woff2 | NotoSansTC | 2789 | 989944 | 447096 | 678327d8618bb1c73e18b0a82462e663b80355087a2e3f0808f3e0ee13212ab0 |
| CobaltKhmer.woff2 | NotoSansKhmer | 193 | 73732 | 18032 | 0b3388653db5b60fb836c319356bde548dfacf2536ae0e6642a0f69ab923533a |
| CobaltMaths.woff2 | NotoSansMath | 2319 | 273160 | 116892 | ecfd8da9d88983256e59cf5bb9a74de4ab7d6bb385bd1c84b60cb1cca31eea5f |
| CobaltMyanmar.woff2 | NotoSansMyanmar | 271 | 148064 | 46376 | 0493ef31d2e1855575636fe329b74a230fc8654eff976e685fa3c01c5576d879 |
| CobaltOdia.woff2 | NotoSansOriya | 140 | 132072 | 38932 | 904d6ec122ca73870b1d93f4d795630dba447385dde50b4a38afd6cf48c68c68 |
| CobaltSigns.woff2 | NotoSansSymbols2 | 2058 | 552548 | 196924 | ee5203d121ef0cf701af91cbc2f4cd1ec7e0583b4bf68b93673dc578b72fbc3c |
| CobaltSinhala.woff2 | NotoSansSinhala | 159 | 201056 | 34756 | 3056c54c71fb8fd609ea5c42611e27923345f75a9389adabeca1b9319736e03d |
| CobaltSyriac.woff2 | NotoSansSyriac | 165 | 46524 | 14460 | 1868ab105a4d6fd6289c6b53def6ea708ea5f7d24bf1e18c3b121c31da627b46 |
| CobaltText.woff2 | NotoSansSans | 2869 | 326136 | 121940 | 30f5931abe078abf349bbb753c7ead7092a0fcaa2a5a5694c54a566e2bef5eed |
| CobaltThai.woff2 | NotoSansThai | 137 | 20692 | 9516 | 6ec4e20840c7ee3f6aa727cb4f37bd7519bd566a2979b1b53f8dfc3e2898f932 |
| CobaltTibetan.woff2 | NotoSerifTibetan | 259 | 682536 | 153388 | 422c5667343578aa497ea138c11fb7ccd54e5fb70dee3984768b47fc9979f8bd |
| all | | | 7062956 | 2296404 | |

- Emoji: all the source has. Joined pictures and flags are kept. A flag that is
  not drawn shows its two letters: what turns it into a flag with a question
  mark is taken out. Skin tones are taken out of the text before it is drawn,
  so joins are kept without them. 3,810 of the 3,951 emoji of Unicode 17 are
  one drawing each; 14 single ones are newer than the source.
- Text: Latin, Greek and Cyrillic with their extensions, phonetics, combining
  marks, punctuation, currency, letterlike signs and number forms.
- Hangul: all 11,172 syllables and the parts they are made of, and numbers and
  letters in circles, which books of all of East Asia count with. The 2,350 of
  KS X 1001 alone take 159 kB in place of 616 kB. The old syllables that are
  not in Unicode as one character are not joined.
- Hanzi: the 2,165 characters of the first level of Big5 that Cobalt Han lacks,
  Bopomofo, circled and squared signs and units. Not in it: the rest of the
  second level of Big5 (7,425 characters, 1.4 MB packed), and what is missing
  of the second levels of GB 2312 and JIS X 0208 (1,891 more, 0.39 MB packed).
- Maths and Signs: U+2070 to U+2BFF, mathematical alphabets, Braille, chess,
  cards, tiles and arrows, as far as the sources have them.
- Ethiopic, Khmer, Myanmar, Odia, Sinhala, Syriac, Thai, Tibetan: all of each.

Still without a face: Lao for the most part (the monospace face has 46 of 82
characters and lacks the vowels that stand in front), Thaana, N'Ko, Cherokee,
Canadian syllables, Mongolian and the scripts of small languages beyond them.

The packed form is a third of the plain one. A face is unpacked in memory when
a page first has a letter of it, and stays until the program ends.
