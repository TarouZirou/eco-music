import SwiftUI

struct LocalControls: View {
    @ObservedObject var player: LocalPlayer
    @State private var scrub: Double?

    var body: some View {
        VStack(alignment: .leading, spacing: 18) {
            Divider()
            if let error = player.error {
                Label(error, systemImage: "exclamationmark.circle").foregroundStyle(.orange)
            }
            Text(player.index.map { player.tracks[$0].lastPathComponent } ?? "再生キュー")
                .font(.title2.bold()).lineLimit(2)
            VStack(spacing: 2) {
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
                    Spacer()
                    Text(clock(player.duration))
                }.font(.subheadline.monospacedDigit()).foregroundStyle(.secondary)
            }
            HStack(spacing: 18) {
                Button(action: player.previous) { Image(systemName: "backward.end.fill").frame(width: 44, height: 44) }
                    .accessibilityLabel("前の曲")
                Button(action: player.toggle) {
                    Image(systemName: player.isPlaying ? "pause.fill" : "play.fill")
                        .frame(width: 64, height: 64)
                        .foregroundStyle(Color.ink).background(Color.ecoGreen, in: Circle())
                }
                .accessibilityLabel(player.isPlaying ? "一時停止" : "再生")
                Button(action: player.next) { Image(systemName: "forward.end.fill").frame(width: 44, height: 44) }
                    .accessibilityLabel("次の曲")
                Button(action: player.stop) { Image(systemName: "stop.fill").frame(width: 44, height: 44) }
                    .accessibilityLabel("停止")
            }
            .font(.title2)
            .frame(maxWidth: .infinity)
            Divider()
            LazyVStack(alignment: .leading, spacing: 4) {
                ForEach(player.tracks.indices, id: \.self) { i in
                    Button { player.play(at: i) } label: {
                        HStack {
                            if player.index == i {
                                Image(systemName: "waveform").frame(width: 32)
                            } else {
                                Text("\(i + 1)").monospacedDigit().frame(width: 32)
                            }
                            Text(player.tracks[i].lastPathComponent).lineLimit(2)
                            Spacer()
                        }
                        .foregroundStyle(player.index == i ? Color.ecoGreen : .white)
                        .frame(minHeight: 48).contentShape(Rectangle())
                    }
                }
            }
        }
    }

    private func clock(_ time: Double) -> String {
        let seconds = Int(max(time, 0))
        return String(format: "%d:%02d", seconds / 60, seconds % 60)
    }
}
