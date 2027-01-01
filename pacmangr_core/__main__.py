"""Internal compatibility entry point used by the native Pacmangr binary."""

from __future__ import annotations

import sys

from .cli import run_cli


if __name__ == "__main__":
    run_cli(["pacmangr", *sys.argv[1:]])
