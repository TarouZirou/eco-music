# 検証記録 — Eco Music 0.2.1

この成果物は試作版です。実機再生確認済みの製品版ではありません。

## 徹底省メモリ最適化とサムネイル表示対応の実測記録

### Linux（Arch Linux / Wayland・実測比較）

| 指標 | 最適化前 (`eframe wgpu` + 常駐`mpv`) | 中間比較 (`eframe glow` + 常駐`mpv`) | 最適化後 (CPUソフトウェア描画 + 遅延`mpv` + `mmap`フォント) | 削減率（対ベースライン） |
|---|---:|---:|---:|---:|
| リリースバイナリサイズ | 20.0 MiB | 10.23 MiB | **5.67 MiB** | **-71.6%** |
| UIプロセス RSS（待機時） | 279.5 MiB | 262.8 MiB | **59.3 MiB**（うち30.3 MiBは最小化時解放のWayland SHM） | **-78.8%** |
| UIプロセス PSS（待機時） | 153.3 MiB | 170.3 MiB | **22.6 MiB** | **-85.2%** |
| UIプロセス Private_Dirty | 85.1 MiB | 119.7 MiB | **6.48 MiB** | **-92.4%** |
| UIプロセス Anonymous（heap+anon） | 83.5 MiB | 109.5 MiB | **1.97 MiB** | **-97.6%** |
| 待機時合計 RSS（UI + mpv） | 344.4 MiB | 324.2 MiB | **59.3 MiB**（mpv未起動のため0 MiB） | **-82.8%** |
| 待機時合計 PSS（UI + mpv） | 191.1 MiB | 200.0 MiB | **22.6 MiB** | **-88.2%** |
| 待機時合計 Private_Dirty | 107.8 MiB | 140.5 MiB | **6.48 MiB** | **-94.0%** |
| 待機時スレッド数（合計） | 27 | 23 | **3** | **-88.9%** |
| 待機時 CPU使用率 | 28.0% | 0.0% | **0.0%** | **-100%** |
| 再生中 `mpv` RSS / PSS / PrivD（128kbps Opus） | 83.9 / 50.2 / 27.6 MiB（15スレッド） | — | **69.7 / 41.8 / 20.1 MiB（7スレッド）** | **RSS -16.9% / PrivD -27.2%** |

主な最適化項目:
- **GPUドライバ完全排除**: `eframe` (`wgpu`/`glow`) を廃止し、`egui` + `egui-winit` + `winit` + `softbuffer` + Pure-Rust CPUソフトウェアラスタライザ（`src/sw_render.rs`）へ移行。Nvidia/Mesa/Gallium/LLVM/Vulkan/EGL共有ライブラリ（約150〜200 MiB）の読み込みをゼロ化。最小化（`Occluded`）時はWayland/X11 SHMフレームバッファも即時解放。
- **フォントの `mmap` + `MADV_RANDOM` 化と内蔵フォント除外**: 約19 MiBの`NotoSansCJK-Regular.ttc`をヒープ複製（`std::fs::read`）から読み取り専用共有`mmap`へ変更（Private_Dirty 0 KiB）。`epaint_default_fonts`を無効化し、システム英数フォント優先＋CJKフォールバック構成に変更。フォントアトラス初期幅も最小1024pxに制限。
- **イベント駆動再描画とIPC最適化**: 300ms常時タイマー再描画と`mpv`ライターの50msポーリングを廃止。`time-pos`通知を整数秒単位（最大1Hz）へ間引き、アイドル時CPU 0.0%を達成。
- **`mpv`の遅延起動・停止時終了・未使用スクリプト無効化**: 待機・停止中は`mpv`を起動せず0 MiB。再生時のみ音声専用フラグ（OSC/OSD/stats/console/select/positioning/commands/context-menu/映像/字幕/入力系無効、Opus優先、先読み上限4MiB/後方256KiB）で起動し、停止時に終了＋`malloc_trim(0)`を実行。
- **ストリーミング抽出とコンパクトなデータ構造**: `yt-dlp --lazy-playlist --print` による1行ずつのストリーミング解析で巨大リスト取得時のピークメモリをO(1)化。`Track`は11バイト固定長ID＋`Box<str>`で保持し、シャッフルもインデックス列のみで行う。
- **再生中動画のサムネイル同時表示（Linux / Android）**:
  - Linux: `mpv`の`path`変化に連動し、単発`curl`（HTTPS限定・リダイレクト禁止・512KiB上限・ディスク非保存）＋`zune-jpeg`で最大160×90 RGBA（約57KiB）へ縮小表示。再生中の1枚のみ保持し停止時に即解放。
  - Android: 共有`OkHttpClient`（`ConnectionPool(2, 60s)`）＋`Bitmap.Config.RGB_565`（約115KiB）で再生中サムネイルを表示し、`MediaMetadata`の`artworkUri`も設定。停止・`onStop`時に即解放。`DefaultTrackSelector`で映像・字幕トラックを無効化し、32KiBセグメントの`DefaultAllocator`＋目標バッファ4MiBへ最適化。
- **検証**:
  - `cargo clippy --all-targets --offline -- -D warnings`: 通過（警告0）。
  - `cargo test --release --locked --offline`: 40件通過（サムネイル表示あり最小画面・5000曲・拡大文字UI、CPUラスタライザ、JPEGデコード/縮小、ストリーミング抽出、IPC間引き、プロセス終了検証を含む）。
  - 実ネットワークでの`curl`によるYouTubeサムネイル取得（`i.ytimg.com` `mqdefault.jpg`）および`yt-dlp --flat-playlist --lazy-playlist --print`出力形式を確認済み。
  - Android純Javaコア（`Urls.java` / `QueueOrder.java`）の`javac`コンパイルを確認済み（本環境にAndroid SDK未導入のためAPKビルドは未実施）。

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
