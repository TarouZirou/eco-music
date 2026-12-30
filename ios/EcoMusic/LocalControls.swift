import SwiftUI

struct LocalControls: View {
    @ObservedObject var player: LocalPlayer
    var shortcutsEnabled: Bool = true
    @State private var scrub: Double?

    var body: some View {
        VStack(alignment: .leading, spacing: 18) {
            if let error = player.error {
                HStack(spacing: 8) {
                    Image(systemName: "exclamationmark.triangle.fill")
                        .accessibilityHidden(true)
                    Text(error)
                }
                .font(.subheadline)
                .foregroundStyle(.orange)
                .padding(.horizontal, 12)
                .padding(.vertical, 10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Color.orange.opacity(0.12), in: RoundedRectangle(cornerRadius: 10))
            }

            // クラシック LCD 風の再生コントロールカード
            VStack(alignment: .leading, spacing: 14) {
                HStack(alignment: .firstTextBaseline, spacing: 10) {
                    Text(player.index.map { player.tracks[$0].lastPathComponent } ?? "再生キュー")
                        .font(.title3.bold())
                        .foregroundStyle(.white)
                        .lineLimit(2)
                    Spacer(minLength: 8)
                    if let idx = player.index {
                        Text("\(idx + 1) / \(player.tracks.count)")
                            .font(.caption.monospacedDigit())
                            .foregroundStyle(Color.lcdGreen)
                    }
                }

                VStack(spacing: 4) {
                    Slider(value: Binding(get: { scrub ?? player.position }, set: { scrub = $0 }),
                           in: 0...max(0.01, player.duration)) { editing in
                        if !editing, let seconds = scrub {
                            player.seek(to: seconds)
                            scrub = nil
                        }
                    }
                    .accessibilityLabel("再生位置")
                    .disabled(player.duration == 0)
                    .onChange(of: player.index) { _, _ in scrub = nil }

                    HStack {
                        Text(clock(scrub ?? player.position))
                            .foregroundStyle(Color.lcdGreen)
                        Spacer()
                        Text(clock(player.duration))
                            .foregroundStyle(.secondary)
                    }
                    .font(.subheadline.monospacedDigit())
                }

                HStack(spacing: 16) {
                    Button(action: player.previous) {
                        Image(systemName: "backward.end.fill")
                            .frame(width: 48, height: 48)
                            .background(Color.surface, in: RoundedRectangle(cornerRadius: 10))
                            .retroBevel(sunken: false, cornerRadius: 10)
                    }
                    .accessibilityLabel("前の曲")
                    .keyboardShortcut(.leftArrow, modifiers: .command)
                    .disabled(player.tracks.isEmpty)

                    Button(action: player.toggle) {
                        Image(systemName: player.isPlaying ? "pause.fill" : "play.fill")
                            .frame(width: 64, height: 64)
                            .foregroundStyle(Color.ink)
                            .background(Color.ecoGreen, in: RoundedRectangle(cornerRadius: 14))
                            .retroBevel(sunken: false, cornerRadius: 14)
                    }
                    .accessibilityLabel(player.isPlaying ? "一時停止" : "再生")
                    .modifier(ConditionalSpaceShortcut(enabled: shortcutsEnabled))
                    .disabled(player.tracks.isEmpty)

                    Button(action: player.next) {
                        Image(systemName: "forward.end.fill")
                            .frame(width: 48, height: 48)
                            .background(Color.surface, in: RoundedRectangle(cornerRadius: 10))
                            .retroBevel(sunken: false, cornerRadius: 10)
                    }
                    .accessibilityLabel("次の曲")
                    .keyboardShortcut(.rightArrow, modifiers: .command)
                    .disabled(player.tracks.isEmpty)

                    Button(action: player.stop) {
                        Image(systemName: "stop.fill")
                            .frame(width: 48, height: 48)
                            .background(Color.surface, in: RoundedRectangle(cornerRadius: 10))
                            .retroBevel(sunken: false, cornerRadius: 10)
                    }
                    .accessibilityLabel("停止")
                    .disabled(player.index == nil && !player.isPlaying)
                }
                .font(.title3)
                .frame(maxWidth: .infinity)
            }
            .padding(16)
            .background(Color.lcdWell, in: RoundedRectangle(cornerRadius: 12))
            .retroBevel(sunken: true, cornerRadius: 12)

            // 再生キュー一覧（48pt以上の行高＋左アクセントバー＋状態読み上げ対応）
            LazyVStack(alignment: .leading, spacing: 4) {
                ForEach(player.tracks.indices, id: \.self) { i in
                    let active = player.index == i
                    let name = player.tracks[i].lastPathComponent
                    Button { player.play(at: i) } label: {
                        HStack(spacing: 10) {
                            Rectangle()
                                .fill(active ? Color.lcdGreen : Color.clear)
                                .frame(width: 3)
                            if active {
                                Image(systemName: player.isPlaying ? "waveform" : "pause.fill")
                                    .frame(width: 28)
                                    .foregroundStyle(Color.lcdGreen)
                                    .accessibilityHidden(true)
                            } else {
                                Text("\(i + 1)")
                                    .font(.subheadline.monospacedDigit())
                                    .foregroundStyle(.secondary)
                                    .frame(width: 28, alignment: .trailing)
                            }
                            Text(name)
                                .fontWeight(active ? .semibold : .regular)
                                .foregroundStyle(active ? Color.ecoGreen : .white)
                                .lineLimit(2)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                        .padding(.trailing, 12)
                        .frame(minHeight: 50)
                        .background(
                            active
                                ? Color.ecoGreen.opacity(0.14)
                                : (i.isMultiple(of: 2) ? Color.white.opacity(0.025) : Color.clear),
                            in: RoundedRectangle(cornerRadius: 8)
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 8))
                        .contentShape(Rectangle())
                    }
                    .accessibilityLabel(active ? "\(name)、再生中" : "\(i + 1)曲目、\(name)")
                    .accessibilityAddTraits(active ? .isSelected : [])
                }
            }
        }
    }

    private func clock(_ time: Double) -> String {
        let seconds = Int(max(time, 0))
        return String(format: "%d:%02d", seconds / 60, seconds % 60)
    }
}

private struct ConditionalSpaceShortcut: ViewModifier {
    let enabled: Bool

    @ViewBuilder
    func body(content: Content) -> some View {
        if enabled {
            content.keyboardShortcut(.space, modifiers: [])
        } else {
            content
        }
    }
}
