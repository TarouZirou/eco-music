# 検証記録 — Eco Music 0.5.0

## 0.5.0 最下層連続ロード・A-B 区間リピート・集合論理演算・ドット絵アイコン・Android 版完全同期とリリース APK 検証

- **最下層連続スクロールロード（`src/ui/mod.rs`, `android/.../MainActivity.java`）**:
  - 1 曲ずつの個別取得は `yt-dlp`/HTTP 呼び出しが 100 倍になり負荷・レート制限が悪化するため 100 件バッチを維持しつつ、最下層へ到達して追加読み込みが完了した際は新しい最下層へ自動で進み、続きがある限り次の 100 件も自動で連続ロードするよう改修（ユーザーが上方向へスクロールした時点で即座に連鎖停止）。
- **A-B 区間リピート（始点: 赤 `#EE3232` / 終点: 青 `#3282FF`）（`src/settings.rs`, `src/audio/mod.rs`, `src/ui/{theme,mod}.rs`, `android/.../{AbSeekBarView,PlaybackService,MainActivity}.java`）**:
  - リピートを `Off → All → One → A-B → Off` の 4 段階へ拡張。
  - シークバー上で始点 A（赤）と終点 B（青）を直接設定・ドラッグ移動でき（右クリック／Shift+クリック／マーカー直接ドラッグ／LCD 内赤 A・青 B・× チップボタン）、終点 B 到達時に `yt-dlp` 再解決 0ms で始点 A へ即時ループ。`mpv` フォールバック（`ab-loop-a` / `ab-loop-b`）および Android Media3 ExoPlayer にも対応。
- **リンク入力欄の集合論理演算（`src/expr.rs`, `src/extract.rs`, `src/urls.rs`, `android/.../SetExpr.java`）**:
  - `(リンク1) | (リンク2)`（和集合）、`(リンク1) & (リンク2)`（共通部分）、`(リンク1) - (リンク2)`（差集合）、`(リンク1) ^ (リンク2)`（対称差）、入れ子括弧 `((A | B) & C)` にプレイリスト・単曲・ローカル問わず対応。
  - URL クエリ内の `&`（`?v=abc&list=PL...`）やハイフン `-` は誤分割せず、YouTube ID・完全キー・正規化タイトル＋アーティスト名によるクロスプラットフォーム一致判定（例: YouTube 再生リスト & Spotify 再生リスト）に対応。
- **カスタムドット絵アイコン（`assets/icons/music_icon.png` → Linux / Android 全サイズ最近傍補間）**:
  - ルート直下の `music_icon.png`（16×16）を `assets/icons/music_icon.png` へ整理し、`ffmpeg -vf scale=W:H:flags=neighbor` による完全最近傍補間（グラデーション補間なし）で Linux hicolor アイコン（16〜512px）・ウィンドウ実行時アイコン（64×64）・Android `mipmap-{mdpi..xxxhdpi}` ランチャーアイコンを生成・適用。`PKGBUILD` にも全サイズインストールを反映。
- **Android 版（ソフトウェア版 / APK）完全同期＆リリース APK ビルド**:
  - Android アプリを `v0.2.1` → `v0.5.0`（`versionCode 5`）へ全面刷新し、マルチサイト（YouTube 単曲/リスト・Spotify 無制限 Pathfinder ページング・Apple Music JSON-LD・SoundCloud/Bandcamp・ローカル SAF ファイル/フォルダ）、集合論理演算、100 件最下層連続ロード、PCRE 正規表現検索、赤 A/青 B シークバー＆A-B ループ、4 段階リピート、記号ボタン、音量スライダー、9 言語切替、ドット絵アイコンをすべて適用。
  - `.github/workflows/release-apk.yml` を追加し、最新タグ push 時の APK 自動ビルド・署名・GitHub Release 公開に対応。
