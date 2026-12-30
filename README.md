# Eco Music 0.5.3

YouTube / YouTube Music、Spotify、Apple Music、SoundCloud、Bandcamp などの音楽共有サイト（単曲リンク・アルバム・再生リスト）およびローカル音声ファイル・フォルダに対応した、Linux / macOS / Windows / Android 用の超省メモリ音楽プレーヤーです。
ブラウザエンジン・動画表示を使わず音声再生を主眼に設計しつつ、再生中のアートワーク・サムネイルのみを 1 枚ずつ軽量表示します。
デスクトップ版は Rust と egui で実装し、HiDPI に対応した画面を CPU で描画します。次曲の先読みと再生キューは各 OS で共通です。
Google や各配信サービスの公式クライアントではありません。

iPadOS 17 以降では、YouTube の埋め込みプレーヤーと端末内の音声ファイルを利用できます。対応範囲は [iPad 版の使い方とビルド手順](ios/README.md) を参照してください。

## 機能と範囲

| 項目 | デスクトップ（Linux / macOS / Windows） | Android |
|---|---|---|
| 実装 | Rust（egui + Wayland の `wl_shm` または X11・macOS・Windows の `softbuffer`、ネイティブ HiDPI CPU 描画） | Java / Android標準View |
| 対応音源 | YouTube / YouTube Music / Spotify / Apple Music / SoundCloud / Bandcamp ほか `yt-dlp` 対応サイト全般（単曲・リスト・アルバム）＋ローカルファイル・フォルダ（ドラッグ＆ドロップ対応）＋集合論理演算式 `(A) \| (B)`, `(A) & (B)`, `(A) - (B)`, `(A) ^ (B)` | YouTube / YouTube Music / Spotify（無制限リスト対応）/ Apple Music / SoundCloud / Bandcamp（単曲・リスト・アルバム）＋ローカルファイル・フォルダ（SAF）＋集合論理演算式 `(A) \| (B)`, `(A) & (B)`, `(A) - (B)`, `(A) ^ (B)` |
| 再生エンジン | WebM/Opus は `libopus` で直接デコード、その他は `ffmpeg`。出力は Linux で PipeWire-Pulse/ALSA、macOS で CoreAudio、Windows で WASAPI | Media3 ExoPlayer（映像・字幕トラック無効・ローカル音声直再生対応） |
| 即時再生＆次曲先読み | 音楽リンク貼り付け・ドロップで自動再生。次曲の URL 解決＋先頭 512 KiB（30〜60秒分）をバックグラウンドでプリロードし、次曲切替の読み込み待ちを 0 秒化 | 音楽リンク貼り付け・共有で自動再生。次曲の音声URL先行解決＋スマートYouTube候補スコアリング |
| UI・操作 | 記号トランスポート（`▶` / `\|◀` / `▶❚❚`・`❚❚` / `▶\|` / `■`）、シャッフル記号、4段階リピート記号（No Repeat → Repeat → 1曲リピート → A-B区間リピート）、赤A/青Bマーカー付きシークバー、音量スライダー＆ミュート、PCRE2 正規表現検索、100件ずつ最下層連続スクロールロード、ドット絵アプリアイコン | 記号トランスポート・シャッフル・4段階リピート（No Repeat → Repeat → 1曲 → A-B区間）、赤A/青Bマーカー付きシークバー、音量スライダー＆ミュート、PCRE 正規表現検索、100件ずつ最下層連続スクロールロード、ドット絵アプリアイコン |
| 多言語対応 | 9言語（日本語 / English / 简体中文 / 繁體中文 / 한국어 / Español / Русский / Deutsch / Français） | 9言語（日本語 / English / 简体中文 / 繁體中文 / 한국어 / Español / Русский / Deutsch / Français） |
| サムネイル表示 | 再生中の1曲のみ（最大160×90・約57KiB、ローカルフォルダの `cover.jpg` 等にも対応） | 再生中の1曲のみ（`RGB_565`・約115KiB） |

