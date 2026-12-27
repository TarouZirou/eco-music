import XCTest
@testable import EcoMusic

final class BookmarksTests: XCTestCase {
    @MainActor
    func testSaveRenameRestoreAndRemove() throws {
        let suite = UUID().uuidString
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let library = Bookmarks(defaults: defaults)
        let link = try XCTUnwrap(YouTubeLink("https://youtu.be/Abc-12_3xYz?si=ignore"))
        library.save(link, title: "")
        XCTAssertEqual(library.items.first?.title, link.label)
        library.save(link, title: "  動物園  ")
        let restored = Bookmarks(defaults: defaults)
        XCTAssertEqual(restored.items, [Bookmark(link: link, title: "動物園")])
        restored.remove(link)
        XCTAssertTrue(Bookmarks(defaults: defaults).items.isEmpty)
    }
}
