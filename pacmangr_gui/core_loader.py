"""Backend loading and shared constants for the pacmangr GTK front-end."""

from __future__ import annotations

import pacmangr_core


def load_core():
    """Return the bundled package backend used by the GTK interface."""
    return pacmangr_core


# The real backend module is exported directly (not proxied): tests and callers
# assign to attributes such as ``CORE.GIT_SOURCE_ROOT``.
CORE = load_core()

APP_ID = "io.github.hei.pacmangr"
MAX_GUI_RESULTS = 250
SORT_CHOICES = (
    ("Relevance", "relevance"),
    ("Name", "name"),
    ("Source", "source"),
    ("Installed first", "installed"),
)


def source_choices(tools) -> list[tuple[str, str]]:
    """Return available search scopes in a predictable desktop-friendly order."""
    choices = [("All sources", "all")]
    known = (
        ("System packages", "pacman", tools.pacman),
        ("AUR · yay", "yay", tools.yay),
        ("AUR · paru", "paru", tools.paru),
        ("Flatpak", "flatpak", tools.flatpak),
        ("APT", "apt", tools.apt_cache),
        ("Snap", "snap", tools.snap),
        ("Git repository", "git", getattr(tools, "git", None)),
        ("GitHub", "github", True),
    )
    choices.extend((label, key) for label, key, path in known if path)
    for manager in tools.extra_managers:
        if "search" in CORE.MANAGER_SPECS.get(manager, {}):
            choices.append((manager.replace("-", " ").title(), manager))
    choices.append(("AppImages", "appimage"))
    return choices
