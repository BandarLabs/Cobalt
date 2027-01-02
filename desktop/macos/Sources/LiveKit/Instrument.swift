import AVFoundation
import CoreMIDI

/// Both the USB keyboard window and the paired organ use the Mac’s
/// built-in instruments. Only the network tool publishes a virtual port.
final class Instrument {
    private let engine = AVAudioEngine()
    private let organ = AVAudioUnitSampler()
    private let drums = AVAudioUnitSampler()
    private var client = MIDIClientRef()
    private var source = MIDIEndpointRef()

    private let bank = URL(fileURLWithPath: "/System/Library/Components/CoreAudio.component/Contents/Resources/gs_instruments.dls")
    private var metered = false

    init(network: Bool, monitor: Bool, program: UInt8 = 16, kit: UInt8 = 0,
         meter: ((Double) -> Void)? = nil) throws {
        if network {
            guard MIDIClientCreateWithBlock("Cobalt" as CFString, &client, nil) == noErr,
                  MIDISourceCreate(client, "Cobalt Organ" as CFString, &source) == noErr else {
                throw SharingError.audio
            }
        }
        guard monitor else { return }
        guard FileManager.default.fileExists(atPath: bank.path) else { throw SharingError.audio }
        for voice in [organ, drums] {
            engine.attach(voice)
            engine.connect(voice, to: engine.mainMixerNode, format: nil)
        }
        engine.mainMixerNode.outputVolume = meter == nil ? 0.35 : 0.85
        if let meter {
            metered = true
            engine.mainMixerNode.installTap(onBus: 0, bufferSize: 1024, format: nil) { buffer, _ in
                guard let samples = buffer.floatChannelData else { return }
                var peak: Float = 0
                for i in 0..<Int(buffer.frameLength) { peak = max(peak, abs(samples[0][i])) }
                let level = Double(peak)
                DispatchQueue.main.async { meter(level) }
            }
        }
        try engine.start()
        try load(program: program, kit: kit)
    }

    func load(program: UInt8, kit: UInt8) throws {
        try organ.loadSoundBankInstrument(at: bank, program: program,
            bankMSB: UInt8(kAUSampler_DefaultMelodicBankMSB), bankLSB: UInt8(kAUSampler_DefaultBankLSB))
        try drums.loadSoundBankInstrument(at: bank, program: kit,
            bankMSB: UInt8(kAUSampler_DefaultPercussionBankMSB), bankLSB: UInt8(kAUSampler_DefaultBankLSB))
    }

    func play(_ key: UInt8, drums percussion: Bool, velocity: UInt8) {
        let sampler = percussion ? drums : organ
        if velocity == 0 {
            sampler.stopNote(key, onChannel: 0)
        } else {
            sampler.startNote(key, withVelocity: velocity, onChannel: 0)
        }
    }

    func silence() {
        for sampler in [organ, drums] {
            sampler.sendController(123, withValue: 0, onChannel: 0)
            sampler.sendController(120, withValue: 0, onChannel: 0)
        }
    }

    func receive(_ line: String) {
        let bytes = line.split(separator: " ").dropFirst().compactMap { UInt8($0) }
        guard bytes.count == 3, [128, 137, 144, 153].contains(bytes[0]), bytes[1] < 128, bytes[2] < 128 else { return }
        if source != 0 {
            var list = MIDIPacketList()
            withUnsafeMutablePointer(to: &list) { pointer in
                let packet = MIDIPacketListInit(pointer)
                _ = MIDIPacketListAdd(pointer, MemoryLayout<MIDIPacketList>.size, packet, 0, 3, bytes)
                MIDIReceived(source, pointer)
            }
        }
        guard engine.isRunning else { return }
        play(bytes[1], drums: bytes[0] & 15 == 9, velocity: bytes[0] & 0xf0 == 0x90 ? bytes[2] : 0)
    }

    deinit {
        if metered { engine.mainMixerNode.removeTap(onBus: 0) }
        engine.stop()
        if source != 0 { MIDIEndpointDispose(source) }
        if client != 0 { MIDIClientDispose(client) }
    }
}
