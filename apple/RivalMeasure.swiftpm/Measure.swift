// The measurements (NET-2205 real-device step): the same positions and steps as
// the Android app (android/measure-app), so the two phones' results compare.
import Foundation
import RustyRival
import UIKit

enum Measure {
    /// Opening, middlegame, tactical and endgame positions (from the engine's bench set).
    static let fens = [
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
        "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
        "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
        "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1",
        "2r3k1/pp2bppp/4pn2/3q4/3P4/2N1PN2/PP3PPP/2RQ1RK1 b - - 0 1",
        "r1bqk2r/1ppp1ppp/p1n2n2/2b1p3/B3P3/2N2N2/PPPP1PPP/R1BQ1RK1 w kq - 0 1",
        "8/7R/1pqp1k2/p3p3/P1n1P3/1Q3P2/2Pr4/1KB5 w - - 2 42",
        "8/8/8/8/5kp1/P7/8/1K1N4 w - - 0 1",
    ]
    static let levels = [400, 1200, 2000, 2800]
    static let fullStrengthMillis = 1000

    static func now() -> UInt64 { DispatchTime.now().uptimeNanoseconds }
    static func ms(_ nanos: UInt64) -> String { String(format: "%.1f", Double(nanos) / 1e6) }

    /// Runs every measurement and returns the results; `progress` gets each line as it comes.
    static func run(progress: (String) -> Void) -> String {
        var out: [String] = []
        func line(_ text: String) {
            out.append(text)
            progress(text)
        }
        let started = now()
        line("Rival measure (iOS)")
        line("device: \(machine()), iOS \(UIDevice.current.systemVersion), cores \(ProcessInfo.processInfo.activeProcessorCount)")
        line("peak_footprint_before_kb: \(footprintKB().peak)")
        do {
            // The first engine's construction (the library is linked into the
            // app, so there is no library load as on Android). Not the app's start.
            var t0 = now()
            let engine = try RivalEngine()
            let cold = now() - t0
            line("engine: \(RivalEngine.version)")
            line("first_engine_construction_ms: \(ms(cold))")
            line("peak_footprint_after_construction_kb: \(footprintKB().peak)")

            t0 = now()
            let first = try engine.startSearch(fen: fens[0], moveTimeMillis: fullStrengthMillis).wait()
            line("first_search: wall \(ms(now() - t0)) ms, engine \(first.elapsedMillis) ms, depth \(first.depth), nodes \(first.nodes), move \(first.move ?? "-")")
            line("peak_footprint_one_engine_kb: \(footprintKB().peak) (one engine after a full-strength search)")

            var nodes: Int64 = 0
            var millis: Int64 = 0
            for (i, fen) in fens.enumerated() {
                try engine.newGame()
                let r = try engine.startSearch(fen: fen, moveTimeMillis: fullStrengthMillis).wait()
                nodes += r.nodes
                millis += r.elapsedMillis
                line("full_strength[\(i)]: depth \(r.depth), nodes \(r.nodes), \(r.elapsedMillis) ms, \(r.move ?? "-")")
            }
            line("full_strength_nps: \(nodes * 1000 / max(1, millis)) (\(nodes) nodes in \(millis) ms)")
            line("peak_footprint_after_full_strength_kb: \(footprintKB().peak) (newGame builds a fresh search state each time)")

            for elo in levels {
                try engine.newGame()
                try engine.setStrengthElo(elo)
                var wall: UInt64 = 0
                var maxWall: UInt64 = 0
                var levelNodes: Int64 = 0
                for fen in fens {
                    t0 = now()
                    let r = try engine.startSearch(fen: fen, moveTimeMillis: fullStrengthMillis).wait()
                    let w = now() - t0
                    wall += w
                    maxWall = max(maxWall, w)
                    levelNodes += r.nodes
                }
                line("level_\(elo): mean \(ms(wall / UInt64(fens.count))) ms, max \(ms(maxWall)) ms, mean nodes \(levelNodes / Int64(fens.count))")
            }
            try engine.clearStrengthLimit()
            line("peak_footprint_after_levels_kb: \(footprintKB().peak) (levels follow the provisional Elo table)")

            // A second engine's construction, last, so the peaks above are one engine's.
            t0 = now()
            _ = try RivalEngine()
            line("second_engine_construction_ms: \(ms(now() - t0))")
        } catch {
            line("FAILED \(error)")
        }
        let memory = footprintKB()
        line("peak_footprint_kb: \(memory.peak) (whole process, at the end)")
        line("footprint_kb: \(memory.current)")
        line("total_s: \(String(format: "%.1f", Double(now() - started) / 1e9))")
        line("done")
        return out.joined(separator: "\n")
    }

    /// Saves the results in the app's Documents folder (visible in the Files app
    /// if file sharing is turned on, and in Xcode's device container).
    static func save(_ text: String) {
        guard let dir = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask).first else { return }
        let file = dir.appendingPathComponent("rival-measure-\(Int(Date().timeIntervalSince1970)).txt")
        try? text.write(to: file, atomically: true, encoding: .utf8)
    }

    /// The hardware model, such as iPhone15,2.
    static func machine() -> String {
        var info = utsname()
        uname(&info)
        return withUnsafeBytes(of: &info.machine) { bytes in
            String(decoding: bytes.prefix(while: { $0 != 0 }), as: UTF8.self)
        }
    }

    /// The process's physical footprint and its peak, in kB (task_info TASK_VM_INFO).
    static func footprintKB() -> (current: Int64, peak: Int64) {
        var info = task_vm_info_data_t()
        var count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<natural_t>.size)
        let result = withUnsafeMutablePointer(to: &info) { pointer in
            pointer.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
                task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &count)
            }
        }
        guard result == KERN_SUCCESS else { return (-1, -1) }
        return (Int64(info.phys_footprint / 1024), Int64(info.ledger_phys_footprint_peak / 1024))
    }
}
