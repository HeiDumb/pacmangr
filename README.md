<p align="center">
  <img src="assets/io.github.hei.pacmangr.png" alt="Pacmangr icon" width="128">
</p>

<h1 align="center">Pacmangr</h1>

<p align="center">
  One fast Rust command for package search, installs, updates, and the familiar GTK desktop app.
</p>

<p align="center"><a href="https://heidumb.github.io/pacmangr/">Visit the Pacmangr project site ↗</a></p>

<p align="center">
  <a href="LICENSE"><img alt="MIT License" src="https://img.shields.io/badge/license-MIT-82b7a5?style=flat-square"></a>
  <img alt="Rust" src="https://img.shields.io/badge/CLI-Rust-cb6b45?style=flat-square">
  <img alt="GTK 4" src="https://img.shields.io/badge/desktop-GTK%204-6a8fbf?style=flat-square">
</p>

<h2 align="center">Screenshots</h2>

<table>
  <tr>
    <td align="center">
      <img src="assets/2027-01-01-215805_hyprshot.png" alt="Pacmangr TUI showing AppImage search results" width="560">
      <br><sub>Browse AppImages in the terminal</sub>
    </td>
    <td align="center">
      <img src="assets/2027-01-01-215921_hyprshot.png" alt="Pacmangr GTK updates screen" width="560">
      <br><sub>Review updates in the desktop app</sub>
    </td>
  </tr>
</table>

Pacmangr brings the package managers already installed on your Linux system
into one terminal interface and command line. The Rust CLI keeps the familiar
`pacmangr` command, and `pacmangr gui` opens the existing Pacmangr GTK app.

## What you can do

- Search packages across detected system and language package managers.
- Install, remove, inspect, and update packages with each manager's own tools.
- Browse installed packages, updates, GitHub projects, the full AppImage catalog,
  and orphans.
- Use the Rust TUI or the GTK desktop interface.
- Preview CLI install, remove, and update commands with `--dry-run`.
- Keep using the original `pacmangr-gui` launcher and desktop entry.

Pacmangr works with tools such as pacman, yay, paru, APT, DNF, Zypper, APK,
XBPS, Flatpak, Snap, Cargo, npm, pip, pipx, RubyGems, Homebrew, and Nix. A
manager appears when its command is installed and available on `PATH`.

## Install

Choose an install method below. Each section opens to show the full steps.

<details>
<summary><strong>Arch Linux with yay</strong></summary>

```sh
yay -S pacmangr
```

</details>

<details>
<summary><strong>Arch Linux with paru</strong></summary>

```sh
paru -S pacmangr
```

</details>

<details>
<summary><strong>Arch Linux from this source checkout</strong></summary>

```sh
git clone https://github.com/HeiDumb/pacmangr.git
cd pacmangr
makepkg -si
```

</details>

<details>
<summary><strong>Debian or Ubuntu</strong></summary>

Rust 1.88 or newer is required. If the Rust packages in your distro repository
are older, install a current stable toolchain with rustup first.

```sh
sudo apt update
sudo apt install cargo rustc build-essential pkg-config libgtk-4-dev \
  python3 python3-gi gir1.2-gtk-4.0 policykit-1 curl git make
git clone https://github.com/HeiDumb/pacmangr.git
cd pacmangr
./scripts/install.sh --user
```

</details>

<details>
<summary><strong>Fedora</strong></summary>

```sh
sudo dnf install cargo rust gcc pkgconf-pkg-config gtk4-devel \
  python3 python3-gobject polkit curl git make
git clone https://github.com/HeiDumb/pacmangr.git
cd pacmangr
./scripts/install.sh --user
```

</details>

<details>
<summary><strong>Other Linux distributions</strong></summary>

Install Rust 1.88 or newer, Cargo, a C compiler, Make, GTK 4, PyGObject, curl,
and a Polkit authentication agent using your distribution's package names. Then run:

```sh
git clone https://github.com/HeiDumb/pacmangr.git
cd pacmangr
./scripts/install.sh --user
```

</details>

The source installer builds Pacmangr and places the command and desktop app
under `~/.local`. For a system-wide source install, run
`sudo ./scripts/install.sh` to install under `/usr/local`.

## Start Pacmangr

```sh
pacmangr             # Rust TUI
pacmangr gui         # GTK desktop app
pacmangr-gui         # GTK desktop app launcher
```

## CLI

```sh
pacmangr managers
pacmangr doctor

pacmangr find firefox
pacmangr installed python
pacmangr info pacman
pacmangr versions firefox

pacmangr install firefox --source pacman --dry-run
pacmangr remove firefox --source pacman --dry-run
pacmangr update flatpak --dry-run

pacmangr install org.mozilla.firefox --source flatpak --yes
pacmangr update --yes
pacmangr cache status
```

