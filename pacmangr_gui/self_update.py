"""GUI wrapper for Pacmangr self-update (delegates to pacmangr_core)."""

from __future__ import annotations

from pacmangr_core.self_update import UpdateResult, check_and_apply_update

__all__ = ["UpdateResult", "check_and_apply_update"]
