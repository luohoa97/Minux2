#!/usr/bin/env python3
# Starts the Meson that `cargo xtask` downloads. It calls this again during a build.

import sys
from pathlib import Path

root = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(root / "target/meson-1.13.1"))

from mesonbuild import mesonmain

sys.exit(mesonmain.main())
