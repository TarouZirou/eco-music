import SwiftUI
import UniformTypeIdentifiers

@main
struct EcoMusicApp: App {
    var body: some Scene {
        WindowGroup {
            LibraryView()
                .preferredColorScheme(.dark)
                .tint(.ecoGreen)
        }
    }
}

extension Color {
    static let ecoGreen = Color(red: 0.60, green: 0.88, blue: 0.69)
    static let lcdGreen = Color(red: 0.31, green: 0.88, blue: 0.41)
    static let ink = Color(red: 0.045, green: 0.074, blue: 0.066)
    static let surface = Color(red: 0.073, green: 0.11, blue: 0.098)
    static let lcdWell = Color(red: 0.078, green: 0.106, blue: 0.086)
    static let classicNavy = Color(red: 0.04, green: 0.14, blue: 0.42)
    static let bevelHighlight = Color.white.opacity(0.16)
    static let bevelShadow = Color.black.opacity(0.65)
}

/// クラシックな 1pt 立体ベベル枠（高コントラスト・省リソース描画）。
struct RetroBevelBorder: ViewModifier {
    var sunken: Bool = false
    var cornerRadius: CGFloat = 10

    func body(content: Content) -> some View {
        content
            .overlay(
                RoundedRectangle(cornerRadius: cornerRadius)
                    .strokeBorder(
                        LinearGradient(
                            colors: sunken
                                ? [Color.bevelShadow, Color.bevelHighlight]
                                : [Color.bevelHighlight, Color.bevelShadow],
                            startPoint: .topLeading,
                            endPoint: .bottomTrailing
                        ),
                        lineWidth: 1
                    )
            )
    }
}

extension View {
    func retroBevel(sunken: Bool = false, cornerRadius: CGFloat = 10) -> some View {
        modifier(RetroBevelBorder(sunken: sunken, cornerRadius: cornerRadius))
    }
}

private struct LibraryView: View {
    @Environment(\.scenePhase) private var phase
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @StateObject private var library = Bookmarks()
    @StateObject private var local = LocalPlayer()
    @State private var input = ""
    @State private var link: YouTubeLink?
    @State private var session = UUID()
    @State private var status = ""
    @State private var problem: String?
    @State private var feedbackMessage: String?
    @State private var picking = false
    @State private var saving = false
    @State private var title = ""
    @State private var showLibrary = false
    @State private var hasLaunched = false
    @FocusState private var editing: Bool

