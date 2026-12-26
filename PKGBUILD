# Maintainer: TarouZirou <zinnnnnnnnnnnn8@gmail.com>
# Contributor: TarouZirou <zinnnnnnnnnnnn8@gmail.com>

pkgname=eco-music
pkgver=0.2.1
pkgrel=1
pkgdesc='YouTube Musicの公開・限定公開再生リストを聴く、省メモリ・サムネイル対応プレーヤー（Rust / egui CPU描画 + mpv IPC）'
arch=('x86_64' 'aarch64')
url='https://github.com/TarouZirou/eco-music'
license=('GPL-3.0-or-later')
depends=(
  'mpv'
  'yt-dlp'
  'curl'             # 再生中動画のサムネイル取得用（本体にTLS/HTTPを常駐させないため）
  'noto-fonts-cjk'   # 日本語UI表示用フォント（mmap読み込み）
  'hicolor-icon-theme'
)
makedepends=('cargo')
optdepends=(
  'deno: yt-dlpのEJSによる署名解決が必要な場合'
)
source=("$pkgname-$pkgver.tar.gz::https://github.com/TarouZirou/eco-music/archive/refs/tags/v$pkgver.tar.gz")
sha256sums=('586217cbf2ce6a4967d541a814322dafd0e637def1229a8e77b557fcab1e375e')

prepare() {
  cd "$pkgname-$pkgver"
  cargo fetch --locked --target "$(rustc -vV | sed -n 's/^host: //p')"
}

build() {
  cd "$pkgname-$pkgver"
  export CARGO_TARGET_DIR=target
  cargo build --frozen --release
}

check() {
  cd "$pkgname-$pkgver"
  export CARGO_TARGET_DIR=target
  cargo test --frozen --release
}

package() {
  cd "$pkgname-$pkgver"
  install -Dm0755 "target/release/$pkgname" -t "$pkgdir/usr/bin/"
  install -Dm0644 dev.sapi.eco-music.desktop -t "$pkgdir/usr/share/applications/"
  install -Dm0644 LICENSE -t "$pkgdir/usr/share/licenses/$pkgname/"
  install -Dm0644 README.md -t "$pkgdir/usr/share/doc/$pkgname/"
}
