"""CLI entrypoint for `pacmangr self-update`."""

from __future__ import annotations

from . import constants
from .self_update import check_and_apply_update


def run_self_update() -> int:
    result = check_and_apply_update()
    short = result.commit[:8] if result.commit else ""
    if result.status == "updated":
        print(f"Updated Pacmangr to {short}. Restart pacmangr to use the new version.")
        return 0
    if result.status == "current":
        ver = f" {constants.VERSION}" if getattr(constants, "VERSION", "") else ""
        print(f"Pacmangr{ver} is up to date ({short}).")
        return 0
    if result.status == "unsupported":
        print(result.detail or "Self-update is not supported for this installation.")
        print("If you installed via pacman, update with: sudo pacman -Syu pacmangr")
        return 2
    if result.status == "local_changes":
        print(result.detail)
        return 2
    print(result.detail or "Could not update Pacmangr.")
    return 1
