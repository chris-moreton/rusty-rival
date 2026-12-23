import SwiftUI

@main
struct RivalMeasureApp: App {
    var body: some Scene {
        WindowGroup {
            ContentView()
        }
    }
}

struct ContentView: View {
    @State private var lines: [String] = ["Tap Measure three times (each run well under a minute; phones slow down when warm), sharing the results after each run. Keep the phone still and on power if you can."]
    @State private var running = false

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Button("Measure") { start() }
                    .buttonStyle(.borderedProminent)
                    .disabled(running)
                ShareLink(item: lines.joined(separator: "\n")) {
                    Label("Share results", systemImage: "square.and.arrow.up")
                }
            }
            ScrollView {
                Text(lines.joined(separator: "\n"))
                    .font(.system(.footnote, design: .monospaced))
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .padding()
    }

    private func start() {
        running = true
        lines = []
        Thread.detachNewThread {
            let text = Measure.run { line in
                print("RIVAL_MEASURE", line)
                DispatchQueue.main.async { lines.append(line) }
            }
            Measure.save(text)
            DispatchQueue.main.async { running = false }
        }
    }
}
