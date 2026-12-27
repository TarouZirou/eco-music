import AVFoundation
import XCTest
@testable import EcoMusic

final class LocalPlayerTests: XCTestCase {
    func testAppDeclaresAudioBackgroundMode() throws {
        let modes = try XCTUnwrap(Bundle.main.object(forInfoDictionaryKey: "UIBackgroundModes") as? [String])
        XCTAssertEqual(modes, ["audio"])
    }

    /// 1秒の無音 PCM をテスト専用の WAV に書き出す。
    private func silentWAV(in directory: URL, name: String) throws -> URL {
        let url = directory.appendingPathComponent(name)
        let format = try XCTUnwrap(AVAudioFormat(standardFormatWithSampleRate: 44_100, channels: 1))
        let buffer = try XCTUnwrap(AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 44_100))
        buffer.frameLength = buffer.frameCapacity
        let samples = try XCTUnwrap(buffer.floatChannelData?[0])
        samples.update(repeating: 0, count: Int(buffer.frameLength))
        let file = try AVAudioFile(forWriting: url, settings: [
            AVFormatIDKey: kAudioFormatLinearPCM,
            AVSampleRateKey: format.sampleRate,
            AVNumberOfChannelsKey: 1,
            AVLinearPCMBitDepthKey: 16,
            AVLinearPCMIsFloatKey: false,
            AVLinearPCMIsBigEndianKey: false,
            AVLinearPCMIsNonInterleaved: false
        ])
        try file.write(from: buffer)
        return url
    }

    @MainActor
    private func waitUntil(_ condition: () -> Bool) async throws {
        let deadline = ContinuousClock.now + .seconds(10)
        while !condition() && ContinuousClock.now < deadline {
            try await Task.sleep(for: .milliseconds(20))
        }
        XCTAssertTrue(condition(), "音声処理が時間内に完了しませんでした")
    }

    @MainActor
    func testSilentWAVQueueOnDevice() async throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: false)
        defer { try? FileManager.default.removeItem(at: directory) }
        let first = try silentWAV(in: directory, name: "01 無音.wav")
        let second = try silentWAV(in: directory, name: "02 無音.wav")
        let player = LocalPlayer()
        defer { player.stop() }

        player.load([first, second])
        try await waitUntil { player.isPlaying || player.error != nil }
        XCTAssertNil(player.error)
        XCTAssertEqual(player.index, 0)
        XCTAssertTrue(player.isPlaying)
        XCTAssertEqual(player.duration, 1, accuracy: 0.01)
        player.pause()
        XCTAssertFalse(player.isPlaying)
        player.seek(to: 0.4)
        XCTAssertEqual(player.position, 0.4, accuracy: 0.02)
        player.toggle()
        try await waitUntil { player.isPlaying || player.error != nil }
        XCTAssertTrue(player.isPlaying)
        player.next()
        XCTAssertEqual(player.index, 1)
        player.previous()
        XCTAssertEqual(player.index, 0)

        let deadline = ContinuousClock.now + .seconds(10)
        var advanced = false
        var sawProgress = false
        while player.index != nil && ContinuousClock.now < deadline {
            try await Task.sleep(for: .milliseconds(50))
            if player.index == 1 { advanced = true }
            if player.position > 0.1 { sawProgress = true }
        }
        XCTAssertTrue(sawProgress)
        XCTAssertTrue(advanced)
        XCTAssertNil(player.error)
        XCTAssertNil(player.index)
        XCTAssertFalse(player.isPlaying)
        XCTAssertEqual(player.tracks, [first, second])

        player.play(at: 1)
        try await waitUntil { player.isPlaying || player.error != nil }
        XCTAssertTrue(player.isPlaying)
        // 停止後に前の読み込みが完了しても再生が復活しない。
        player.play(at: 0)
        player.play(at: 1)
        player.stop()
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertNil(player.error)
        XCTAssertNil(player.index)
        XCTAssertFalse(player.isPlaying)
        XCTAssertEqual(player.position, 0)
        XCTAssertEqual(player.duration, 0)
        XCTAssertEqual(player.tracks, [first, second])
    }

    @MainActor
    func testInvalidSourceDoesNotStartPlayback() async throws {
        let player = LocalPlayer()
        player.load([try XCTUnwrap(URL(string: "https://example.invalid/audio.wav"))])
        XCTAssertTrue(player.tracks.isEmpty)
        XCTAssertNotNil(player.error)
        player.load([FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)])
        try await waitUntil { player.error != nil }
        XCTAssertNotNil(player.error)
        XCTAssertNil(player.index)
        XCTAssertFalse(player.isPlaying)
        player.load([])
        XCTAssertNil(player.error)
        XCTAssertTrue(player.tracks.isEmpty)
    }
}