「重複なし」は各リストエントリーを一巡につき一度再生する意味です。
元リストに同じ曲が複数登録されている場合、その重複は保持します。
リピート時は同じ並びを反復し、再生ボタンを押すと再シャッフルします。
無作為に復元抽出し続ける独立したランダムモードはありません。

Googleログイン、アカウントライブラリの自動同期、非公開リスト、購入済み・会員限定曲、
ライブ配信、自動生成ラジオ、オフライン保存は対象外です。
既存リストを勝手に公開する処理はありません。

## macOS・Windowsで起動

リポジトリ直下で、Rust の安定版（1.95 以上）を使ってビルドします。ローカル再生には `ffmpeg` と曲の長さを取得する `ffprobe` を用意してください。リンクから再生する場合は `yt-dlp` と `curl` も必要です。

正規表現検索には PCRE2 を使います。`pkg-config` でシステムのライブラリが見つからない場合は、Cargo が `pcre2-sys` に付属する C ソースからビルドします。

### macOS

Xcode Command Line Tools と Rust を導入します。Homebrew を使う場合は次の手順で起動できます。

```sh
brew install ffmpeg yt-dlp opus
cargo build --release --locked
./target/release/eco-music
```

`curl` は OS 付属のものを利用できます。外部コマンドは PATH のほか、`/opt/homebrew/bin` と `/usr/local/bin` も検索します。設定と登録リストは `~/Library/Application Support/eco-music/` に保存します。

### Windows

Rust と C++ ビルドツールを用意します。MSVC 版の Rust では Visual Studio Build Tools の「C++ によるデスクトップ開発」、GNU 版では同じアーキテクチャの MinGW-w64（GNU の `dlltool.exe` と `as.exe` を含む）を使います。GNU 版のビルドで LLVM の `dlltool` を混在させると、GUI が起動時に異常終了する場合があります。

`ffmpeg.exe`、`ffprobe.exe`、`yt-dlp.exe`、`curl.exe` を PATH から実行できる状態にし、PowerShell で次を実行します。

```powershell
Get-Command ffmpeg.exe, ffprobe.exe, yt-dlp.exe, curl.exe
cargo build --release --locked
.\target\release\eco-music.exe
```

設定と登録リストは `%APPDATA%\eco-music\` に保存します。日本語などの文字が表示されない場合は、対応する言語のフォントを Windows に追加してください。

### 再生方法

「ローカル」からファイルを選ぶか、ファイルやフォルダをウィンドウにドロップします。起動時に `--play` と音声ファイルやフォルダの絶対パスを渡すこともできます。Windows ではドライブ文字付きパスやローカルの `file:///` URI に対応し、UNC パスは対象外です。

macOS と Windows では `libopus` がなくても WebM/Opus を `ffmpeg` で再生できます。直接デコードを使う場合、macOS では Homebrew などの `libopus.0.dylib`、Windows では実行ファイルと同じディレクトリの `opus.dll`、`libopus-0.dll`、`libopus.dll` のいずれかを読み込みます。`mpv` のフォールバックは Linux と macOS のみです。

## Linuxで起動（Arch Linux）

依存パッケージを導入します。

```sh
sudo pacman -Syu --needed yt-dlp curl opus libpulse alsa-lib ffmpeg pcre2 noto-fonts-cjk
```

ソースから実行する場合（Rust 1.95以上）:

```sh
cargo run --release
# または
cargo build --release
./target/release/eco-music
```

### PKGBUILDでインストール（Arch Linux）

最新の `main` ブランチを取得したうえで、リポジトリ直下で実行します。

```sh
BUILDDIR=/tmp/eco-music-makepkg makepkg -si
```