    var body: some View {
        GeometryReader { geometry in
            let wide = geometry.size.width >= 960
            HStack(spacing: 0) {
                if wide {
                    sidebar(showImport: true).frame(width: 288)
                    Divider()
                }
                VStack(spacing: 0) {
                    if !wide {
                        HStack(spacing: 12) {
                            Button { showLibrary = true } label: {
                                Label("ライブラリ", systemImage: "sidebar.left")
                                    .frame(minHeight: 44)
                            }
                            Spacer()
                            if geometry.size.width >= 640 {
                                HStack(spacing: 6) {
                                    Image(systemName: "music.note").accessibilityHidden(true)
                                    Text("Eco Music")
                                }
                                .font(.system(.title3, design: .rounded, weight: .bold))
                                Spacer()
                            }
                            importButton
                        }
                        .frame(minHeight: 52)
                        .padding(.horizontal, 18)
                        Divider()
                    }
                    ScrollView {
                        VStack(alignment: .leading, spacing: 20) {
                            if let feedbackMessage {
                                HStack(spacing: 8) {
                                    Image(systemName: "checkmark.circle.fill")
                                        .foregroundStyle(Color.lcdGreen)
                                        .accessibilityHidden(true)
                                    Text(feedbackMessage)
                                        .font(.subheadline.weight(.medium))
                                        .foregroundStyle(.white)
                                    Spacer()
                                }
                                .padding(.horizontal, 14)
                                .padding(.vertical, 10)
                                .background(Color.lcdWell, in: RoundedRectangle(cornerRadius: 10))
                                .retroBevel(sunken: false, cornerRadius: 10)
                                .accessibilityAddTraits(.isStaticText)
                            }
                            sourceField
                            if let link {
                                online(link)
                            } else if !local.tracks.isEmpty {
                                LocalControls(player: local, shortcutsEnabled: !editing)
                            } else {
                                WelcomeView { picking = true }
                            }
                        }
                        .frame(maxWidth: 920)
                        .padding(geometry.size.width < 530 ? 16 : 28)
                        .frame(maxWidth: .infinity)
                    }
                    .scrollDismissesKeyboard(.interactively)
                }
            }
            .background(Color.ink.ignoresSafeArea())
            .sheet(isPresented: $showLibrary) {
                sidebar(showImport: false).presentationDragIndicator(.visible)
            }
        }
        .fileImporter(isPresented: $picking, allowedContentTypes: [.audio], allowsMultipleSelection: true) { result in
            switch result {
            case .success(let urls):
                guard !urls.isEmpty else { return }
                link = nil
                problem = nil
                local.load(urls)
            case .failure(let error):
                problem = error.localizedDescription
            }
        }
        .alert("ライブラリに保存", isPresented: $saving) {
            TextField("名前", text: $title)
            Button("キャンセル", role: .cancel) {}
            Button("保存") {
                if let link {
                    library.save(link, title: title)
                    showFeedback("ライブラリに保存しました")
                }
            }
        }
        .onChange(of: input) { _, _ in problem = nil }
        .onAppear {
            guard !hasLaunched else { return }
            hasLaunched = true
            if let flag = CommandLine.arguments.firstIndex(of: "--play"),
               let url = CommandLine.arguments.dropFirst(flag + 1).first {
                input = url
                submit()
            }
        }
    }

