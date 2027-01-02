import AppKit
import SwiftUI

enum Voice: String, CaseIterable {
    case piano = "Grand Piano", electric = "Electric Piano", organ = "Organ"
    case guitar = "Acoustic Guitar", bass = "Electric Bass", strings = "Strings"
    case flute = "Flute", marimba = "Marimba", synth = "Synth Lead", pads = "Drum Pads"

    var program: UInt8 {
        switch self {
        case .piano, .pads: return 0
        case .electric: return 4
        case .organ: return 16
        case .guitar: return 24
        case .bass: return 33
        case .strings: return 48
        case .flute: return 73
        case .marimba: return 12
        case .synth: return 80
        }
    }
}

enum Kit: String, CaseIterable {
    case standard = "Standard", electronic = "Electronic", machine = "TR-808", power = "Power", jazz = "Jazz"

    var program: UInt8 {
        switch self {
        case .standard: return 0
        case .electronic: return 24
        case .machine: return 25
        case .power: return 16
        case .jazz: return 32
        }
    }
}

struct Strike: Hashable {
    let input: UInt8
    let sequencer: Bool
    var key: UInt8 { input % 12 }
    var label: String {
        if sequencer {
            return [36: "Kick", 38: "Snare", 42: "Closed hat", 46: "Open hat"][input] ?? "Drum"
        }
        return ["C", "C♯", "D", "D♯", "E", "F", "F♯", "G", "G♯", "A", "A♯", "B"][Int(key)]
            + String(Int(input) / 12 - 1)
    }

    func pitch(_ voice: Voice) -> UInt8 {
        // Put kick, snare, hats and toms on the white keys, starting at C.
        guard !sequencer && voice == .pads else { return input }
        return [36, 37, 38, 39, 42, 46, 49, 45, 51, 47, 56, 50][Int(key)]
    }
}

@MainActor
public final class KeysWindow: NSObject, NSWindowDelegate, ObservableObject {
    private let midi = ReaderMIDI()
    private var session = KeysSession()
    private var window: NSWindow?
    private var instrument: Instrument?
    private var down: [Strike: TimeInterval] = [:]
    private var usingCompanion: () -> Bool = { false }
    @Published var reader: String?
    @Published var problem: String?
    @Published var total = 0
    @Published var active = Set<Strike>()
    @Published var base = 48
    @Published var level = 0.0
    @Published var voice = Voice(rawValue: UserDefaults.standard.string(forKey: "keysVoice") ?? "") ?? .piano
    @Published var kit = Kit(rawValue: UserDefaults.standard.string(forKey: "keysKit") ?? "") ?? .standard

    public func listen(usingCompanion: @escaping () -> Bool) {
        self.usingCompanion = usingCompanion
        midi.changed = { [weak self] name in
            guard let self else { return }
            // A name update on the same port must not interrupt a held key.
            if self.reader != nil, let name {
                self.reader = name
                return
            }
            self.silence()
            self.session = KeysSession()
            self.reader = name
            self.total = 0
            if name == nil { self.instrument = nil }
        }
        midi.receive = { [weak self] event in self?.receive(event) }
        midi.start()
    }

    public func stop() {
        midi.stop()
        window?.close()
        silence()
        instrument = nil
    }

