# Maintainer: HeiDumb <rockygehlot31@gmail.com>
pkgname=pacmangr
pkgver=0.4
pkgrel=1
pkgdesc="Unified terminal and GTK interface for native package managers"
arch=('any')
url="https://github.com/HeiDumb/pacmangr"
license=('MIT')
depends=('python' 'python-gobject' 'gtk4' 'polkit')
optdepends=(
  'pacman: Arch repository package support'
  'yay: AUR package support'
  'paru: alternate AUR package support'
  'pacseek: interactive Arch package lookup'
  'downgrade: Arch package version history and downgrade support'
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

source=("pacmangr-${pkgver}.tar.gz::https://github.com/HeiDumb/pacmangr/archive/refs/tags/v${pkgver}.tar.gz")
sha256sums=('1b65411d5c75822a48aa9902c602c7be95e92ace5d0361d0542150c46fca94c6')

package() {
  local srcdir_repo="$srcdir/pacmangr-$pkgver"

  local libdir="$pkgdir/usr/lib/pacmangr"

  # the launchers find their modules next to their real path, so the code
  # goes in /usr/lib and /usr/bin only gets symlinks
  install -Dm755 "$srcdir_repo/pacmangr" "$libdir/pacmangr"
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
