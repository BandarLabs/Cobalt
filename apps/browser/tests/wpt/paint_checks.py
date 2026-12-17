"""Visible paint requirements that test/reference equality alone cannot check."""

from pathlib import Path
from PIL import Image, ImageChops


def painted(test, image):
    name = Path(test).stem
    with Image.open(image) as source:
        rgb = source.convert("RGB")
    colors = dict((color, n) for n, color in rgb.getcolors(rgb.width * rgb.height))

    def box(color):
        mask = ImageChops.difference(rgb, Image.new("RGB", rgb.size, color))
        bands = mask.split()
        unequal = ImageChops.lighter(ImageChops.lighter(*bands[:2]), bands[2])
        return unequal.point([255] + [0] * 255).getbbox()

    red, blue, green = (255, 0, 0), (0, 0, 255), (0, 128, 0)
    if name in {
        "column-balancing-with-span-and-oof-002",
        "column-height-025",
        "abspos-after-spanner-static-pos",
        "nested-inline-abspos-child-with-siblings",
        "position-absolute-center-001",
        "block-size-with-min-or-max-content-7",
        "flex-item-percentage-in-nested-flex-bsize-001",
        "position-absolute-center-006",
        "float-clearance-with-margin-collapse-and-fit-content-and-padding-percentage-004",
        "internal-containing-block-001",
        "multicol-nested-031",
        "multicol-fill-balance-nested-000",
        "position-relative-003",
        "margin-collapse-with-indefinite-block-size-003",
        "grid-with-aspect-ratio-uses-content-box-height-for-track-sizing",
        "multicol-span-all-012",
        "table-has-box-sizing-border-box-001",
        "table-intrinsic-size-002",
        "table-as-item-inflexible-in-column-1",
    }:
        square = box(green)
        return bool(
            square
            and red not in colors
            and colors[green] == 10000
            and square[2] - square[0] == square[3] - square[1] == 100
        )
    if name == "multicol-breaking-002":
        # Each of the three outer fragments contains a pair of text
        # columns, with a full-height magenta rule between them.
        return (colors.get(blue) == 800 and colors.get((255, 0, 255)) == 600
                and all(rgb.crop((x, 8, x + 86, 108)).convert("L").getextrema()[0] < 60
                        for x in (8, 110, 212, 314, 416, 518)))
    if name == "multicol-fill-auto-block-children-002":
        # The overflow column should put blue text outside the main box.
        label = rgb.crop((498, 130, 610, 154))
        return (rgb.getpixel((487, 207)) == blue
                and sum(pixel == blue for pixel in label.getdata()) > 80)
    if name == "box-shadow-inset-without-border-radius":
        black = (0, 0, 0)
        return box(black) == (16, 16, 344, 168) and colors.get(black) == 16480
    if name == "display-contents-svg-elements":
        # The sample has four separate letters beneath the instructions.
        # Reject both the missing glyph and leaked definition text.
        band = rgb.crop((0, 44, 180, 100)).convert("L")
        ink = [band.crop((x, 0, x + 1, band.height)).getextrema()[0] < 170
               for x in range(band.width)]
        return sum(v and not prev for v, prev in zip(ink, [False] + ink)) == 4
    if name == "flexbox-justify-content-wmvert-001":
        return (colors.get((255, 192, 203)) == 18000
                and colors.get((255, 165, 0)) == 18000
                and colors.get((144, 238, 144)) == 5400)
    if name == "flexbox-table-fixup-001":
        return (colors.get((255, 255, 0), 0) > 2000
                and colors.get((144, 238, 144), 0) > 1200)
    if name == "row-group-margin-border-padding":
        # A fallback that stacks cells can give the same wide black bars
        # in both images. Require the compact grid and the heavy borders.
        bounds = box((0, 0, 0))
        return bool(bounds and bounds[2] - bounds[0] < 100
                    and bounds[3] - bounds[1] > 200
                    and 5000 < colors.get((0, 0, 0), 0) < 15000)
    if name == "multicol-scroll-content":
        # The two clipped scroll areas stand 100 pixels apart on both axes.
        bounds = box(green)
        return bool(bounds and bounds[2] - bounds[0] == 200
                    and bounds[3] - bounds[1] == 250
                    and colors[green] == 30000 and red not in colors)
    if name == "flexbox-flex-flow-002":
        return colors.get((128, 128, 128)) == 3840
    if name == "multiline-shrink-to-fit":
        # The final two flex columns overflow a 150px-wide grey float.
        # Count the grey strip below them without including antialiased text.
        yellow = (255, 255, 0)
        bounds = box(yellow)
        if not bounds:
            return False
        y = bounds[3]
        strip = rgb.crop((0, y, rgb.width, y + 5))
        return (colors.get((173, 216, 230)) == 8000
                and colors.get(yellow) == 8000
                and dict((c, n) for n, c in strip.getcolors(4000)).get((170, 170, 170)) == 750)
    if name == "collapsed-border-large-rowgroup-002":
        # Matching cell content alone misses a dropped outer table border.
        cyan = (0, 255, 255)
        bounds = box(cyan)
        if not bounds:
            return False
        x, y, right, bottom = bounds
        return (
            right - x > 16 and bottom - y > 16
            and colors[cyan] == 16 * (right - x + bottom - y - 16)
            and (0, 0, 0) in colors
        )
    if name == "select-4-option-optgroup-display-none":
        # The visible group label must survive display:contents.
        return colors.get(green, 0) > 20 and red not in colors
    if name == "subpixel-collapsed-borders-002":
        return colors.get(green, 0) >= 1000 and red not in colors
    if name in {"absolute-fixed-in-legend", "legend-position-relative",
                "fieldset-border-gap-position-relative"}:
        return colors.get((0, 255, 0), 0) >= 5000 and red not in colors
    if name in {"clone-nowrap-intrinsic-size-bidi", "multicol-span-all-fieldset-002"}:
        return omitted_detail(test, image) is None
    if name.startswith("list-style-position-applies-to-"):
        orange = box((255, 165, 0))
        return bool(orange and rgb.crop(orange).convert("L").getextrema()[0] < 40)
    if name in {"munder-mover-align-accent-true", "munderover-align-accent-false"}:
        # Four stacks of explicitly sized 15px-high mspace boxes.
        return colors.get(blue) == 3000 and colors.get(red) == (
            6000 if name.startswith("munderover") else 3000
        )
    if name == "display-contents-alignment-001":
        item, parent = box(blue), box((128, 0, 128))
        return bool(
            item
            and parent
            and colors[blue] == 10000
            and item[1] + item[3] == parent[1] + parent[3]
        )
    if name == "box-sizing-border-box-003":
        return (
            red not in colors
            and colors.get(blue, 0) > 50000
            and colors.get(green, 0) > 50000
        )
    if name in {"summary-display-grid", "summary-display-inline-grid"}:
        boxes = [
            box(c)
            for c in [
                (102, 255, 153),
                (102, 153, 255),
                (255, 102, 153),
                (153, 255, 102),
                (153, 102, 255),
                (255, 153, 102),
            ]
        ]
        if not all(boxes):
            return False
        return (
            boxes[0][0] < boxes[1][0] < boxes[2][0]
            and boxes[0][1] < boxes[3][1]
            and all(boxes[i][0] == boxes[i + 3][0] for i in range(3))
            and all(boxes[i][1] == boxes[i // 3 * 3][1] for i in range(6))
        )
    if name == "gap-002-rtl":
        return (
            sum(rgb.getpixel((rgb.width // 2, y)) == green for y in range(rgb.height))
            == 40
            and (128, 128, 128) in colors
        )
    if name == "box-shadow-039":
        return (
            sum(colors.get((255, 210, n), 0) for n in (127, 128)) == 11016
            and sum(colors.get((n, n, 255), 0) for n in (127, 128)) == 7776
        )
    if name == "inset-box-shadow-stacking-context-scroll":
        return colors.get(green) == 3300
    if name == "details-display-type-001":
        before, after = box((0, 255, 255)), box((255, 255, 0))
        return bool(before and after and before[0] > after[2] and before[3] < after[1])
    if name == "details-pseudo-elements-003":
        return (
            sum(colors.get((n, n, n), 0) for n in (127, 128)) > 10
            and (0, 0, 0) in colors
            and rgb.crop((0, 30, 110, 46)).convert("L").getextrema()[0] in (127, 128)
        )
    if name == "background-clip_padding-box":
        edges = box(blue)
        if not edges:
            return False
        # A solid top edge would also give the same outer bounds.
        x, y, right, _ = edges
        row = [rgb.getpixel((i, y)) == blue for i in range(x, right)]
        return sum(a != b for a, b in zip(row, row[1:])) > 10
    if name == "flexbox-break-request-vert-002a":
        items = box((173, 216, 230))
        return bool(items and items[2] - items[0] >= 120 and items[3] - items[1] < 200)
    if name == "multicol-rule-nested-balancing-001":
        return (
            colors.get((0, 0, 0)) == 6 * 250 and colors.get((128, 128, 128)) == 3 * 200
        )
    if name == "summary-display-list-item-002":
        words = box((0, 0, 0))
        return bool(words and words[2] - words[0] >= 95)
    if name == "display-flow-root-002":
        return (
            rgb.getpixel((100, 60)) != blue
            and rgb.getpixel((300, 60)) == blue
            and rgb.getpixel((100, 160)) == blue
            and rgb.getpixel((300, 160)) != blue
        )
    if name == "position-relative-root-percentage-top":
        return box(green) == (0, rgb.height // 10, 100, rgb.height // 10 + 100)
    if name == "display-table-cell-on-button":
        buttons = box((239, 239, 239))
        return bool(
            buttons
            and buttons[2] - buttons[0] >= 200
            and rgb.getpixel((170, 25)) == (255, 255, 255)
            and rgb.crop((185, 92, 200, 103)).getcolors() == [(165, (239, 239, 239))]
        )
    if name in {"mpadded-010", "mpadded-011", "mpadded-012", "mpadded-013"}:
        outer, inner = box(blue), box(red)
        offsets = {
            "mpadded-010": (20, 10),
            "mpadded-011": (20, 60),
            "mpadded-012": (10, 55),
            "mpadded-013": (0, 30),
        }
        return bool(
            outer
            and inner
            and colors[red] == 400
            and (inner[0] - outer[0], inner[1] - outer[1]) == offsets[name]
        )
    if name in {
        "mpadded-percentage-001",
        "mspace-children",
        "mspace-percentage-001",
        "space-2",
    } or name.startswith("columnspan-rowspan-"):
        square = box(green)
        return bool(
            square
            and colors[green] == 40000
            and red not in colors
            and square[2] - square[0] == square[3] - square[1] == 200
        )
    if name == "space-3":
        return (
            box(red) == (0, 0, 50, 96)
            and box(green) == (50, 32, 90, 80)
            and box(blue) == (90, 16, 120, 64)
        )
    if name == "op-dict-4":
        # Both operands must have ink on opposite sides of a fraction bar.
        ink = rgb.convert("L").point(lambda x: 255 if x < 200 else 0)
        bounds = ink.getbbox()
        if not bounds:
            return False
        x, y, right, bottom = bounds
        rows = [
            ink.crop((x, i, right, i + 1)).histogram()[255] for i in range(y, bottom)
        ]
        # Require a continuous rule, with glyphs in the central column both above and below it.
        x1, x2 = x + (right - x) * 2 // 5, x + (right - x) * 3 // 5
        return any(
            rows[i] >= (right - x) * 2 // 5
            and ink.crop((x1, y + i, x2, y + i + 1)).getextrema()[0] == 255
            and ink.crop((x1, y, x2, y + i - 2)).getbbox()
            and ink.crop((x1, y + i + 3, x2, bottom)).getbbox()
            for i in range(5, len(rows) - 5)
        )
    if name.startswith("fieldset-content-box-"):
        if name.endswith("-overlap"):
            return colors.get(green) == 2400 and colors.get(blue) == 3600
        if name.endswith("-break"):
            return colors.get(green) == 1400
        if name.endswith("-column-rule"):
            return colors.get(green) == 670
        return colors.get(green) == 1575
    if name == "legend-display-none-rendering":
        return colors.get((0, 255, 0)) == 4096 and red not in colors
    if name == "border-collapse-rowspan-cell":
        border = box(red)
        return bool(
            border
            and 40 < border[2] - border[0] < rgb.width // 2
            and rgb.getpixel((border[2] - 1, (border[1] + border[3]) // 2)) == red
        )
    if name == "flex-order-last-baseline-multiple":
        last = box((144, 238, 144))
        return bool(
            last
            and rgb.crop((last[2], last[1], last[2] + 45, last[3] - 2))
            .convert("L")
            .getextrema()[0]
            < 80
        )
    if name == "position-absolute-semi-replaced-stretch-other":
        # The meter and progress track have a filled portion and an empty portion.
        def filled(x, y):
            band = rgb.crop((x, y, x + 280, y + 10)).convert("L")
            lo, hi = band.getextrema()
            return lo < 180 and hi > 200

        return filled(410, 178) and filled(45, 294)
    if name == "stretch-grid-item-button-overflow":
        # Four consecutive rows of 50px grids with 1px borders and no line gap.
        ink = box((0, 0, 0))
        return bool(
            ink and ink[3] - ink[1] == 208 and colors.get((239, 239, 239), 0) > 20000
        )
    if name == "mo-lspace-rspace-2":
        # The first row contains separate inline expressions, including a
        # blue fraction. The operator background must not fill the math row.
        first = rgb.crop((0, 0, 200, 50))
        return first.getpixel((30, 24)) != red and any(
            b > 160 and r < 64 for _, (r, g, b) in first.getcolors(10000)
        )
    if name == "fieldset-baseline":
        # Both inline fieldsets must sit beside their preceding text.
        mask = rgb.convert("L").point([255] * 128 + [0] * 128)
        left = mask.crop((0, 0, 35, 200))
        rows = [y for y in range(200) if left.crop((0, y, 35, y + 1)).getbbox()]
        return bool(
            rows
            and rows[-1] - rows[0] > 40
            and mask.getbbox()[2] < 300
            and all(mask.crop((35, y, 130, y + 1)).getbbox() for y in rows)
        )
    if name == "fieldset-with-overhanging-legend-on-a-line":
        legend = box(blue)
        return bool(
            legend
            and legend[1] == 0
            and 92 <= legend[2] - legend[0] <= 100
            and rgb.crop((0, 51, 20, 100)).convert("L").getextrema()[0] < 120
        )
    if name == "list-style-position-quirks-mode":
        wrapper = box((0, 128, 128))
        return bool(
            wrapper
            and wrapper[0] > 0
            and rgb.crop((0, wrapper[1], wrapper[0], wrapper[3]))
            .convert("L")
            .getextrema()[0]
            < 60
        )
    return None


def omitted_detail(test, image):
    """Diagnose further shared omissions after checking the required shape."""
    name = Path(test).stem
    if name not in {
        "clone-nowrap-intrinsic-size-bidi",
        "mo-lspace-rspace-2",
        "multicol-span-all-fieldset-002",
    }:
        return None
    with Image.open(image) as source:
        rgb = source.convert("RGB")
    counts = {c: n for n, c in rgb.getcolors(rgb.width * rgb.height)}
    if name == "clone-nowrap-intrinsic-size-bidi":
        if counts.get((255, 255, 0), 0) < 1000 or counts.get((128, 128, 128), 0) < 1000:
            return "Missing yellow backgrounds on bordered bidi fragments"
    if name == "mo-lspace-rspace-2":
        # The star operators are small tokens. A red background covering
        # entire script boxes substantially exceeds the ink of all tokens.
        if not 500 < counts.get((255, 0, 0), 0) <= 5000:
            return "Operator backgrounds are missing or fill script boxes"
    if name == "multicol-span-all-fieldset-002":
        # A black column rule must appear between the first two blocks
        # above the blue outline, then resume in the row below it.
        rows = []
        for y in range(180):
            row = rgb.crop((0, y, 500, y + 1))
            colors = {c: n for n, c in row.getcolors(500)}
            if colors.get((0, 0, 255), 0) > 300:
                rows.append(y)

        def has_rule(start, end):
            for x in range(125, 165):
                if any(
                    rgb.crop((x, y, x + 5, y + 8)).getcolors(1) == [(40, (0, 0, 0))]
                    for y in range(start, end - 7)
                ):
                    return True
            return False

        if len(rows) < 2 or not has_rule(0, rows[0]) or not has_rule(rows[-1] + 1, 180):
            return "Column rules missing above or below the fieldset spanner"
    return None