    public func show() {
        if window == nil {
            let made = NSWindow(contentViewController: NSHostingController(rootView: KeysView(model: self)))
            made.title = "Cobalt Keys"
            made.styleMask = [.titled, .closable, .miniaturizable]
            made.isReleasedWhenClosed = false
            made.delegate = self
            made.center()
            window = made
        }
        window?.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    public func windowWillClose(_ notification: Notification) {
        session.close()
        silence()
        window = nil
        instrument = nil
    }

    func configure() {
        silence()
        UserDefaults.standard.set(voice.rawValue, forKey: "keysVoice")
        UserDefaults.standard.set(kit.rawValue, forKey: "keysKit")
        do {
            if let instrument {
                try instrument.load(program: voice.program, kit: kit.program)
            } else {
                instrument = try Instrument(network: false, monitor: true, program: voice.program, kit: kit.program) {
                    [weak self] peak in
                    guard let self else { return }
                    let next = min(1, max(sqrt(peak * 3), self.level * 0.82))
                    if next > 0.001 || self.level > 0 { self.level = next < 0.001 ? 0 : next }
                }
            }
            problem = nil
        } catch {
            instrument = nil
            problem = error.localizedDescription
        }
    }

    func silence() {
        instrument?.silence()
        down.removeAll()
        active.removeAll()
        level = 0
    }

    func receive(_ event: ReaderMessage) {
        // Live Tools has a second path for the same notes over its paired link.
        if usingCompanion() {
            if !down.isEmpty { silence() }
            return
        }
        let automatic = UserDefaults.standard.object(forKey: "openCobaltKeys") as? Bool ?? true
        let open = session.shouldOpen(for: event, automatic: automatic)
        if event == .selected || event == .silence { silence() }
        if open && (window == nil || event == .selected) { show() }
        guard window != nil else { return }
        if instrument == nil && (open || event.startsNote) { configure() }
        guard case let .note(status, key, velocity) = event, let instrument else { return }
        let strike = Strike(input: key, sequencer: status & 15 == 9)
        let percussion = strike.sequencer || voice == .pads
        let pitch = strike.pitch(voice)
        if event.startsNote {
            if down[strike] != nil { instrument.play(pitch, drums: percussion, velocity: 0) }
            down[strike] = ProcessInfo.processInfo.systemUptime
            instrument.play(pitch, drums: percussion, velocity: velocity)
            if !strike.sequencer && !(base..<(base + 24)).contains(Int(key)) {
                base = min(96, Int(key) / 12 * 12)
            }
            active.insert(strike)
            total += 1
        } else if let began = down[strike] {
            // Keep a brief tap audible and visible. A newer strike owns its own release.
            let delay = max(0, 0.12 - (ProcessInfo.processInfo.systemUptime - began))
            DispatchQueue.main.asyncAfter(deadline: .now() + delay) { [weak self] in
                guard let self, self.down[strike] == began else { return }
                self.down[strike] = nil
                self.active.remove(strike)
                self.instrument?.play(pitch, drums: percussion, velocity: 0)
            }
        }
    }
}

private struct KeysView: View {
    @ObservedObject var model: KeysWindow
    @AppStorage("openCobaltKeys") var automatic = true

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack {
                VStack(alignment: .leading, spacing: 4) {
                    Text(model.reader ?? "Cobalt Keys").font(.title2.bold())
                    Text(model.reader == nil ? "Connect your reader and choose USB MIDI." :
                            "USB MIDI   ·   \(model.total) notes played").foregroundStyle(.secondary)
                }
                Spacer()
                VStack(alignment: .trailing, spacing: 4) {
                    Picker("Instrument", selection: $model.voice) {
                        ForEach(Voice.allCases, id: \.self) { Text($0.rawValue) }
                    }.onChange(of: model.voice) { _ in model.configure() }
                    Picker("Drum kit", selection: $model.kit) {
                        ForEach(Kit.allCases, id: \.self) { Text($0.rawValue) }
                    }.onChange(of: model.kit) { _ in model.configure() }
                }.frame(width: 230)
            }
            if let error = model.problem { Text(error).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true) }
            Keyboard(base: model.base, active: model.active, drums: model.voice == .pads)
            HStack(spacing: 6) {
                ForEach([36, 38, 42, 46] as [UInt8], id: \.self) { note in
                    let drum = Strike(input: note, sequencer: true)
                    let lit = model.active.contains { ($0.sequencer || model.voice == .pads) && $0.pitch(model.voice) == note }
                    Text(drum.label).font(.callout.weight(.medium)).frame(maxWidth: .infinity).padding(.vertical, 7)
                        .background(lit ? Color.teal : Color.secondary.opacity(0.12), in: RoundedRectangle(cornerRadius: 6))
                        .animation(.easeOut(duration: 0.08), value: lit)
                }
            }
            HStack {
                Toggle("Open on USB MIDI", isOn: $automatic)
                    .help("Open when the reader selects USB MIDI, or on the first note from older readers.")
                Spacer()
                ProgressView(value: model.level).frame(width: 128).accessibilityLabel("Instrument output")
                Button("All notes off") { model.silence() }
            }
        }.padding(20).frame(width: 620).background(Color(nsColor: .windowBackgroundColor))
    }
}

private struct Keyboard: View {
    let base: Int
    let active: Set<Strike>
    let drums: Bool

    var body: some View {
        let white = [0, 2, 4, 5, 7, 9, 11]
        GeometryReader { size in
            let width = size.size.width / 14
            ZStack(alignment: .topLeading) {
                ForEach(0..<14, id: \.self) { index in
                    let pitch = base + index / 7 * 12 + white[index % 7]
                    key(pitch, black: false, width: width - 2).offset(x: CGFloat(index) * width)
                }
                ForEach(0..<14, id: \.self) { index in
                    if index % 7 != 2 && index % 7 != 6 {
                        let pitch = base + index / 7 * 12 + white[index % 7] + 1
                        key(pitch, black: true, width: width * 0.62).offset(x: (CGFloat(index) + 0.69) * width)
                    }
                }
            }
        }.frame(height: 148)
    }

    private func key(_ pitch: Int, black: Bool, width: CGFloat) -> some View {
        let strike = Strike(input: UInt8(pitch), sequencer: false)
        let lit = active.contains(strike)
        let label = drums ? ["Kick", "", "Snare", "", "Hat", "Open", "", "Tom", "", "Tom", "", "Tom"][Int(strike.key)]
            : (strike.key == 0 ? strike.label : "")
        return RoundedRectangle(cornerRadius: 5)
            .fill(lit ? Color.teal : Color(white: black ? 0.12 : 0.96))
            .overlay(RoundedRectangle(cornerRadius: 5).strokeBorder(.black.opacity(0.12)))
            .frame(width: width, height: (black ? 87 : 148) - (lit ? 5 : 0))
            .overlay(alignment: .bottom) {
                Text(label).foregroundStyle(.black).font(.caption2).padding(.bottom, 8)
            }
            .animation(.easeOut(duration: 0.065), value: lit)
            .accessibilityLabel(strike.label)
            .accessibilityValue(lit ? "Pressed" : "Released")
    }
}