`--source` selects one detected manager, for example `pacman`, `yay`,
`flatpak`, or `nix`. `--dry-run` prints commands without starting them.
`-y` and `--yes` pass the manager's non-interactive confirmation flag.
Pip installs accept `--scope venv`, `--scope user`, or `--scope system`.

Run `pacmangr --help` for the full command list. Run `pacmangr search QUERY`
to open the TUI with a search already entered.

## TUI keys

| Key | Action |
| --- | --- |
| `1`–`7` | Switch views |
| `←` / `→` or `Tab` | Move focus between sections |
| Arrow keys | Move through the focused area |
| `F2` or `/` | Edit the search |
| `F3` | Review selected packages |
| `F4` | Choose a package manager |
| `F9` | Filter all, installed, or available packages |
| `F10` | Toggle name-only matching |
| `Space` / `Insert` | Add a row to the selection |
| `Enter` | Install selected packages or open the selected item |
| `Delete` | Remove selected installed packages after review |
| `F5` | Refresh the current view |
| `F6` | Review a full system update |
| `F1` or `?` | Show help |
| `Ctrl+C` or `q` | Quit |

## Build and contribute

```sh
cargo build --release --locked
make check
```

The GTK interface remains the Pacmangr desktop app. Its existing screens and
settings are kept alongside the Rust command line so users can move between
the terminal and desktop interfaces without changing how Pacmangr looks.

## License

Pacmangr is licensed under the [MIT License](LICENSE).

## How Pacmangr works

```mermaid
flowchart TD
    User([You])

    subgraph Interfaces
        CLI["Rust CLI<br/>pacmangr find / install / update"]
        TUI["Rust TUI<br/>pacmangr"]
        GUI["GTK desktop app<br/>pacmangr gui"]
    end

    subgraph Pacmangr
        Rust["Rust search and package operations"]
        Desktop["GTK screens and desktop backend"]
        Cache[("Desktop cache and preferences")]
    end

    subgraph Host system
        Managers["Installed native tools<br/>pacman · yay · apt · flatpak · pip · …"]
        Databases[("Native package databases")]
    end

    User --> CLI
    User --> TUI
    User --> GUI
    CLI --> Rust
    TUI --> Rust
    GUI --> Desktop
    Desktop <--> Cache
    Rust --> Managers
    Desktop --> Managers
    Managers --> Databases
```

### Two ways to use the same app

- `pacmangr` starts the Rust terminal interface. It supports keyboard-driven
  package search, installed packages, updates, GitHub repositories, AppImages,
  orphans, and activity.
- `pacmangr gui` opens the GTK desktop interface. `pacmangr-gui` remains
  available as a direct launcher, and the desktop entry opens this same app.
- Commands such as `pacmangr find`, `install`, `remove`, and `update` are
  designed for scripts and terminal use.

### Finding packages

Pacmangr checks which package-manager commands are installed and available on
`PATH`. It searches those sources and shows where each result comes from. The
`--source` option narrows an operation to one manager, such as `pacman`, `yay`,
`flatpak`, or `nix`. The Rust TUI also lets you filter by installed status and
choose name-only matching.

The AppImages view loads the full AppImageHub feed alongside files found in
common local folders. Press `/` to filter it and search OpenDesktop's community
AppImage listings too. Beeper is included through its official Linux download
source because it is not listed in those catalogs. Downloads go into
`~/Applications`. AppImage publishing has no single universal registry, so this
combines the available catalogs with official direct-download sources when a
publisher provides one.

### Installing, removing, and updating

Pacmangr builds the normal command for the selected manager and runs that
manager. The manager remains responsible for package databases, dependency
resolution, signatures, and system changes. Use `--dry-run` to inspect a CLI
command first. `-y` or `--yes` supplies the manager's non-interactive
confirmation option when supported.

Pip installs can use an isolated virtual environment, the current user's
packages, or system packages. Git repositories and AppImages use dedicated
handling so Pacmangr can track and manage them. Pacmangr does not run build or
install scripts from cloned repositories.

### Permissions and authentication

Package managers may need administrator access for system-wide changes. The
terminal interface runs the selected manager and displays its output. The GTK
app uses graphical Polkit authentication when available. User-scoped Flatpak
and pip operations can avoid system privileges where the manager supports it.

### Cache and saved settings

The Rust TUI keeps search and view data for the current session. The desktop
app also maintains a local SQLite cache at
`~/.cache/pacmangr/pacmangr.sqlite`; `pacmangr cache status` shows its location
and contents, and `pacmangr cache clear` clears that cache. GUI preferences and
theme settings are stored in the user's configuration directory.

### What gets installed

The `pacmangr` executable is the Rust CLI and TUI. The GTK launcher, Python
modules used by the existing desktop interface, icon, and desktop entry are
installed beside it. Arch packages place these under `/usr/lib/pacmangr` and
link the commands from `/usr/bin`. A user-local source install uses
`~/.local/lib/pacmangr` and `~/.local/bin` instead.