    private var sourceField: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("YouTube").font(.title2.bold())
            HStack(spacing: 10) {
                HStack(spacing: 8) {
                    Image(systemName: "link")
                        .foregroundStyle(.secondary)
                        .accessibilityHidden(true)
                    TextField("動画・再生リストのURL", text: $input)
                        .focused($editing)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .keyboardType(.URL)
                        .submitLabel(.go)
                        .onSubmit(submit)
                        .accessibilityIdentifier("source-url")
                    if !input.isEmpty {
                        Button {
                            input = ""
                            problem = nil
                        } label: {
                            Image(systemName: "xmark.circle.fill")
                                .frame(width: 44, height: 44)
                        }
                        .accessibilityLabel("入力を消去")
                        .foregroundStyle(.secondary)
                    }
                }
                .padding(.leading, 14)
                .padding(.trailing, input.isEmpty ? 14 : 4)
                .frame(minHeight: 52)
                .background(Color.lcdWell, in: RoundedRectangle(cornerRadius: 12))
                .overlay(
                    RoundedRectangle(cornerRadius: 12)
                        .strokeBorder(editing ? Color.ecoGreen : Color.bevelHighlight, lineWidth: editing ? 1.5 : 1)
                )
                Button(action: submit) {
                    Image(systemName: "play.fill")
                        .frame(width: 52, height: 52)
                        .background(Color.ecoGreen, in: RoundedRectangle(cornerRadius: 12))
                        .foregroundStyle(Color.ink)
                        .retroBevel(sunken: false, cornerRadius: 12)
                }
                .accessibilityLabel("リンクを再生")
                .accessibilityIdentifier("play-url")
                .disabled(input.isEmpty)
                .opacity(input.isEmpty ? 0.45 : 1)
            }
            if let problem {
                HStack(spacing: 6) {
                    Image(systemName: "exclamationmark.triangle.fill")
                        .accessibilityHidden(true)
                    Text(problem)
                }
                .font(.subheadline)
                .foregroundStyle(.orange)
            }
        }
    }

    private var importButton: some View {
        Button {
            editing = false
            picking = true
        } label: {
            Label("ファイルを開く", systemImage: "folder.badge.plus")
                .frame(minHeight: 44)
        }
    }

    private func sidebar(showImport: Bool) -> some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(spacing: 8) {
                Image(systemName: "music.note")
                    .accessibilityHidden(true)
                Text("Eco Music")
                    .font(.system(.title3, design: .rounded, weight: .bold))
                Spacer()
                Text("AUDIO")
                    .font(.caption.monospaced())
                    .foregroundStyle(.white.opacity(0.85))
            }
            .foregroundStyle(.white)
            .padding(.horizontal, 12)
            .padding(.vertical, 10)
            .background(Color.classicNavy, in: RoundedRectangle(cornerRadius: 8))
            .retroBevel(sunken: false, cornerRadius: 8)
            .padding(.top, 8)

            if showImport { importButton }
            if !local.tracks.isEmpty {
                Button {
                    link = nil
                    showLibrary = false
                } label: {
                    HStack(spacing: 8) {
                        Image(systemName: "list.bullet").accessibilityHidden(true)
                        Text("再生キュー（\(local.tracks.count)）")
                        Spacer()
                    }
                    .padding(.horizontal, 10)
                    .frame(minHeight: 44)
                    .background(link == nil ? Color.ecoGreen.opacity(0.14) : Color.clear,
                                in: RoundedRectangle(cornerRadius: 8))
                }
                .accessibilityAddTraits(link == nil ? .isSelected : [])
            }
            Divider()
            Text("保存したリンク").font(.headline)
            if library.items.isEmpty {
                Text("再生画面のしおりをタップすると、ここにリンクを保存できます。")
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .padding(.vertical, 6)
                Spacer()
            } else {
                ScrollView {
                    LazyVStack(spacing: 6) {
                        ForEach(library.items) { item in
                            let selected = link == item.link
                            HStack(spacing: 0) {
                                Rectangle()
                                    .fill(selected ? Color.lcdGreen : Color.clear)
                                    .frame(width: 3)
                                Button { open(item.link) } label: {
                                    Text(item.title)
                                        .lineLimit(2)
                                        .padding(.horizontal, 10)
                                        .frame(maxWidth: .infinity, minHeight: 48, alignment: .leading)
                                        .contentShape(Rectangle())
                                }
                                .foregroundStyle(selected ? Color.ecoGreen : .white)
                                .accessibilityAddTraits(selected ? .isSelected : [])
                                Menu {
                                    Button("リンクを削除", role: .destructive) {
                                        library.remove(item.link)
                                        showFeedback("リンクを削除しました")
                                    }
                                } label: {
                                    Image(systemName: "ellipsis")
                                        .frame(width: 44, height: 48)
                                }
                                .accessibilityLabel("\(item.title) の操作")
                            }
                            .background(
                                selected ? Color.ecoGreen.opacity(0.14) : Color.white.opacity(0.03),
                                in: RoundedRectangle(cornerRadius: 8)
                            )
                            .clipShape(RoundedRectangle(cornerRadius: 8))
                        }
                    }
                }
            }
        }
        .padding(18)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background(Color.surface.ignoresSafeArea())
    }

    private func online(_ link: YouTubeLink) -> some View {
        let isSaved = library.items.contains { $0.link == link }
        return VStack(alignment: .leading, spacing: 12) {
            Color.black.aspectRatio(16 / 9, contentMode: .fit)
                .frame(minHeight: 212)
                .overlay {
                    YouTubePlayer(link: link, active: phase == .active && !showLibrary && !picking && !saving,
                                  status: $status)
                        .id(session)
                }
                .clipShape(RoundedRectangle(cornerRadius: 10))
                .retroBevel(sunken: true, cornerRadius: 10)

            HStack(spacing: 8) {
                Circle()
                    .fill(Color.lcdGreen)
                    .frame(width: 7, height: 7)
                    .accessibilityHidden(true)
                Text(status)
                    .font(.subheadline.monospacedDigit())
                    .foregroundStyle(Color.ecoGreen)
                    .accessibilityIdentifier("youtube-state")
                Spacer()
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            .background(Color.lcdWell, in: RoundedRectangle(cornerRadius: 8))
            .retroBevel(sunken: true, cornerRadius: 8)

            HStack(spacing: 10) {
                Link(destination: link.url) {
                    Label("YouTube", systemImage: "arrow.up.right.square")
                        .lineLimit(1)
                        .minimumScaleFactor(0.8)
                        .frame(minHeight: 44)
                }
                Spacer(minLength: 0)
                Button { open(link) } label: {
                    Image(systemName: "arrow.clockwise")
                        .frame(minWidth: 44, minHeight: 44)
                }
                .accessibilityLabel("再読み込み")
                Button {
                    title = library.items.first { $0.link == link }?.title ?? ""
                    saving = true
                } label: {
                    Image(systemName: isSaved ? "bookmark.fill" : "bookmark")
                        .frame(minWidth: 44, minHeight: 44)
                }
                .accessibilityLabel(isSaved ? "ライブラリに保存済み" : "ライブラリに保存")
                .accessibilityAddTraits(isSaved ? .isSelected : [])
                Button {
                    self.link = nil
                } label: {
                    Image(systemName: "xmark")
                        .frame(minWidth: 44, minHeight: 44)
                }
                .accessibilityLabel("プレーヤーを閉じる")
            }
            .buttonStyle(.bordered)
            .controlSize(.regular)
        }
    }

    private func showFeedback(_ message: String) {
        if reduceMotion {
            feedbackMessage = message
        } else {
            withAnimation(.easeOut(duration: 0.2)) {
                feedbackMessage = message
            }
        }
        let target = message
        DispatchQueue.main.asyncAfter(deadline: .now() + 2.5) {
            if feedbackMessage == target {
                if reduceMotion {
                    feedbackMessage = nil
                } else {
                    withAnimation(.easeIn(duration: 0.2)) {
                        feedbackMessage = nil
                    }
                }
            }
        }
    }

    private func submit() {
        guard let source = YouTubeLink(input) else {
            problem = "YouTubeの動画か再生リストの https リンクを入力してください。"
            return
        }
        open(source)
    }

    private func open(_ source: YouTubeLink) {
        editing = false
        showLibrary = false
        local.stop()
        problem = nil
        input = source.id
        status = "YouTubeに接続中…"
        session = UUID()
        link = source
    }
}

