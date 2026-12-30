import AVFoundation
import CoreMIDI

/// The USB gadget is also available to external MIDI applications. This
/// local voice uses the companion stream so it works identically on Wi-Fi.
final class Instrument {
    private let engine = AVAudioEngine()
    private let organ = AVAudioUnitSampler()
    private let drums = AVAudioUnitSampler()
    private var client = MIDIClientRef()
    private var source = MIDIEndpointRef()

    init(network: Bool, monitor: Bool) throws {
        if network {
            guard MIDIClientCreateWithBlock("Cobalt" as CFString, &client, nil) == noErr,
                  MIDISourceCreate(client, "Cobalt Organ" as CFString, &source) == noErr else {
                throw SharingError.audio
            }
        }
        guard monitor else { return }
        let bank = URL(fileURLWithPath: "/System/Library/Components/CoreAudio.component/Contents/Resources/gs_instruments.dls")
        guard FileManager.default.fileExists(atPath: bank.path) else { throw SharingError.audio }
        for voice in [organ, drums] {
            engine.attach(voice)
            engine.connect(voice, to: engine.mainMixerNode, format: nil)
            try voice.loadSoundBankInstrument(at: bank, program: voice === organ ? 16 : 0,
                bankMSB: UInt8(voice === organ ? kAUSampler_DefaultMelodicBankMSB : kAUSampler_DefaultPercussionBankMSB),
                bankLSB: UInt8(kAUSampler_DefaultBankLSB))
        }
        engine.mainMixerNode.outputVolume = 0.35
        try engine.start()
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
        let voice = bytes[0] & 15 == 9 ? drums : organ
        if bytes[0] & 0xf0 == 0x90 && bytes[2] != 0 {
            voice.startNote(bytes[1], withVelocity: bytes[2], onChannel: 0)
        } else {
            voice.stopNote(bytes[1], onChannel: 0)
        }
    }

    deinit {
        engine.stop()
        if source != 0 { MIDIEndpointDispose(source) }
        if client != 0 { MIDIClientDispose(client) }
    }
}
