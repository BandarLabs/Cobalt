"""Keep progress visible without keeping a second copy of every assertion."""

from collections import deque
import sys
from pathlib import Path

recent = deque(maxlen=70)
count = 0
for line in sys.stdin:
    recent.append(line[:800])
    if " TEST_END:" in line:
        count += 1
        if count % 50 == 0:
            Path("progress").write_text(str(count))
Path("progress").write_text(str(count))
Path("console.log").write_text("".join(recent))