- **検証**:
  - Linux `cargo clippy --all-targets --locked --offline -- -D warnings`: 通過（警告 0）。
  - Linux `cargo test --release --locked --offline`: **69 件通過**（集合論理演算パーサ/優先順位/クロスプラットフォーム一致、A-B ループ正規化＆4 段階リピート、最下層連続連鎖ロード、2x HiDPI A-B マーカー実レンダリング目視確認を含む）。
  - Android `./gradlew :app:testReleaseUnitTest :app:lintVitalRelease :app:assembleRelease`: **11 件通過**（`CoreTest` 全通過・Lint 通過）。
  - 配布用リリース APK `eco-music-0.5.0.apk`（5.2 MiB）を `zipalign -p 4` ＋ `apksigner`（APK Signature Scheme v2 / v3）で署名し、`apksigner verify --verbose` 通過を確認。

## 0.4.2 遅延 100 件ページング・PCRE2 正規表現検索の実装と検証記録

- **100 件ずつの段階ロード＆最下層追従スクロール（`src/extract.rs`, `src/ui/mod.rs`）**:
  - YouTube / SoundCloud / Bandcamp（`yt-dlp --playlist-items`）・Spotify（Pathfinder `offset`/`limit=100`）・Apple Music・ローカルフォルダすべてで初回は先頭 100 件のみを高速読み込み（巨大リストでも 1〜3 秒で表示開始）。
  - リスト下部へ到達すると次の 100 件をバックグラウンドで自動取得し、一番下まで進んだ状態で追加ロードされた場合は元の位置にとどまらず新しい最下層へ自動追従。さらに下方向スクロール／ドラッグすることで次の 100 件を連続読み込み可能。
- **PCRE2 正規表現検索（`src/search.rs`, `src/ui/mod.rs`, `src/i18n.rs`）**:
  - `libpcre2-8.so.0` を `dlopen` で動的ロード（追加クレート依存 0・バイナリ肥大 0、`libpcre2-8` 未導入環境のみ POSIX ERE へフォールバック）。
  - 先読み/否定先読み `(?=...)` `(?!...)`・非キャプチャ `(?:...)`・インラインフラグ `(?i)`・`\d`/`\w`/`\b`・後方参照 `\1`・Unicode 特性 `\p{Hiragana}`/`\p{Cyrillic}`/`\p{Hangul}` に完全対応。大文字小文字切替（`Aa`）・クリア（`×`）・一致件数・構文エラー表示・検索結果のみの絞り込み再生・検索中の `+100` 追加読込にも対応。全 9 言語翻訳済み。
- **検証**:
  - `cargo clippy --all-targets --locked --offline -- -D warnings`: 通過（警告 0）。
  - `cargo test --release --locked --offline`: **64 件通過**（PCRE2 先読み/後方参照/Unicode 特性テスト、100 件ページカーソルテスト、最下層追従スクロールテスト、PCRE 検索絞り込み再生テストを含む）。

## 0.4.1 不具合修正・機能追加と実機検証記録

- **Spotify 100 曲上限の解消と別曲誤再生の修正（`src/extract.rs`, `src/audio/resolver.rs`）**:
  - 公開 Embed から匿名トークンを取得し、`api-partner.spotify.com/pathfinder/v2/query` (`fetchPlaylist`, 300 曲/ページ) で 100 曲を超える巨大プレイリストも全件取得するよう改修。実プレイリスト `https://open.spotify.com/playlist/6U7YflqS9WyaJse5H7dyee` で全 810 曲の取得と実再生を確認（曲ごとの再生時間・個別アルバムアートも取得）。
  - Spotify / Apple Music の検索解決を盲目的な `ytsearch1:... audio` から `ytsearch6:` の上位 6 候補スコアリング（曲名語一致・アーティスト名・Topic チャンネル・再生時間近接・未指定 Live/Cover/Remix 減点）へ刷新し、「Four Organs」が別曲ライブ映像へ誤爆する問題を解消。
