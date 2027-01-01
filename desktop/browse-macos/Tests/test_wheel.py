#!/usr/bin/env python3
"""Run python3 test_wheel.py CHECKS_APP BROWSE_ENGINE on a Mac."""
from pathlib import Path
import re
import sys
import time

from check_window import example_window


def check(program, engine):
    with example_window(program, engine) as (ask, expect):
        ask("size 720 510")
        ask("wait 500")

        def position(page, inner=None):
            # Check the native clip and the engine's view of the same scroll.
            expression = "scrollY"
            if inner is not None:
                expression += ",document.getElementById('box').scrollTop"
            deadline = time.monotonic() + 5
            while time.monotonic() < deadline:
                ask("wait 50")
                state = ask("state")
                top = int(re.search(r" top=(\d+)", state)[1])
                values = ask(f"js [{expression}].join(',')")
                if page is None:
                    if top > 0 and values == str(top):
                        return top
                elif top == page and values == (str(page) if inner is None else f"{page},{inner}"):
                    return top
            raise AssertionError(f"expected page={page}, box={inner}, got {state}, DOM={values}")

        # Repeat the journey's wheel check in both directions, with no keys.
        position(0)
        expect("wheel 130 170 95 16", "worst")
        down = position(None)
        expect("wheel 130 170 -95 16", "worst")
        position(0)
        print(f"PASS wheel moved the page 0 → {down} → 0")

        # Replace only the in-memory test document. The box still covers
        # (130,170) after the first turn has moved the page by 95 points.
        expect("js document.head.innerHTML='';document.body.innerHTML='"
               "<style>*{margin:0;padding:0}body{height:2500px}</style>"
               "<div id=box style=\"overflow:scroll;width:300px;height:300px\">"
               "<div style=\"height:1200px\">Inner</div></div>';true", "true")
        ask("wait 500")
        position(0, 0)
        # Change targets within the same 250 ms mouse-wheel burst.
        expect("wheel 500 170 95 1", "worst")
        expect("wheel 130 170 95 1", "worst")
        position(95, 95)
        expect("wheel 130 170 -95 1", "worst")
        position(95, 0)
        expect("wheel 500 170 -95 1", "worst")
        position(0, 0)
        print("PASS moving the pointer between turns scrolls the intended box")

        # Moving content under a stationary pointer must leave
        # the burst on its original target as the box comes into view.
        expect("js document.getElementById('box').style.marginTop='220px';true", "true")
        ask("wait 500")
        expect("js document.getElementById('box').getBoundingClientRect().top", "220")
        expect("wheel 130 170 95 2", "worst")
        position(190, 0)
        print("PASS the page keeps scrolling under a stationary pointer")


if __name__ == "__main__":
    if len(sys.argv) != 3:
        raise SystemExit(__doc__)
    check(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve())