private struct WelcomeView: View {
    let select: () -> Void

    var body: some View {
        VStack(spacing: 20) {
            Spacer(minLength: 20)
            ZStack {
                ForEach(0..<7, id: \.self) { ring in
                    Circle().stroke(Color.ecoGreen.opacity(0.1 + 0.04 * Double(ring)), lineWidth: 1)
                        .padding(CGFloat(ring) * 7)
                }
                Image(systemName: "music.note").font(.system(size: 44, weight: .bold))
                    .foregroundStyle(Color.ink)
                    .frame(width: 86, height: 86).background(Color.ecoGreen, in: Circle())
            }
            .frame(width: 190, height: 190)
            .accessibilityHidden(true)
            Text("Eco Music").font(.system(.largeTitle, design: .rounded, weight: .bold))
            Text("上の欄にYouTubeのリンクを貼り付けるか、\n端末の音声ファイルを選んでください。")
                .multilineTextAlignment(.center)
                .foregroundStyle(.secondary)
            Button(action: select) {
                Label("音声ファイルを選択", systemImage: "folder")
                    .frame(minHeight: 44)
            }
            .buttonStyle(.bordered)
            .controlSize(.large)
            Spacer(minLength: 32)
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 12)
        .background(
            RadialGradient(colors: [Color.ecoGreen.opacity(0.1), .clear],
                           center: .center, startRadius: 0, endRadius: 290)
        )
    }
}
