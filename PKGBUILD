# Maintainer: HeiDumb <rockygehlot31@gmail.com>
pkgname=pacmangr
pkgver=0.5.0
pkgrel=1
pkgdesc="Rust package manager TUI and CLI with the Pacmangr GTK desktop app"
arch=('x86_64' 'aarch64')
url="https://github.com/HeiDumb/pacmangr"
license=('MIT')
depends=('python' 'python-gobject' 'gtk4' 'polkit' 'curl')
makedepends=('cargo' 'git')
optdepends=(
  'pacman: Arch repository package support'
  'yay: AUR package support'
  'paru: alternate AUR package support'
  'flatpak: Flatpak application support'
  'git: managed Git repository fetching and updates'
  'apt: Debian/Ubuntu package support'
  'snapd: Snap package support'
  'cargo: Rust crate support'
  'npm: Node package support'
  'python-pip: Python package support'
  'python-pipx: Python application support'
  'ruby: gem package support'
  'luarocks: Lua package support'
)
source=("git+https://github.com/HeiDumb/pacmangr.git")
sha256sums=('SKIP')

pkgver() {
  cd "$srcdir/pacmangr"
  awk -F '"' '/^version = / { print $2; exit }' Cargo.toml
}

build() {
  cd "$srcdir/pacmangr"
  cargo build --release --locked
}

package() {
  local srcdir_repo="$srcdir/pacmangr"
  local libdir="$pkgdir/usr/lib/pacmangr"

  install -Dm755 "$srcdir_repo/target/release/pacmangr" "$libdir/pacmangr"
  install -Dm755 "$srcdir_repo/pacmangr-gui" "$libdir/pacmangr-gui"
  install -d "$libdir/pacmangr_core" "$libdir/pacmangr_gui"
  install -m644 "$srcdir_repo"/pacmangr_core/*.py "$libdir/pacmangr_core/"
  install -m644 "$srcdir_repo"/pacmangr_gui/*.py "$libdir/pacmangr_gui/"

  install -d "$pkgdir/usr/bin"
  ln -s /usr/lib/pacmangr/pacmangr "$pkgdir/usr/bin/pacmangr"
  ln -s /usr/lib/pacmangr/pacmangr-gui "$pkgdir/usr/bin/pacmangr-gui"

  install -Dm644 "$srcdir_repo/io.github.hei.pacmangr.desktop" \
    "$pkgdir/usr/share/applications/io.github.hei.pacmangr.desktop"
  install -Dm644 "$srcdir_repo/assets/io.github.hei.pacmangr.png" \
    "$pkgdir/usr/share/icons/hicolor/512x512/apps/io.github.hei.pacmangr.png"
  install -Dm644 "$srcdir_repo/assets/pacmangr-exit.png" \
    "$pkgdir/usr/share/pacmangr/assets/pacmangr-exit.png"
  install -Dm644 "$srcdir_repo/LICENSE" \
    "$pkgdir/usr/share/licenses/$pkgname/LICENSE"
}
