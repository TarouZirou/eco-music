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
    static let ink = Color(red: 0.045, green: 0.074, blue: 0.066)
    static let surface = Color(red: 0.073, green: 0.11, blue: 0.098)
}

private struct LibraryView: View {
    @Environment(\.scenePhase) private var phase
    @StateObject private var library = Bookmarks()
    @StateObject private var local = LocalPlayer()
    @State private var input = ""
    @State private var link: YouTubeLink?
    @State private var session = UUID()
    @State private var status = ""
    @State private var problem: String?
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
                    sidebar(showImport: true).frame(width: 280)
                    Divider()
                }
                VStack(spacing: 0) {
                    if !wide {
                        HStack {
                            Button { showLibrary = true } label: {
                                Label("ライブラリ", systemImage: "sidebar.left")
                            }
                            Spacer()
                            if geometry.size.width >= 640 {
                                Label("Eco Music", systemImage: "music.note")
                                    .font(.system(.title3, design: .rounded, weight: .bold))
                                Spacer()
                            }
                            importButton
                        }
                        .frame(minHeight: 52)
                        .padding(.horizontal, 18)
                    }
                    ScrollView {
                        VStack(alignment: .leading, spacing: 22) {
                            sourceField
                            if let link {
                                online(link)
                            } else if !local.tracks.isEmpty {
                                LocalControls(player: local)
                            } else {
                                WelcomeView { picking = true }
                            }
                        }
                        .frame(maxWidth: 920)
                        .padding(geometry.size.width < 530 ? 16 : 32)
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
                if let link { library.save(link, title: title) }
            }
        }
        .onChange(of: input) { _, _ in problem = nil }
        .onChange(of: phase) { _, newPhase in
            if newPhase == .background { local.pause() }
        }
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
                HStack {
                    Image(systemName: "link").foregroundStyle(.secondary)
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
                            Image(systemName: "xmark.circle.fill").frame(width: 36, height: 44)
                        }
                        .accessibilityLabel("入力を消去")
                        .foregroundStyle(.secondary)
                    }
                }
                .padding(.horizontal, 14)
                .frame(minHeight: 52)
                .background(.white.opacity(0.065), in: RoundedRectangle(cornerRadius: 14))
                .overlay(RoundedRectangle(cornerRadius: 14).stroke(editing ? Color.ecoGreen : .white.opacity(0.12)))
                Button(action: submit) {
                    Image(systemName: "play.fill").frame(width: 52, height: 52)
                        .background(Color.ecoGreen, in: Circle())
                        .foregroundStyle(Color.ink)
                }
                .accessibilityLabel("リンクを再生")
                .accessibilityIdentifier("play-url")
                .disabled(input.isEmpty)
                .opacity(input.isEmpty ? 0.5 : 1)
            }
            if let problem {
                Label(problem, systemImage: "exclamationmark.circle").foregroundStyle(.orange)
            }
        }
    }

    private var importButton: some View {
        Button {
            editing = false
            picking = true
        } label: {
            Label("ファイルを開く", systemImage: "folder.badge.plus").frame(minHeight: 44)
        }
    }

    private func sidebar(showImport: Bool) -> some View {
        VStack(alignment: .leading, spacing: 16) {
            Label("Eco Music", systemImage: "music.note")
                .font(.system(.title, design: .rounded, weight: .bold))
                .foregroundStyle(Color.ecoGreen)
                .padding(.top, 14)
            if showImport { importButton }
            if !local.tracks.isEmpty {
                Button {
                    link = nil
                    showLibrary = false
                } label: {
                    Label("再生キュー（\(local.tracks.count)）", systemImage: "list.bullet")
                        .frame(minHeight: 44)
                }
            }
            Divider()
            Text("保存したリンク").font(.headline)
            if library.items.isEmpty {
                Text("再生画面のしおりをタップすると、ここにリンクを保存できます。")
                    .font(.subheadline).foregroundStyle(.secondary)
                Spacer()
            } else {
                ScrollView {
                    LazyVStack(spacing: 4) {
                        ForEach(library.items) { item in
                            HStack(spacing: 0) {
                                Button { open(item.link) } label: {
                                    Text(item.title).lineLimit(2)
                                        .frame(maxWidth: .infinity, minHeight: 50, alignment: .leading)
                                        .contentShape(Rectangle())
                                }
                                .foregroundStyle(link == item.link ? Color.ecoGreen : .white)
                                Menu {
                                    Button("リンクを削除", role: .destructive) { library.remove(item.link) }
                                } label: {
                                    Image(systemName: "ellipsis").frame(width: 44, height: 44)
                                }
                                .accessibilityLabel("リンクの操作")
                            }
                        }
                    }
                }
            }
        }
        .padding(22)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background(Color.surface.ignoresSafeArea())
    }

    private func online(_ link: YouTubeLink) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Color.black.aspectRatio(16 / 9, contentMode: .fit)
                .frame(minHeight: 212)
                .overlay {
                    YouTubePlayer(link: link, active: phase == .active && !showLibrary && !picking && !saving,
                                  status: $status)
                        .id(session)
                }
            Text(status).font(.subheadline).foregroundStyle(.secondary)
                .accessibilityIdentifier("youtube-state")
            HStack(spacing: 8) {
                Link(destination: link.url) {
                    Label("YouTube", systemImage: "arrow.up.right.square")
                        .lineLimit(1).minimumScaleFactor(0.8)
                }
                Spacer(minLength: 0)
                Button { open(link) } label: { Image(systemName: "arrow.clockwise") }
                    .accessibilityLabel("再読み込み")
                Button {
                    title = library.items.first { $0.link == link }?.title ?? ""
                    saving = true
                } label: {
                    Image(systemName: library.items.contains { $0.link == link } ? "bookmark.fill" : "bookmark")
                }
                .accessibilityLabel("ライブラリに保存")
                Button {
                    self.link = nil
                } label: { Image(systemName: "xmark") }
                .accessibilityLabel("プレーヤーを閉じる")
            }
            .buttonStyle(.bordered)
            .controlSize(.regular)
            .frame(minHeight: 44)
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
            Spacer(minLength: 24)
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
                .multilineTextAlignment(.center).foregroundStyle(.secondary)
            Button(action: select) { Label("音声ファイルを選択", systemImage: "folder") }
                .buttonStyle(.bordered).controlSize(.large)
            Spacer(minLength: 36)
        }
        .frame(maxWidth: .infinity)
        .background(RadialGradient(colors: [Color.ecoGreen.opacity(0.1), .clear],
                                   center: .center, startRadius: 0, endRadius: 290))
    }
}
