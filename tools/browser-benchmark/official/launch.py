"""Use the upstream entry point without installing anything in the WPT checkout."""

import localpaths  # noqa: F401
from wptrunner import wptrunner

if __name__ == "__main__":
    raise SystemExit(wptrunner.main())
