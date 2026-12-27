# Maintainer: TarouZirou <zinnnnnnnnnnnn8@gmail.com>
# Contributor: TarouZirou <zinnnnnnnnnnnn8@gmail.com>

pkgname=eco-music
pkgver=0.4.1
pkgrel=1
pkgdesc='YouTube / Spotify / Apple Music / SoundCloud / Bandcamp・ローカル音声対応の超省メモリ・多言語レガシーGUIプレーヤー'
arch=('x86_64' 'aarch64')
url='https://github.com/TarouZirou/eco-music'
license=('GPL-3.0-or-later')
depends=(
  'yt-dlp'
  'curl'             # 音声チャンク取得・公開メタデータ・再生中サムネイル取得用
  'opus'             # インプロセスOpusデコード用（libopus.so.0）
  'libpulse'         # PipeWire-Pulse / PulseAudio 標準出力先への自動ルーティング（libpulse-simple.so.0）
  'alsa-lib'         # PulseAudio 非稼働環境向け ALSA フォールバック（libasound.so.2）
  'ffmpeg'           # ローカル音声（MP3/FLAC/OGG/WAV/M4A等）および非Opus形式再生用
  'noto-fonts-cjk'   # 日本語・中国語（簡体/繁体）・韓国語UI表示用フォント（mmap読み込み）
  'hicolor-icon-theme'
)
makedepends=('cargo')
optdepends=(
  'deno: yt-dlpのEJSによる署名解決が必要な場合'
  'zenity: ローカルファイル選択ダイアログ用（ドラッグ＆ドロップ・パス直入力は不要）'
  'mpv: libopus未使用環境でのフォールバック再生用'
)
options=('!debug')  # Cargo.tomlのstrip=trueによりバイナリはstrip済み
source=("$pkgname-$pkgver.tar.gz::https://github.com/TarouZirou/eco-music/archive/refs/tags/v$pkgver.tar.gz")
sha256sums=('3fba78ad5b5af0881e21c46120f5a4e8ff10a9bb117781c1e61da69631bae305')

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
