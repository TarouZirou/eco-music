import SwiftUI
import WebKit

/// WebKit は YouTube のリンクを開いた時だけ作成する。
struct YouTubePlayer: UIViewRepresentable {
    let link: YouTubeLink
    let active: Bool
    @Binding var status: String

    // ローカル HTML からの埋め込みでも、アプリの識別子を Referer として送る。
    private static let origin = URL(string: "https://" + Bundle.main.bundleIdentifier!.lowercased())!

    func makeCoordinator() -> Coordinator { Coordinator(status: $status) }

    func makeUIView(context: Context) -> WKWebView {
        let configuration = WKWebViewConfiguration()
        configuration.websiteDataStore = .nonPersistent()
        configuration.allowsInlineMediaPlayback = true
        configuration.allowsPictureInPictureMediaPlayback = false
        configuration.mediaTypesRequiringUserActionForPlayback = []
        configuration.userContentController.add(context.coordinator, name: "eco")
        let view = WKWebView(frame: .zero, configuration: configuration)
        view.scrollView.isScrollEnabled = false
        view.navigationDelegate = context.coordinator
        view.uiDelegate = context.coordinator
        view.isOpaque = false
        view.backgroundColor = .black
        view.loadHTMLString(page, baseURL: Self.origin)
        return view
    }

    func updateUIView(_ view: WKWebView, context: Context) {
        // バックグラウンド再生は端末内の音声だけ。非表示中の読み込み完了・再開も止める。
        guard context.coordinator.playbackEnabled != active else { return }
        context.coordinator.playbackEnabled = active
        if !active { view.pauseAllMediaPlayback() }
        view.setAllMediaPlaybackSuspended(!active)
    }

    static func dismantleUIView(_ view: WKWebView, coordinator: Coordinator) {
        view.configuration.userContentController.removeScriptMessageHandler(forName: "eco")
        view.pauseAllMediaPlayback()
        view.stopLoading()
        view.navigationDelegate = nil
        view.uiDelegate = nil
    }

    private var page: String {
        let source: String
        // リンクの ID は YouTubeLink が検証した英数字と '-'、'_' だけ。
        switch link {
        case .video(let id): source = "options.videoId = '\(id)';"
        case .playlist(let id):
            source = "options.playerVars.listType = 'playlist'; options.playerVars.list = '\(id)';"
        }
        #if DEBUG
        let reportTime = CommandLine.arguments.contains("--play")
        #else
        let reportTime = false
        #endif
        return """
        <!doctype html>
        <meta name="viewport" content="width=device-width,initial-scale=1">
        <meta name="referrer" content="strict-origin-when-cross-origin">
        <style>html,body,#player{margin:0;width:100%;height:100%;border:0;background:black;display:block}</style>
        <div id="player"></div>
        <script>
        let player, clock;
        const send = (event, value = 0) => window.webkit.messageHandlers.eco.postMessage({event,value});
        const timeout = setTimeout(() => send('timeout'), 20000);
        function onYouTubeIframeAPIReady() {
          const options = {
            width: '100%', height: '100%',
            playerVars: { playsinline: 1, controls: 1, origin: '\(Self.origin.absoluteString)' },
            events: {
              onReady(e) {
                clearTimeout(timeout);
                send('ready');
                if (document.visibilityState === 'visible') e.target.playVideo();
              },
              onAutoplayBlocked() { send('blocked'); },
              onError(e) { clearTimeout(timeout); clearInterval(clock); send('error', e.data); },
              onStateChange(e) {
                clearInterval(clock);
                send('state', e.data);
                if (\(reportTime) && e.data === 1) {
                  clock = setInterval(() => {
                    send('time', Math.floor(e.target.getCurrentTime()));
                  }, 1000);
                }
              }
            }
          };
          \(source)
          player = new YT.Player('player', options);
        }
        document.addEventListener('visibilitychange', () => {
          if (document.hidden && player && player.pauseVideo) player.pauseVideo();
        });
        </script>
        <script src="https://www.youtube.com/iframe_api"></script>
        """
    }

    final class Coordinator: NSObject, WKScriptMessageHandler, WKNavigationDelegate, WKUIDelegate {
        @Binding var status: String
        var playbackEnabled: Bool?
        init(status: Binding<String>) { _status = status }

        func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
            guard message.frameInfo.isMainFrame,
                  let body = message.body as? [String: Any],
                  let event = body["event"] as? String,
                  let value = body["value"] as? Int else { return }
            #if DEBUG
            if CommandLine.arguments.contains("--play") {
                print("EcoMusic YouTube \(event) \(value)")
            }
            #endif
            switch event {
            case "ready", "blocked": status = "動画内の再生ボタンから開始できます"
            case "state" where value == 1: status = "再生中"
            case "state" where value == 2: status = "一時停止中"
            case "state" where value == 3: status = "読み込み中…"
            case "state" where value == 0: status = "再生終了"
            case "timeout": status = "接続できません。通信環境を確認してください。"
            case "error" where value == 101 || value == 150:
                status = "埋め込みが許可されていません。YouTubeで開いてください。"
            case "error": status = "YouTubeで再生できませんでした（\(value)）"
            default: break
            }
        }

        private func openExternal(_ action: WKNavigationAction) {
            guard action.navigationType == .linkActivated, let url = action.request.url,
                  url.scheme == "https" else { return }
            UIApplication.shared.open(url)
        }

        func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction,
                     decisionHandler: @escaping (WKNavigationActionPolicy) -> Void) {
            if action.targetFrame?.isMainFrame == true, let url = action.request.url,
               url != YouTubePlayer.origin, url.absoluteString != "about:blank",
               url.absoluteString != YouTubePlayer.origin.absoluteString + "/" {
                openExternal(action)
                decisionHandler(.cancel)
                return
            }
            decisionHandler(.allow)
        }

        func webView(_ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration,
                     for action: WKNavigationAction, windowFeatures: WKWindowFeatures) -> WKWebView? {
            openExternal(action)
            return nil
        }

        func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
            status = "プレーヤーが停止しました。再読み込みしてください。"
        }
    }
}
