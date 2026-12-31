"""Finds where one figure of an engraving ends, so it can stand on a flat ground.

Usage: python3 figures.py [NAME...], from this folder.

Reads the finished pictures one folder up and writes figures/NAME.png beside
them: black where the figure is, grey for the last few pixels inside its edge,
white everywhere else. Needs numpy and pillow.

OUTLINES holds, for each figure, the picture it is in, a point inside it and a
loose outline drawn by hand. The exact edge is found from the ink: the outline
is filled in from outside until a line of the engraving stops it.
"""
import os
import sys

import numpy as np
from PIL import Image, ImageDraw, ImageFilter

ART = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
RIM = 4

OUTLINES = {
    "turtle": (
        "turtle",
        (1000, 600),
        [
            (726, 84), (771, 70), (818, 56), (901, 54), (943, 72), (979, 60), (1062,
            75), (1048, 133), (1004, 176), (962, 172), (960, 204), (1008, 211), (1093,
            262), (1172, 340), (1220, 436), (1247, 566), (1247, 680), (1225, 829), (985,
            829), (949, 732), (909, 675), (886, 568), (868, 485), (844, 414), (822,
            370), (816, 414), (822, 485), (796, 540), (755, 487), (729, 402), (726,
            305), (757, 277), (830, 282), (850, 248), (805, 228), (737, 204), (737,
            177), (717, 117),
        ],
    ),
    "gryphon": (
        "turtle",
        (330, 650),
        [
            (14, 196), (80, 202), (158, 340), (241, 458), (289, 540), (312, 500), (292,
            366), (300, 366), (360, 450), (439, 427), (512, 433), (553, 488), (506,
            502), (480, 548), (478, 628), (488, 675), (500, 829), (0, 829), (0, 560),
            (20, 470), (10, 330),
        ],
    ),
    "humpty": (
        "humpty",
        (560, 150),
        [
            (364, 200), (373, 127), (417, 66), (497, 37), (582, 44), (667, 97), (739,
            181), (772, 270), (775, 290), (805, 284), (930, 280), (943, 295), (993,
            306), (1045, 316), (1053, 331), (1046, 341), (1016, 344), (1028, 368),
            (1019, 376), (991, 356), (966, 358), (959, 368), (966, 393), (955, 398),
            (927, 361), (921, 351), (842, 359), (796, 364), (781, 383), (807, 372),
            (842, 377), (872, 383), (894, 437), (871, 513), (858, 543), (833, 557),
            (803, 550), (756, 532), (687, 502), (594, 514), (560, 548), (523, 603),
            (459, 585), (424, 528), (400, 570), (371, 643), (326, 687), (284, 642),
            (290, 584), (255, 564), (262, 545), (319, 551), (375, 494), (415, 478),
            (404, 414), (379, 331),
        ],
    ),
    "reader": (
        "train",
        (300, 280),
        [
            (138, 323), (243, 167), (431, 295), (496, 322), (480, 583), (440, 640),
            (534, 624), (598, 672), (612, 760), (735, 937), (700, 962), (640, 930),
            (556, 790), (451, 764), (285, 716), (233, 595), (221, 522), (186, 409),
            (174, 344),
        ],
    ),
    "kings": (
        "chessmen",
        (450, 600),
        [
            (385, 235), (430, 235), (430, 190), (460, 172), (503, 195), (503, 235),
            (545, 243), (540, 300), (548, 350), (556, 330), (556, 255), (590, 238),
            (566, 210), (600, 182), (644, 200), (640, 248), (684, 258), (684, 330),
            (700, 370), (655, 440), (665, 560), (684, 640), (695, 690), (720, 760),
            (730, 900), (705, 934), (335, 934), (345, 900), (296, 830), (284, 780),
            (306, 740), (306, 660), (316, 610), (291, 590), (296, 520), (326, 470),
            (330, 335), (301, 300), (345, 270), (374, 310), (350, 335), (370, 330),
            (372, 280),
        ],
    ),
    "chair": (
        "armchair",
        (600, 300),
        [
            (234, 260), (246, 165), (298, 95), (380, 38), (500, 6), (660, 4), (802, 34),
            (895, 90), (946, 165), (952, 215), (1005, 298), (1020, 420), (1065, 558),
            (1086, 645), (1060, 650), (1046, 710), (998, 770), (1006, 900), (1032,
            1000), (1049, 1050), (1049, 1220), (1047, 1351), (945, 1351), (940, 1196),
            (228, 1186), (210, 1351), (104, 1351), (69, 1190), (99, 1040), (104, 980),
            (194, 900), (154, 770), (124, 690), (134, 615), (230, 590), (330, 586),
            (341, 480), (296, 390), (246, 320),
        ],
    ),
    "rabbit": (
        "rabbit",
        (560, 420),
        [
            (214, 0), (1320, 0), (1320, 585), (925, 585), (880, 642), (877, 690), (889,
            715), (899, 745), (925, 953), (214, 953),
        ],
    ),
    "footmen": (
        "footmen",
        (500, 600),
        [
            (150, 300), (160, 220), (230, 175), (330, 180), (430, 235), (445, 300),
            (420, 400), (455, 380), (500, 440), (705, 425), (715, 340), (800, 300),
            (880, 290), (870, 180), (890, 90), (960, 45), (1010, 80), (1040, 200),
            (1050, 400), (1070, 510), (1090, 650), (1185, 692), (1230, 745), (1268,
            863), (0, 863), (0, 800), (55, 690), (36, 650), (40, 500), (105, 436), (130,
            370),
        ],
    ),
}