- **n 番目選択時の次曲順序バグを修正（`src/shuffle.rs`, `src/audio/mod.rs`, `src/ui/mod.rs`）**:
  - シャッフル OFF 時に `[n, 0, 1, ...]` となって 1 曲目へ飛んでいた不具合を修正し、`start_index = n` で元の順序を保持するよう変更（`n` 番目の次は必ず `n + 1` 番目、前へは `n - 1` 番目）。
- **インタラクティブシークバーと高速シーク実装（`src/ui/theme.rs`, `src/ui/mod.rs`, `src/audio/{webm,stream,mod}.rs`）**:
  - LCD 進捗バーをクリック＆ドラッグ対応のシークバーへ刷新（ホバー時の移動先時刻プレビュー＋マーカー表示）。
  - WebM/Opus は HTTP Range 推定オフセット＋WebM Cluster (`0x1F 0x43 0xB6 0x75`) 境界同期で `yt-dlp` 再実行なし高速シーク、ローカル音声・ffmpeg・mpv もシーク対応。
- **多言語翻訳の完全適用（`src/i18n.rs`, `src/ui/mod.rs`）**:
  - 静的 `String` ステータスを動的 `StatusState` 列挙型へ刷新し、再生中・一時停止中・読み込み中・エラー表示・ヘッダ曲数を含め言語切替時に 100% 即時翻訳されるよう修正。
- **実機ライブ検証**:
  - `https://open.spotify.com/playlist/6U7YflqS9WyaJse5H7dyee` で全 810 曲取得＋PID 一致 PipeWire 音声出力（PSS 18.5 MiB）を確認。
  - `cargo clippy --all-targets --locked --offline -- -D warnings`: 通過（警告 0）。
  - `cargo test --release --locked --offline`: **57 件通過**。

## 0.4.0 大型機能追加と実機検証記録

- **ネイティブ HiDPI 鮮明描画（`src/ui/display.rs`, `src/main.rs`）**:
  - `winit` の `wp_viewport` / `buffer_scale` に合わせて `window.inner_size()` の物理ピクセル 1:1 で直接描画するよう移行し、1.5x / 2x 拡大時もドット絵のように粗くならない鮮明な HiDPI 描画を実現（2x 1320×1220 実出力画像を目視検証済み）。
- **マルチサイト・ローカルファイル/フォルダ・単曲リンク即時自動再生（`src/urls.rs`, `src/extract.rs`, `src/audio/resolver.rs`, `src/thumbnail.rs`）**:
  - YouTube / YouTube Music（再生リスト＆単曲）、Spotify（`__NEXT_DATA__` 公開埋込解析による曲・アルバム・プレイリスト）、Apple Music（JSON-LD 公開ページ解析）、SoundCloud / Bandcamp ほか `yt-dlp` 対応 HTTPS サイト全般、およびローカル音声ファイル・フォルダ（ドラッグ＆ドロップ・`zenity`/`kdialog` 選択・フォルダ内 `cover.jpg` 等サムネイル表示）に対応。
  - URL / パスを貼り付けただけ（またはドラッグ＆ドロップ）で即座に読み込み＆自動再生する UX を実装。
- **次曲 0 秒プリロード＆3 段階リピート＆リアルタイム音量制御（`src/audio/{mod,stream}.rs`, `src/settings.rs`）**:
  - 次曲の URL 解決だけでなく**先頭 512 KiB（約 30〜60 秒分の音声データ）までバックグラウンドでプリロード**し、さらに連続再生中は `AudioSink` を再利用することで曲切替時の読み込み待ちを 0 秒化。
  - リピートを `No Repeat` → `Repeat`（全曲）→ `1曲リピート` → `No Repeat` の 3 段階へ拡張。
  - 20ms フレーム単位で即時反映されるリアルタイム音量スライダー＋ミュートトグルを追加し、設定（言語・音量・シャッフル・リピート）を `~/.config/eco-music/settings.json` へ原子的保存。
