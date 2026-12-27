import Foundation
import Combine

struct Bookmark: Codable, Identifiable, Equatable {
    let link: YouTubeLink
    let title: String
    var id: String { link.id }
}

@MainActor
final class Bookmarks: ObservableObject {
    private static let key = "bookmarks.v1"
    private let defaults: UserDefaults
    @Published private(set) var items: [Bookmark]

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        let data = defaults.data(forKey: Self.key) ?? Data()
        items = (try? JSONDecoder().decode([Bookmark].self, from: data)) ?? []
    }

    func save(_ link: YouTubeLink, title: String) {
        let value = title.trimmingCharacters(in: .whitespacesAndNewlines)
        let item = Bookmark(link: link, title: value.isEmpty ? link.label : value)
        items = [item] + items.filter { $0.link != link }
        persist()
    }

    func remove(_ link: YouTubeLink) {
        items.removeAll { $0.link == link }
        persist()
    }

    private func persist() {
        if let data = try? JSONEncoder().encode(items) { defaults.set(data, forKey: Self.key) }
    }
}
