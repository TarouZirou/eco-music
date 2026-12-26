# Maintainer: TarouZirou <zinnnnnnnnnnnn8@gmail.com>
# Contributor: TarouZirou <zinnnnnnnnnnnn8@gmail.com>

pkgname=eco-music
pkgver=0.3.0
pkgrel=1
pkgdesc='YouTube Musicの公開・限定公開再生リストを聴く、超省メモリ・サムネイル対応レガシーGUIプレーヤー'
arch=('x86_64' 'aarch64')
url='https://github.com/TarouZirou/eco-music'
license=('GPL-3.0-or-later')
depends=(
  'yt-dlp'
  'curl'             # 音声チャンク取得・再生中サムネイル取得用
  'opus'             # インプロセスOpusデコード用（libopus.so.0）
  'alsa-lib'         # 省メモリPCM音声出力用（libasound.so.2）
  'noto-fonts-cjk'   # 日本語UI表示用フォント（mmap読み込み）
  'hicolor-icon-theme'
)
makedepends=('cargo')
optdepends=(
  'deno: yt-dlpのEJSによる署名解決が必要な場合'
  'mpv: libopus未使用環境でのフォールバック再生用'
)
options=('!debug')  # Cargo.tomlのstrip=trueによりバイナリはstrip済み
source=("$pkgname-$pkgver.tar.gz::https://github.com/TarouZirou/eco-music/archive/refs/tags/v$pkgver.tar.gz")
sha256sums=('a0b7518e72e06850cb9efa6497f2b076a6757f53862370e1ea245393455b0489')

prepare() {
  cd "$pkgname-$pkgver"
  export PATH="/usr/bin:$PATH"
  cargo fetch --locked --target "$(rustc -vV | sed -n 's/^host: //p')"
}

build() {
  cd "$pkgname-$pkgver"
  export PATH="/usr/bin:$PATH"
  export CARGO_TARGET_DIR=target
  cargo build --frozen --release
}

check() {
  cd "$pkgname-$pkgver"
  export PATH="/usr/bin:$PATH"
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