- **記号ボタン UI ＆ 9 言語対応（`src/ui/theme.rs`, `src/ui/mod.rs`, `src/i18n.rs`）**:
  - 「再生 (`▶`)」「前へ (`|◀`)」「再生/一時停止 (`▶❚❚` / `❚❚`、再生とは別記号)」「次へ (`▶|`)」「停止 (`■`)」「シャッフル（交差矢印）」「リピート（循環矢印 / `1` バッジ付き1曲リピート）」「音量スピーカー」をフォント欠落ゼロのベクタ／ピクセル描画で実装。
  - 日本語・英語・中国語（簡体字・繁体字）・韓国語・スペイン語・ロシア語・ドイツ語・フランス語の 9 言語に完全対応（環境変数から自動判定＋UI から即時切替）。
- **実機ライブ検証（Arch Linux / `niri` 4K 1.5x HiDPI Wayland + PipeWire-Pulse）**:
  - プロセス PID 厳密一致（`pactl list sink-inputs` `application.process.id`）で **ローカル WAV（1秒・RSS 27.5 MiB / PSS 15.0 MiB / CPU 2.8%）**・**YouTube 単曲リンク自動再生（5秒・RSS 25.5 MiB / PSS 14.6 MiB / CPU 1.4%）**・**Spotify 単曲リンク自動再生（7秒・RSS 25.5 MiB / PSS 14.6 MiB / CPU 1.2%）** の全件通過を確認。
  - `cargo clippy --all-targets --locked --offline -- -D warnings`: 通過（警告 0）。
  - `cargo test --release --locked --offline`: **52 件通過**。

## 0.3.1 不具合修正と実機検証記録

- **マウス移動時の画面チラつき修正（`src/ui/display.rs`, `src/main.rs`）**:
  - Wayland `wl_shm` を単一バッファ＋`fallocate(FALLOC_FL_PUNCH_HOLE)` から、コンポジタの `wl_buffer.release` を厳密に守る**遅延ダブルバッファ**へ刷新（未解放バッファへの上書き・黒フラッシュを完全解消）。300ms 無操作後に余剰 2 枚目バッファを破棄して 1 枚運用へ戻す。
  - 描画プリミティブ列の軽量 FNV-1a ハッシュ比較で無変化フレームのラスタライズ・Wayland 提出を丸ごと省略し、40fps ペーシング（25ms）と新規グリフ転送時のみのフォント `MADV_DONTNEED` 解放を実装。
- **無音バグの二重原因を修正（`src/audio/{output,resolver,stream,mod}.rs`）**:
  - 音声出力の優先順を `libpulse-simple.so.0`（PipeWire-Pulse / PulseAudio）最優先・`libasound.so.2`（ALSA）フォールバックへ変更し、デスクトップ標準出力先（HDMI 等）へ確実にルーティングされるよう修正。曲終了時の `sink.drain()` も追加。
  - デュアルスタック環境で `yt-dlp` が IPv6 署名 URL（`ip=...`）を返した際に `curl` が IPv4 で接続して HTTP 403 になる問題を、`ip=` ファミリ判定による `-6`/`-4` 指定と `User-Agent` 転送で解決。
  - 非 WebM/Opus の稀なトラック向けに単発 `ffmpeg` PCM パイプフォールバックを追加。
- **削除済み・非公開動画の除外（`src/extract.rs`, `android/.../Extractor.java`）**:
  - `[Deleted video]` / `[Private video]` / `[Unavailable video]`（大文字小文字・括弧有無・日本語表記含む）および `availability`（`private` / `needs_auth` / `subscriber_only` / `premium_only`）を除外。`yt-dlp --print` は欠損値でも有効 JSON になる `%(field|"")j` 形式へ修正。
- **その他の不具合修正**:
  - 非リピート末尾で「次へ」押下時に最終曲を再再生せず `idle` 終了し、UI 側も `IDLE` 表示・`0:00 / 0:00`・サムネイル解放へ正しく復帰するよう修正。
  - 次曲プリフェッチ実行中の停止・終了時に即時キャンセルされるよう改善（最大 30 秒待機を解消）。
  - URL 入力欄での Enter キー確定によるリスト取得、および 24pt 拡大フォント時の LCD 高さ自動拡張に対応。
