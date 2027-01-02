"""Store a bounded sample without modifying the upstream comparison."""

import base64
import io
import json
import os
from functools import lru_cache
from pathlib import Path

from PIL import Image, ImageChops


@lru_cache(maxsize=1)
def passed():
    path = os.environ.get("SMALT_PRIOR_PASSES")
    if path:
        return set(Path(path).read_text().splitlines())


def record(url, result):
    if result.get("status") != "FAIL":
        return
    prior = passed()
    if prior is not None and url not in prior:
        return
    shots = result.get("extra", {}).get("reftest_screenshots", [])
    if (
        len(shots) != 3
        or not isinstance(shots[0], dict)
        or not isinstance(shots[2], dict)
    ):
        return
    for i in range(4):
        dest = Path(f"sample-{i + 1}")
        try:
            dest.mkdir()
        except FileExistsError:
            continue

        def load(item):
            return Image.open(io.BytesIO(base64.b64decode(item["screenshot"]))).convert(
                "RGB"
            )

        left, right = load(shots[0]), load(shots[2])
        mask = ImageChops.difference(left, right).convert("RGB")
        channels = mask.split()
        mask = ImageChops.lighter(ImageChops.lighter(*channels[:2]), channels[2]).point(
            lambda v: 255 if v else 0
        )
        panel = Image.new("RGB", (2400, 600))
        for n, image in enumerate([left, right, mask]):
            panel.paste(image, (n * 800, 0))
        panel.save(dest / "comparison.png")
        (dest / "test.json").write_text(
            json.dumps(
                dict(
                    test=url,
                    left=shots[0]["url"],
                    right=shots[2]["url"],
                    relation=shots[1],
                )
            )
        )
        break
