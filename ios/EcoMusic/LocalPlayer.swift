import AVFoundation
import Combine
import Foundation

/// ファイルのオープンとオーディオセッションの切り替えを UI から離して直列化する。
private actor AudioOutput {
    private var player: AVAudioPlayer?
    private var scopedURL: URL?
    private var sessionActive = false

    func prepare(_ url: URL?) throws -> AVAudioPlayer {
        try Task.checkCancellation()
        if let url {
            releaseTrack()
            // アプリ内の URL はスコープを取得しなくても開ける。取得した分だけ解放する。
            if url.startAccessingSecurityScopedResource() {
                scopedURL = url
            }
            player = try AVAudioPlayer(contentsOf: url)
        }
        try Task.checkCancellation()
        guard let player else { throw CocoaError(.fileReadUnknown) }
        let session = AVAudioSession.sharedInstance()
        if !sessionActive {
            try session.setCategory(.playback, mode: .default)
        }
        try session.setActive(true)
        sessionActive = true
        try Task.checkCancellation()
        // pause 後のプレーヤーは準備済みで、UI からシークされる場合もある。
        if url != nil && !player.prepareToPlay() { throw CocoaError(.fileReadCorruptFile) }
        return player
    }

    func stop() {
        guard !Task.isCancelled else { return }
        releaseTrack()
        if sessionActive {
            try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
            sessionActive = false
        }
    }

    private func releaseTrack() {
        player?.stop()
        player = nil
        scopedURL?.stopAccessingSecurityScopedResource()
        scopedURL = nil
    }
}

/// 「ファイル」で選んだ URL だけをメモリに保持。音声ファイルは複製しない。
@MainActor
final class LocalPlayer: NSObject, ObservableObject, AVAudioPlayerDelegate {
    @Published private(set) var tracks: [URL] = []
    @Published private(set) var index: Int?
    @Published private(set) var isPlaying = false
    @Published private(set) var position: Double = 0
    @Published private(set) var duration: Double = 0
    @Published private(set) var error: String?

    private let output = AudioOutput()
    private var operation: Task<Void, Never>?
    private var player: AVAudioPlayer?
    private var ticker: Task<Void, Never>?
    private var wantsPlayback = false

    deinit {
        operation?.cancel()
        ticker?.cancel()
        Task { [output] in await output.stop() }
    }

    func load(_ urls: [URL]) {
        stop()
        tracks = urls.filter(\.isFileURL)
        if !tracks.isEmpty {
            play(at: 0)
        } else if !urls.isEmpty {
            error = "端末の音声ファイルを選択してください。"
        }
    }

    func play(at newIndex: Int) {
        guard tracks.indices.contains(newIndex) else { return }
        resetTrack()
        index = newIndex
        resume(url: tracks[newIndex])
    }

    func toggle() {
        if wantsPlayback {
            pause()
        } else if player != nil {
            resume(url: nil)
        } else if index != nil {
            wantsPlayback = true
        } else {
            play(at: 0)
        }
    }

    func pause() {
        wantsPlayback = false
        guard let player else { return }
        ticker?.cancel()
        player.pause()
        position = player.currentTime
        isPlaying = false
    }

    func stop() {
        resetTrack()
        operation = Task { [output] in await output.stop() }
    }

    func previous() {
        play(at: max(0, (index ?? 0) - 1))
    }

    func next() {
        let target = (index ?? -1) + 1
        if tracks.indices.contains(target) {
            play(at: target)
        } else {
            stop()
        }
    }

    func seek(to seconds: Double) {
        guard let player, seconds.isFinite else { return }
        player.currentTime = min(duration, max(0, seconds))
        position = player.currentTime
    }

    private func resume(url: URL?) {
        operation?.cancel()
        wantsPlayback = true
        operation = Task { [weak self, output] in
            do {
                let audio = try await output.prepare(url)
                // 連打・停止・画面切り替え後は、古い読み込みの完了通知を反映しない。
                guard !Task.isCancelled, let self else { return }
                self.player = audio
                audio.delegate = self
                self.duration = audio.duration
                guard self.wantsPlayback else { return }
                guard audio.play() else {
                    self.fail("音声の再生を開始できませんでした。")
                    return
                }
                self.isPlaying = true
                self.startTicker()
            } catch {
                guard !Task.isCancelled else { return }
                self?.fail(error.localizedDescription)
            }
        }
    }

    private func startTicker() {
        ticker?.cancel()
        ticker = Task { [weak self] in
            while !Task.isCancelled {
                do { try await Task.sleep(for: .milliseconds(200)) } catch { return }
                guard let self, let audio = self.player else { return }
                self.position = audio.currentTime
                // 通話などの割り込みでは終了デリゲートが呼ばれない。
                if !audio.isPlaying {
                    self.isPlaying = false
                    self.wantsPlayback = false
                    return
                }
            }
        }
    }

    private func resetTrack() {
        operation?.cancel()
        ticker?.cancel()
        player?.delegate = nil
        player = nil
        wantsPlayback = false
        error = nil
        index = nil
        position = 0
        duration = 0
        isPlaying = false
    }

    private func fail(_ message: String) {
        stop()
        error = message
    }

    func audioPlayerDidFinishPlaying(_ player: AVAudioPlayer, successfully flag: Bool) {
        guard self.player === player else { return }
        if flag {
            next()
        } else {
            fail("音声の再生が途中で終了しました。")
        }
    }

    func audioPlayerDecodeErrorDidOccur(_ player: AVAudioPlayer, error: Error?) {
        guard self.player === player else { return }
        fail(error?.localizedDescription ?? "音声をデコードできませんでした。")
    }
}