- **実機ライブ検証（Arch Linux / `niri` 4K Wayland + PipeWire-Pulse / `PLd2vompxjZN-4pTtxQtipcDQ6JHrgZdUu`）**:
  - `pactl list sink-inputs` にて `eco-music` (`s16le 2ch 48000Hz`, `Corked: no`, `Mute: no`, デフォルト HDMI Sink 116) の実再生を確認。
  - 定常再生時: **RSS 23.24 MiB（平均 24.73 MiB、目標 ≤ 30 MiB 達成） / PSS 14.90 MiB / PrivD 6.09 MiB / 平均 CPU 2.36%（目標 ≤ 20% 達成）**。
  - `cargo clippy --all-targets --locked --offline -- -D warnings`: 通過（警告 0）。
  - `cargo test --release --locked --offline`: **46 件通過**。

## 0.3.0 徹底省メモリ最適化（30 MB 以下・平均 CPU 20% 以下）とリファクタリングの実測記録

### Linux（Arch Linux / 4K Wayland・実再生リスト `PLd2vompxjZN-4pTtxQtipcDQ6JHrgZdUu` 実測比較）

| 指標 | 最適化前 (`eframe wgpu` + 常駐`mpv`) | 1次最適化 (`softbuffer` + 遅延`mpv`) | **最終最適化 (正確`wl_shm` + `MADV_DONTNEED` + インプロセスWebM/Opus)** | 削減率（対最適化前） |
|---|---:|---:|---:|---:|
| リリースバイナリサイズ | 20.0 MiB | 5.67 MiB | **5.74 MiB** | **-71.3%** |
| 待機時合計 RSS | 344.4 MiB | 59.3 MiB | **16.4 MiB** | **-95.2%** |
| 待機時合計 PSS | 191.1 MiB | 22.6 MiB | **9.8 MiB** | **-94.9%** |
| 定常再生時合計 RSS（サムネイル表示中） | ~363.4 MiB | ~129.0 MiB | **22.16 MiB**（目標 ≤ 30 MiB 達成） | **-93.9%** |
| 定常再生時合計 PSS（サムネイル表示中） | ~203.5 MiB | ~64.5 MiB | **14.25 MiB** | **-93.0%** |
| 定常再生時 Private_Dirty | ~112.7 MiB | ~26.6 MiB | **5.63 MiB** | **-95.0%** |
| 定常再生時 平均 CPU 使用率 | ~28%+ | — | **1.67%**（最大 3.0%、目標 ≤ 20% 達成） | — |
| 定常再生時スレッド数 / 子プロセス数 | 28 / 1 (`mpv`) | 10 / 1 (`mpv`) | **5 / 0** | **-82.1%** |

※ リスト全件取得時や曲 URL 解決時の数秒間のみ、単発の `yt-dlp`（Python）子プロセスが一時起動・終了します。定常再生時は子プロセス 0 で **22.16 MiB RSS / 14.25 MiB PSS / 1.67% CPU** を維持します。

