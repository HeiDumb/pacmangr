# pacmangr-rust

A Linux package manager with a Rust TUI and CLI. Its `gui` command launches the
existing GTK desktop interface from the original `pacmangr` project.

## Build and run

You need Rust 1.85 or newer and Cargo. From this directory:

```sh
cargo build --release
./target/release/pacmangr-rust
```

Open the desktop interface with `./target/release/pacmangr-rust gui`.

For a development build, use `cargo run`. Cargo downloads the locked Rust
dependencies on the first build. The `gui` command looks for the original
`pacmangr-gui` launcher beside this project, then on `PATH`; set
`PACMANGR_GUI_LAUNCHER` to select another launcher. Package operations use
supported tools installed on the system and available on `PATH`.

## Package search and management

Search runs against detected package sources. System package managers are
ranked first, followed by Flatpak and Snap, then language registries. Within
each manager, exact, prefix, and containing name matches come first; typo-similar
names and description matches follow. Results from every source are shown,
subject to limits imposed by the source itself. Press `F4` in the TUI or use
the manager selector in the GUI to choose a manager or return to all sources.
The Rust TUI also filters by installed status and can restrict matches to
package names instead of descriptions. Use `F9` to cycle All, Installed, and
Available, and `F10` to toggle name-only matching. The original GUI has its own
source selector and installed-package filters.
Searches are cached by query and selected manager for the current session, and
the search basket keeps selections across queries and source changes.

Supported search and package actions include pacman with the selected `yay` or
`paru` helper, APT, DNF/DNF5/YUM, Zypper, APK, XBPS, eopkg, Gentoo Portage,
PackageKit, Flatpak, Snap, Cargo, pip, Nimble, npm, RubyGems, Homebrew, and Nix.
Only tools found on `PATH` are offered. PyPI's pip search is exact-package
lookup because its registry does not support general `pip search`.

## CLI

Run without arguments to open the TUI. The `gui` command starts the original
GTK interface. Headless commands include:

```text
pacmangr-rust search <query>
pacmangr-rust find <query>
pacmangr-rust install <package> [--source NAME] [--scope user|system|venv] [-y] [--dry-run]
pacmangr-rust remove <package> [--source NAME] [-y] [--dry-run]
pacmangr-rust update [source] [-y] [--dry-run]
pacmangr-rust installed [filter]
pacmangr-rust info <package>
pacmangr-rust versions <package>
pacmangr-rust managers
pacmangr-rust cache status|clear
pacmangr-rust doctor
```

CLI package operations ask before running unless `-y` is passed. `--dry-run`
prints the selected commands without starting them. Search and view caches are
session-only.

## Views

- **Search** — search detected sources, filter by manager with `F4`, and add
  multiple packages to the basket.
- **Updates** — review available updates and choose optional orphan cleanup
  before running a full update.
- **GitHub** — inspect managed checkouts and search or clone repositories.
- **AppImages** — inspect local AppImages, launch them, or search the catalog.
- **Orphans** — review why packages are orphaned and the removal safety notes.
- **Installed** — browse installed packages from detected package managers.
- **Activity** — view package install, removal, and update events from available
  system package logs.

The `gui` command uses the GTK interface maintained in the original `pacmangr`
project. The Rust project does not contain a separate GTK implementation.

## Keys

| Key | Action |
| --- | --- |
| `1`–`7` | Switch view |
| `←` / `→` or `Tab` | Focus sections or package list |
| Arrow keys | Move through the focused area |
| `F2` or `/` | Edit the current search |
| `F3` | Review the search basket |
| `F4` in Search | Choose a package manager |
| `F9` in Search | Cycle all, installed, and available packages |
| `F10` in Search | Show package-name matches only |
| `Space` / `Insert` | Add the selected row / all visible rows to the basket |
| `Delete` in Installed | Remove selected packages after review |
| `Enter` | Install selected packages or activate the current item |
| `F5` | Refresh the current view |
| `F6` | Review a full system update and optional orphan cleanup |
| `F7` / `F8` in GitHub | Fast-forward selected / fetch selected repositories |
| `u` / `U` | Run the current update action / full update |
| `F1` or `?` | Show help |
| `Ctrl+C` or `q` | Quit |

Installs, removals, updates, repository operations, and AppImage downloads run
from both interfaces. Privileged batches use the detected `sudo` or `doas`
command and show live operation output. Press `Esc` during a TUI operation, or
use the original GUI's cancel control, to request cancellation.

Set `PACMANGR_AUR_HELPER=paru` or `PACMANGR_AUR_HELPER=yay` to choose the AUR
helper when both are installed. If unset, yay is preferred and paru is used as
a fallback.