# How wide a break in the engraved edge still counts as closed.
GAPS = {"humpty": 5, "reader": 5, "chair": 2, "kings": 2, "footmen": 2}

# Flat tints that lie behind a figure and are no part of it.
BEHIND = {
    "turtle": [(187, 221, 255)],
    "gryphon": [(238, 221, 204)],
    "humpty": [(136, 221, 136), (238, 221, 204)],
    "footmen": [(187, 238, 187)],
    "reader": [(136, 187, 255)],
}


def grown(mask, by):
    image = Image.fromarray((mask * 255).astype("uint8"))
    return np.asarray(image.filter(ImageFilter.MaxFilter(2 * by + 1))) > 0


def flooded(mask, start):
    """What of `mask` is reached from `start` without crossing its edge."""
    image = Image.fromarray((mask * 255).astype("uint8")).copy()
    ImageDraw.floodfill(image, start, 128)
    return np.asarray(image) == 128


def figure(name):
    picture, seed, outline = OUTLINES[name]
    gap = GAPS.get(name, 1)
    image = Image.open(f"{ART}/{picture}.png").convert("RGB")
    pixels = np.asarray(image)
    within = Image.new("L", image.size, 0)
    ImageDraw.Draw(within).polygon(outline, fill=255)
    within = np.asarray(within) > 0
    solid = (pixels.min(2) <= 235) & within
    for tint in BEHIND.get(name, ()):
        solid &= ~(pixels == np.array(tint)).all(2)
    # A figure cut off by the edge of the picture is closed there.
    pad = 20
    drawn = np.pad(solid, pad)
    allowed = np.pad(within, ((0, pad), (pad, pad)), mode="edge")
    allowed = np.pad(allowed, ((pad, 0), (0, 0)))
    drawn[-pad:] = allowed[-pad:]
    drawn[:, :pad] |= allowed[:, :pad] & allowed[:, pad : pad + 1]
    outside = grown(flooded(grown(drawn, gap), (0, 0)), gap)
    kept = ~(outside & ~drawn) & allowed
    kept = flooded(kept, (seed[0] + pad, seed[1] + pad))
    return kept[pad:-pad, pad:-pad]


def write(name):
    kept = figure(name)
    image = Image.fromarray((kept * 255).astype("uint8"))
    inner = np.asarray(image.filter(ImageFilter.MinFilter(2 * RIM + 1))) > 0
    levels = np.where(inner, 0, np.where(kept, 1, 2)).astype("uint8")
    mask = Image.fromarray(levels, "P")
    mask.putpalette([0] * 3 + [128] * 3 + [255] * 3)
    path = f"{ART}/figures/{name}.png"
    mask.save(path, optimize=True, bits=2)
    print(name, mask.size, os.path.getsize(path))


if __name__ == "__main__":
    for name in sys.argv[1:] or OUTLINES:
        write(name)