主な追加最適化とリファクタリング:
- **インプロセス WebM/Opus 再生エンジン（`src/audio/`）**: 常駐 `mpv` プロセス（約 70 MiB RSS）を廃止し、Pure-Rust EBML/WebM デマルチプレクサ（`src/audio/webm.rs`）＋`libopus.so.0` 動的ロード（`src/audio/opus.rs`、約 0.5 MiB RSS）＋ALSA/PulseAudio 動的出力（`src/audio/output.rs`、約 0.9 MiB RSS）＋HTTP/1.1 Range 512 KiB チャンク先行取得（`src/audio/stream.rs`、上限 1.5 MiB・取得後 `curl` 即終了で常駐 HTTP/TLS 0 B）を実装。次曲 URL 先行解決も搭載。`mpv` IPC（`src/player.rs`）は非 Opus 環境向けフォールバックとして維持。
- **正確サイズ単一 Wayland `wl_shm` とフォント RSS 解放（`src/ui/display.rs`, `src/ui/fonts.rs`）**: `softbuffer` の 2 のべき乗切り上げ・ダブルバッファ・HiDPI 膨張（30.3 MiB）を排し、論理 1x・正確サイズ単一 `wl_shm`（6.6 MiB RSS / 3.3 MiB PSS、最小化時 0 B）へ移行。さらに各フレーム描画後に `mmap` 済みフォントへ `madvise(MADV_DONTNEED)` を実行し、`NotoSansCJK-Regular.ttc` の RSS を 18.8 MiB → **0 KiB** に削減。
- **モジュール分割リファクタリング**: 肥大化していた `src/main.rs` を `src/audio/{mod,webm,opus,output,resolver,stream}.rs` と `src/ui/{mod,fonts,display,sw_render}.rs` へ責務分離し、`src/main.rs` を薄いイベントループエントリポイント（約 230 行）へ整理。
- **ピクセルパーフェクト・レガシー Linux GUI（`src/ui/theme.rs`, `src/ui/mod.rs`）**: 角丸 0・影 0・アニメーション 0・フェザリング 0（`feathering = false`, `round_text_to_pixels = true`）を適用し、GTK1 / Motif / XMMS 風の 1px 整数座標 3D 凸凹ベベル、エッチング無効ボタン、濃紺ヘッダ＆選択バー、96×54 サムネイル凹枠＋LED セグメント進捗バー付き LCD 再生パネル、2 分割凹ステータスバーを実装。`SwRenderer` による実出力画像を目視検証済み。
- **検証**:
  - `cargo clippy --all-targets --locked --offline -- -D warnings`: 通過（警告 0）。
  - `cargo test --release --locked --offline`: **44 件通過**（WebM デマルチプレクサ、Opus 初期化、clen 解析、サムネイル縮小・デコード、CPU ラスタライザ、レガシー GUI 実レンダリング、ヘッドレス UI、mpv IPC プロセス試験を含む）。
  - `eco-music 0.3.0-1`: GitHub `v0.3.0` tarball の SHA-256 検証、`makepkg --noconfirm` による `prepare` / `build` / `check`（44 件通過） / `package` を通過（圧縮 2.59 MiB / インストール容量 5.68 MiB）。`.SRCINFO` を生成済み。
  - ご提示の再生リスト `https://www.youtube.com/playlist?list=PLd2vompxjZN-4pTtxQtipcDQ6JHrgZdUu` で実再生・実サムネイル表示・定常メモリ/CPU を実測確認済み。

## 0.2.1の変更と検証

- Linuxの操作ボタンを画面下部に固定し、長い曲名で一覧の行高が崩れる問題を修正。
- 終了時のIPC待ちを中断し、応答しないmpvと子プロセスを停止。取得処理の終了も待機。
- 登録の選択ずれ、取得中のリスト切り替え、取得タイムアウト、同時保存を修正。
- `cargo test`: 30件通過。最小画面・5000曲・拡大文字でのヘッドレスUI検証を含む。
- `cargo clippy --all-targets -- -D warnings`: 通過。
- `cargo build --release --locked` と `cargo test --release --locked`: 通過（30件）。
- `eco-music-bin 0.2.1-1`: 公開済みReleaseから取得、SHA-256検証、`makepkg --noconfirm` によるパッケージ作成を通過。
- 0.2.1のシステムへのインストールは管理者認証が必要なため未実施。
- 実際の音声再生とネイティブウィンドウを閉じる操作の組み合わせは未検証。
- Android 0.2.1（versionCode 3）: JDK 17・Gradle 8.11.1・AGP 8.9.2・SDK 35で
  `:app:assembleRelease :app:testReleaseUnitTest :app:lintRelease` を実行。
  ビルド成功、単体テスト5件通過、Lintエラー0・警告8。