既に `eco-music-0.5.0-1-x86_64.pkg.tar.zst` が手元にある場合は、`sudo pacman -U eco-music-0.5.0-1-x86_64.pkg.tar.zst` でも導入できます。
アプリケーションメニューの「Eco Music」から起動できます。バイナリは`/usr/bin/eco-music`、
デスクトップエントリは`/usr/share/applications/dev.sapi.eco-music.desktop`に配置されます。

### ビルド済みバイナリで導入（コンパイル不要）

GitHubの[Releases](https://github.com/TarouZirou/eco-music/releases)から
`eco-music-0.2.1-x86_64` を取得し、実行権限を付けて起動します。
依存パッケージ（`yt-dlp` `curl` `opus` `alsa-lib` `noto-fonts-cjk`、フォールバック用に任意で `mpv`）は別途導入してください。

```sh
chmod +x eco-music-0.2.1-x86_64
./eco-music-0.2.1-x86_64
```

コンパイル不要の`eco-music-bin`用PKGBUILDも `eco-music-bin/PKGBUILD` に同梱しています。

更新時は、アプリを終了し、最新の `main` ブランチを取得してから
`eco-music-bin/` で `makepkg -si` を実行してください。
タグ内のパッケージ定義ではなく、公開後にチェックサムを確定した `main` の定義を使用します。
登録済みリストは更新後も保持されます。

### 使い方

1. YouTube Musicで再生リストの共有URLをコピーします。
2. Eco Musicに貼り付けて「リストを取得」を押します。
3. 必要なら「登録」。次回から上部の選択欄で呼び出せます。
4. シャッフル・全曲リピートを指定し「再生」。曲のダブルクリックでその曲を先頭にできます。
5. 聴き続けるときは最小化します。ウィンドウを閉じると再生も終了します。

他のLinuxでもRust、yt-dlp、curl、libopus、ALSA/PulseAudio、CJKフォントがあればビルド・起動できます。
Ubuntu/Debianでは`sudo apt install librust-cargo-dev yt-dlp curl libopus0 libasound2t64 fonts-noto-cjk`相当が必要です（任意で `mpv`）。
古いyt-dlpはYouTubeの変更に追従できないことがあります。

yt-dlpのYouTube抽出には対応するEJSコンポーネント（Deno）が必要な場合があります。
ディストリビューションのyt-dlpパッケージで不足する場合は、専用venvを使用できます。

```sh
python3 -m venv .venv
.venv/bin/pip install -U 'yt-dlp[default]'
PATH="$PWD/.venv/bin:$PATH" cargo run --release
```

登録データは`${XDG_CONFIG_HOME:-~/.config}/eco-music/playlists.json`に保存します。
URLとリスト名のみを永続化し、認証Cookie・音声ファイル・サムネイル画像はディスクへ保存しません。

## Android

Android 8.0（API 26）以上を対象にしたネイティブアプリです。Termuxは不要です。
APKの提供・検証状況は`VALIDATION.md`を確認してください。

1. GitHubの[Releases](https://github.com/TarouZirou/eco-music/releases)から
   最新の `eco-music-0.5.0.apk` を取得し、端末で開いてインストールします。
   提供元の許可を求められたら、使用するインストーラーについて有効にします。
2. アプリで再生リストURLを入力→「取得」→必要なら「登録」→「再生」。
3. YouTube Musicの共有先としてEco Musicを選ぶこともできます。
4. 画面消灯時もサービスが再生を担当します。通知から再生を操作できます。
5. 「停止」はキューと再生を停止します。OSによる強制停止後の自動再開は行いません。

旧バージョン（デバッグ署名の0.1.0）が入っている場合は署名が異なるため、
先にアンインストールしてからインストールしてください。
配布APKは専用鍵で署名しており、以後の更新は上書きインストールできます。

バックグラウンドで停止する場合、端末のアプリ別バッテリー設定でEco Musicの
バックグラウンド実行を許可してください。ColorOSなどの省電力制御による終了は、
通常のForeground Serviceだけでは完全に防止できません。
音声フォーカス管理とイヤホン切断時の一時停止を有効にしています。

### ソースからビルド

Android Studioで`android/`を開くか、JDK 17・Android SDK 35・Build Tools 35.0.0を用意します。

```sh
cd android
./gradlew :app:assembleDebug :app:testDebugUnitTest
```

Gradle Wrapperがない環境では、Gradle 8.11.1で同じタスクを実行できます。
出力：`app/build/outputs/apk/release/app-release-unsigned.apk`（リリースは未署名のため、
Build Toolsの`zipalign`と`apksigner`で配置・署名が必要です）。
ネットワーク上のGoogle Maven / Maven Central / JitPackから依存物を取得します。
依存バージョンは`app/build.gradle`で固定しています。
YouTube側の変更で抽出できなくなった場合、NewPipeExtractorの修正版に更新して再ビルドします。
リリース配布時は自分の署名鍵で署名し、その鍵を保持してください。
同じパッケージ名でも署名鍵が異なるAPKは上書きインストールできません。

## 「省メモリ」と「途切れない」の厳密な範囲

4MiBはアプリ全体のRSS/PSS上限ではありません。
音声デコーダ、抽出ライブラリ、ネットワーク処理、UI、VMなどのメモリは別に必要です。
Androidの4MiBはLoadControlの割り当て目標であり、厳密なプロセスメモリ上限でもありません。
再生リスト取得時は、一時的に追加メモリとCPUを使用します（Linux版は`--lazy-playlist`による1行ずつのストリーミング解析でピークメモリを抑えています）。
曲数上限を撤廃したため、巨大な再生リストを取得した場合は曲数に応じたタイトル文字列のメモリを消費します。
サムネイルは再生中の1曲分のみメモリ上に保持し（Linux: 最大160×90 RGBA 約57KiB、Android: `RGB_565` 約115KiB）、曲切替・停止・非表示時に解放します。

Linux版（Arch Linux / Wayland環境・実測値）の最適化前後比較は `VALIDATION.md` を参照してください。

128kbpsの圧縮音声を90秒先読みするデータ量は約1.44MBです。
4MiBの上限で128kbps音声なら4分以上、256kbpsフォールバック時でも2分以上を先読みできます。
先読みは回線変動への耐性を高めますが、長時間のオフライン・OSによる終了・
YouTubeによるアクセス拒否を解消するものではありません。
曲間の完全なギャップレス再生も保証していません。

## テスト

```sh
cargo test --locked
# macOS・Windows で既定の音声出力と ffmpeg / ffprobe が使える場合
# 無音の WAV・WebM の連続再生と音声デバイスのテストも実行
cargo test --locked -- --include-ignored
cd android
./gradlew :app:testDebugUnitTest
```

実機では、再生→画面消灯→10分待つ、Wi-Fiからモバイル通信へ切り替える、
一時的な通信断、イヤホン切断、通話、最終曲終了、リピート、画面回転を確認してください。

測定例：

```sh
# Linux: UIとmpvの両プロセスを対象にする
ps -C eco-music,mpv -o pid,comm,rss,pcpu
# Android: 起動直後 / 再生中 / 画面消灯後を比較する
adb shell dumpsys meminfo dev.sapi.ecomusic
```

## 参照・ライセンス

- [mpvマニュアル](https://mpv.io/manual/stable/)
- [yt-dlp](https://github.com/yt-dlp/yt-dlp)
- [yt-dlp EJSの設定](https://github.com/yt-dlp/yt-dlp/wiki/EJS)
- [NewPipeExtractor](https://github.com/TeamNewPipe/NewPipeExtractor)
- [Media3バックグラウンド再生](https://developer.android.com/media/media3/session/background-playback)
- [egui / eframe](https://github.com/emilk/egui)

本プロジェクトはGPL-3.0-or-laterです。依存ライブラリのライセンスは`THIRD_PARTY.md`を参照してください。
