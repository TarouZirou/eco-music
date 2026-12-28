import Foundation
import XCTest
@testable import EcoMusic

final class YouTubeLinkTests: XCTestCase {
    private let videoID = "Abc-12_3xYz"

    func testSharedVideoLinks() throws {
        for input in [
            "　https://music.youtube.com/watch?v=\(videoID)&si=test　\n",
            "https://www.youtube.com/watch?list=PL12&v=\(videoID)&index=7",
            "https://youtube.com/watch?v=\(videoID)&list=RD123",
            "HTTPS://M.YOUTUBE.COM:443/shorts/\(videoID)?si=test",
            "https://youtu.be/Abc%2D12_3xYz?t=30#fragment"
        ] {
            let link = try XCTUnwrap(YouTubeLink(input), input)
            XCTAssertEqual(link, .video(videoID))
            XCTAssertEqual(link.url.absoluteString, "https://www.youtube.com/watch?v=\(videoID)")
            XCTAssertEqual(link.label, "動画 \(videoID)")
        }
    }

    func testExplicitPlaylist() throws {
        let link = try XCTUnwrap(YouTubeLink("https://music.youtube.com/playlist?list=PL%2D_12&si=xyz"))
        XCTAssertEqual(link, .playlist("PL-_12"))
        XCTAssertEqual(link.url.absoluteString, "https://www.youtube.com/playlist?list=PL-_12")
        XCTAssertEqual(link.label, "再生リスト PL-_12")
        XCTAssertNotEqual(YouTubeLink.video(videoID).id, YouTubeLink.playlist(videoID).id)
    }

    func testRejectsUntrustedOrigins() {
        for origin in [
            "http://www.youtube.com", "//youtube.com", "https://youtube.com.evil.test",
            "https://user:pass@youtube.com", "https://@youtube.com", "https://youtube.com@evil.test",
            "https://youtube.com:", "https://youtube.com:999999999999999999999999",
            "https://m.youtube.com:8443", "https://%79outube.com", "https://www.youtu.be"
        ] {
            XCTAssertNil(YouTubeLink("\(origin)/watch?v=\(videoID)"), origin)
        }
    }

    func testRejectsMalformedOrAmbiguousIDs() {
        for path in [
            "watch?v=\(videoID)&%76=\(videoID)", "watch?v=\(videoID)&list=PL1&list=PL2",
            "watch?v=\(videoID)&list=", "watch?v=abc", "watch?v=abcdefghijkL",
            "watch?v=12345678あ", "watch?v=abcdefghij%27", "watch?v=%FF", "watch?list=PL12",
            "shorts/\(videoID)?v=\(videoID)", "shorts/\(videoID)/other", "redirect?v=\(videoID)",
            "playlist?list=PL1&list", "playlist?list=PL1&%6Cist=PL1", "playlist?list=RD123",
            "playlist?list=UL123", "playlist?list=A", "playlist?list=PL%26v%3Dabc",
            "playlist?list=\(String(repeating: "A", count: 201))"
        ] {
            XCTAssertNil(YouTubeLink("https://youtube.com/\(path)"), path)
        }
        XCTAssertNil(YouTubeLink("https://youtu.be/\(videoID)?v=\(videoID)"))
        XCTAssertNil(YouTubeLink("https://youtu.be/\(videoID)/other"))
    }

    func testSavedLinksAreValidatedAgain() throws {
        let encoder = JSONEncoder()
        let decoder = JSONDecoder()
        for link in [YouTubeLink.video(videoID), .playlist("PL-_12")] {
            let data = try encoder.encode(link)
            XCTAssertEqual(try decoder.decode(YouTubeLink.self, from: data), link)
        }
        for value in [
            "https://www.youtube.com/watch?v=abcdefghij%22",
            "https://www.youtube.com/playlist?list=PL12&list=PL13",
            "https://evil.test/watch?v=\(videoID)"
        ] {
            let data = try encoder.encode(value)
            XCTAssertThrowsError(try decoder.decode(YouTubeLink.self, from: data))
        }
        XCTAssertThrowsError(try decoder.decode(YouTubeLink.self, from: Data(#"{"video":{"_0":"unsafe"}}"#.utf8)))
    }
}