- リリースAPKは専用署名鍵（RSA 4096）でv2/v3署名し、`apksigner verify` 通過。
  実機でのインストール・音出しは未検証。
- 旧デバッグ署名（0.1.0検証APK）とは署名鍵が異なるため、上書き更新には一度アンインストールが必要。
- 以下のLinuxビルド・インストール記録は0.2.0時点。

## Linux（Rust実装）

| 検証 | 結果 |
|---|---|
| `cargo build --release`（thin LTO） | 通過 |
| `cargo clippy --all-targets -- -D warnings` | 通過 |
| `cargo test`（URL正規化・拒否ケース・シャッフル置換・原子ブックマーク・不正行スキップ・パース無制限5000件・NotFound/タイムアウト/キャンセル・スタブmpv IPC往復と清掃） | 16件通過 |
| GUI起動スモークテスト（mpv未導入環境でエラー文言表示まで） | 通過 |
| mpv・yt-dlp実環境でのEnd-to-End再生 | 未検証（mpv導入後に実施） |
| `makepkg` によるパッケージビルド・インストール | 通過 |
| 実機RSS/PSS・消費電力 | 未測定 |

## Android（Java実装）

| 検証 | 結果 |
|---|---|
| Android Javaコンパイル・DEX・APK生成（0.1.0時点） | 通過 |
| Android単体テスト（0.1.0時点、JUnit 5件） | 通過 |
| APK署名検証（0.1.0時点、apksigner verify v2署名） | 通過 |
| Android Lint（0.1.0時点、エラー0・警告8） | 通過 |
| 0.2.0のJava変更（曲数上限撤廃）の再ビルド | 未検証（Android SDK未整備環境のため、機械的な上限除去のみ） |
| Android端末でのインストール・音出し | 未検証 |
| YouTube実サービスとのEnd-to-End再生 | 未検証 |
| 曲間ギャップ・長時間連続再生・通信切替 | 未検証 |

## 0.2.0の主な変更と修正

- Linux実装をPython/TkからRust（egui UI + mpv IPC）に全面移植した。
- 曲数の上限（旧: リスト先頭2000曲）を撤廃し、再生リスト全件を取得するようにした。
  Linuxはyt-dlp `--flat-playlist` の全件ダンプ、Androidはページ取得ループの上限（100ページ）を除去した。
- 修正した既知の不具合:
  1. バッファ補充終了後もステータス表示が「バッファ補充中…」のまま残る（Linux）→ `paused-for-cache` のfalse時と一時停止解除時にステータスを復帰させるようにした。
  2. ブックマーク1行の不正データで登録済みリスト全体が失われる（Linux）→ 不正行のみ読み飛ばし、有効な行を保持するようにした。
  3. `install-linux.py` のdesktopエントリ書き込み時のバックスラッシュ二重エスケープ（Linux）→ Python実装の廃止に伴い解消。
  4. 終了時にmpvの子プロセス（yt-dlp）が残る可能性（Linux）→ mpvを独立プロセスグループで起動し、終了時にグループごと停止するようにした。
- AndroidはJavaのまま維持し、曲数上限の撤廃と文言更新のみ適用した。

## 提供物

- `PKGBUILD`: Arch Linux用パッケージ定義（`makepkg -si` で導入）。
- 本リポジトリ：Linuxアプリ（Rust）、Androidプロジェクト（Java）、テスト、ライセンス。

Androidビルド環境（0.1.0検証時）: JDK 17、Gradle 8.11.1、Android Gradle Plugin 8.9.2、SDK 35、Build Tools 35.0.0。

APKはデバッグ署名であり、ストア向けリリース署名ではありません。
署名鍵・認証情報はソースアーカイブに含めません。

実機上ではREADMEの検証項目を確認してください。
問題が発生する場合、OSのバージョン・再生リストの公開範囲・停止タイミング・表示されたエラーを記録すると切り分けできます。
