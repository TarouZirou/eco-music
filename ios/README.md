# Eco Music for iPad

iPadOS 17 以降を対象にした日本語の SwiftUI アプリです。縦向きでは上部の「ライブラリ」から保存済みリンクとキューを開けます。横向きなど幅の広いウィンドウでは左側に一覧が表示されます。

## 再生する

- **YouTube**　動画や再生リストの共有リンクを貼り付け、▶ をタップします。YouTube Music、短縮リンク、Shorts も受け付けます。動画とリストの両方の ID を含むリンクでは、指定された動画を開きます。リスト全体を再生するには `/playlist?list=…` の共有リンクを使います。
- **保存したリンク**　プレーヤーの下のしおりをタップして、好きな名前で登録できます。同じリンクに別名を付けると名前が更新されます。正規化した URL と名前を端末のアプリ設定に保存します。
- **端末内の音声**　「ファイルを開く」で対応する音声ファイルを複数選ぶと、先頭から順に再生します。一時停止、前後の曲への移動、シーク、停止に対応します。キューは起動中のみ有効です。ファイルの複製や外部へのアップロードは行いません。クラウド上のファイルを選ぶと、ファイルプロバイダがダウンロードする場合があります。

YouTube の再生には [IFrame Player API](https://developers.google.com/youtube/iframe_api_reference) を使います。リンクを開いた時に WebKit から YouTube に接続し、[アプリ識別用の Referer](https://developers.google.com/youtube/terms/required-minimum-functionality) に Bundle ID を使います。自動再生がブロックされた場合は、動画内の再生ボタンを押してください。埋め込みが許可されていない場合は、プレーヤー下の「YouTube」から元のページを開けます。

動画は映像付きで表示します。音声の抽出、オフライン保存、アカウント連携、バックグラウンド再生には対応していません。デスクトップの省メモリ性能や先読みの数値は iPad 版には適用されません。

## 実機でビルドする

1. Xcode で `ios/EcoMusic.xcodeproj` を開き、`EcoMusic` スキームを選択します。
2. Signing & Capabilities で開発用の Team を選択します。必要に応じてアプリとテストの Bundle Identifier を自身のものに変更します。
3. 接続した iPad を実行先に選び、Run します。外部コマンドや API キーは不要です。

共有プロジェクトを同梱しています。構成を変更する場合は `ios/project.yml` を編集し、`ios/` で `xcodegen generate` を実行してください。プロジェクト生成には XcodeGen 2.49.1 を使用しました。

## テスト

`EcoMusic` スキームで Product → Test を実行します。リンク解析、不正入力、保存と復元、無音 WAV を使った端末内の連続再生を確認します。このテストで YouTube への通信は行いません。

コマンドラインで署名不要のシミュレータ向けビルドを確認する場合は、リポジトリのルートから次を実行します。

```sh
xcodebuild -project ios/EcoMusic.xcodeproj -scheme EcoMusic \
  -destination 'generic/platform=iOS Simulator' CODE_SIGNING_ALLOWED=NO build
```

YouTube の実再生を確認する場合は、埋め込み可能な短い公開動画の URL を貼り付けてください。Xcode の Run 引数に `--play` と URL を別々に指定して起動することもできます。Debug ビルドでこの引数を使うと、コンソールに再生状態と再生位置が出ます。動画の最後まで再生位置が進み、終了状態（`state 0`）になることを確認します。
