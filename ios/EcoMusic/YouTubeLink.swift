import Foundation

enum YouTubeLink: Hashable, Identifiable, Codable {
    case video(String)
    case playlist(String)

    private static let hosts = [
        "youtube.com", "www.youtube.com", "m.youtube.com", "music.youtube.com", "youtu.be"
    ]

    init?(_ text: String) {
        let value = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let parts = URLComponents(string: value, encodingInvalidCharacters: false),
              parts.scheme?.lowercased() == "https",
              let host = parts.percentEncodedHost?.lowercased(), Self.hosts.contains(host),
              parts.user == nil, parts.password == nil else { return nil }
        // URLComponents.port は空のポートや整数の範囲を超えるポートでも nil になる。
        let authority = value.dropFirst("https://".count).prefix { $0 != "/" }.lowercased()
        guard authority == host || authority == "\(host):443" else { return nil }

        var video: String?
        var list: String?
        for item in parts.queryItems ?? [] {
            switch item.name {
            case "v":
                guard video == nil, let id = item.value, Self.valid(id, length: 11...11) else { return nil }
                video = id
            case "list":
                guard list == nil, let id = item.value, Self.valid(id, length: 2...200) else { return nil }
                list = id
            default:
                continue
            }
        }

        let path = parts.percentEncodedPath
        if host != "youtu.be" {
            switch path {
            case "/watch":
                // 再生リスト内から共有された動画も、指定された 1 曲を開く。
                guard let video else { return nil }
                self = .video(video)
                return
            case "/playlist":
                guard let list, !list.hasPrefix("RD"), !list.hasPrefix("UL") else { return nil }
                self = .playlist(list)
                return
            default:
                break
            }
        }

        let prefix = host == "youtu.be" ? "/" : "/shorts/"
        guard video == nil, path.hasPrefix(prefix),
              let id = String(path.dropFirst(prefix.count)).removingPercentEncoding,
              Self.valid(id, length: 11...11) else { return nil }
        self = .video(id)
    }

    private static func valid(_ id: String, length: ClosedRange<Int>) -> Bool {
        length.contains(id.utf8.count) && id.utf8.allSatisfy { byte in
            switch byte {
            case 48...57, 65...90, 97...122, 45, 95: return true // A-Z a-z 0-9 - _
            default: return false
            }
        }
    }

    var id: String { url.absoluteString }

    var url: URL {
        switch self {
        case .video(let id):
            return URL(string: "https://www.youtube.com/watch")!
                .appending(queryItems: [URLQueryItem(name: "v", value: id)])
        case .playlist(let id):
            return URL(string: "https://www.youtube.com/playlist")!
                .appending(queryItems: [URLQueryItem(name: "list", value: id)])
        }
    }

    var label: String {
        switch self {
        case .video(let id): return "動画 \(id)"
        case .playlist(let id): return "再生リスト \(id)"
        }
    }

    // 保存形式は正規 URL のみ。復元時も貼り付け時と同じ ID 検証を通す。
    init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        let value = try container.decode(String.self)
        guard let link = Self(value), link.id == value else {
            throw DecodingError.dataCorruptedError(in: container, debugDescription: "不正な YouTube リンクです")
        }
        self = link
    }

    func encode(to encoder: Encoder) throws {
        var container = encoder.singleValueContainer()
        try container.encode(id)
    }
}
