import AppKit
import AudioToolbox
import AVFoundation
import CoreAudio

/// Records a clip of music for Music Stand to write as a score: what the
/// microphone hears, or what this Mac is playing.
///
/// Nothing is recorded until the owner presses Record, and the system asks
/// them first, once, for the microphone or for this Mac's sound. The clip
/// is a WAV file in a folder of the app's own, which is what
/// `kobo musicstand score` is given; recording again replaces it.
@MainActor
final class Listener: ObservableObject {
    /// One for the app: a recording goes on while the owner looks at
    /// another panel, and is there when they come back.
    static let shared = Listener()

    /// Where the music comes from.
    enum Source: Hashable {
        case microphone
        /// Everything this Mac plays.
        case mac
        /// One app's sound, by its process ID, with the name it shows.
        case app(pid_t, String)
    }

    @Published var source: Source = .microphone
    @Published private(set) var recording = false
    /// How loud it is now, from 0 to 1, for the meter.
    @Published private(set) var level: Float = 0
    @Published private(set) var began: Date?
    /// The clip recorded or chosen, once there is one.
    @Published private(set) var clip: URL?
    @Published private(set) var seconds: TimeInterval = 0
    @Published private(set) var problem = ""
    /// The apps playing sound now, which can be listened to one at a time.
    @Published private(set) var playing: [(pid: pid_t, name: String)] = []

    private var writer: ClipWriter?
    private var engine: AVAudioEngine?
    private var tap: AnyObject?
    private var meter: Timer?

    /// Whether this Mac can record another app's sound: a process tap
    /// needs macOS 14.2.
    static var canHearThisMac: Bool {
        if #available(macOS 14.2, *) { return true }
        return false
    }

    private static var folder: URL {
        FileManager.default.temporaryDirectory.appendingPathComponent("Cobalt Listening", isDirectory: true)
    }

    /// Puts the listener in a state to draw, for the window's renders.
    func pretend(recording: Bool = false, level: Float = 0, seconds: TimeInterval = 0, clip: URL? = nil, playing: [(pid: pid_t, name: String)] = [], source: Source = .microphone) {
        self.recording = recording
        self.level = level
        self.seconds = seconds
        self.clip = clip
        self.playing = playing
        self.source = source
        began = recording ? Date() : nil
        problem = ""
    }

    /// Looks again at which apps are playing sound.
    func lookForPlaying() {
        guard #available(macOS 14.2, *) else { return }
        playing = SoundTap.playingApps()
        if case .app(let pid, _) = source, !playing.contains(where: { $0.pid == pid }) {
            source = .mac
        }
    }

    /// Uses a recording the owner already has.
    func use(file: URL) {
        guard !recording else { return }
        problem = ""
        clip = file
        seconds = (try? AVAudioFile(forReading: file)).map { Double($0.length) / $0.fileFormat.sampleRate } ?? 0
    }

    func forget() {
        guard !recording else { return }
        clip = nil
        seconds = 0
    }

    func start() async {
        guard !recording else { return }
        problem = ""
        try? FileManager.default.createDirectory(at: Self.folder, withIntermediateDirectories: true)
        let file = Self.folder.appendingPathComponent("Recording.wav")
        try? FileManager.default.removeItem(at: file)
        do {
            switch source {
            case .microphone:
                guard await Self.microphoneAllowed() else {
                    problem = "Cobalt may not use the microphone. Allow it in System Settings, Privacy & Security, Microphone."
                    return
                }
                try startMicrophone(writing: file)
            case .mac:
                try startTap(process: nil, writing: file)
            case .app(let pid, _):
                try startTap(process: pid, writing: file)
            }
        } catch {
            stopEverything()
            problem = (error as? ListeningError)?.sentence ?? "Recording could not start: \(error.localizedDescription)"
            return
        }
        clip = nil
        recording = true
        began = Date()
        meter = Timer.scheduledTimer(withTimeInterval: 0.1, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self, let writer = self.writer else { return }
                self.level = writer.takeLevel()
                self.seconds = writer.seconds
            }
        }
    }

    func stop() {
        guard recording else { return }
        let file = writer?.url
        let length = writer?.seconds ?? 0
        stopEverything()
        recording = false
        level = 0
        if let file, length >= 1 {
            clip = file
            seconds = length
        } else {
            problem = "Nothing was heard. Record for a little longer, or check that the sound is playing."
        }
    }

    private func stopEverything() {
        meter?.invalidate()
        meter = nil
        if let engine {
            engine.inputNode.removeTap(onBus: 0)
            engine.stop()
        }
        engine = nil
        if #available(macOS 14.2, *), let tap = tap as? SoundTap {
            tap.stop()
        }
        tap = nil
        writer?.close()
        writer = nil
    }

    private static func microphoneAllowed() async -> Bool {
        switch AVCaptureDevice.authorizationStatus(for: .audio) {
        case .authorized: return true
        case .notDetermined: return await AVCaptureDevice.requestAccess(for: .audio)
        default: return false
        }
    }

    private func startMicrophone(writing file: URL) throws {
        let engine = AVAudioEngine()
        let input = engine.inputNode
        let format = input.outputFormat(forBus: 0)
        guard format.sampleRate > 0, format.channelCount > 0 else { throw ListeningError.noMicrophone }
        let writer = try ClipWriter(url: file, format: format)
        input.installTap(onBus: 0, bufferSize: 4096, format: format) { buffer, _ in
            writer.write(buffer)
        }
        try engine.start()
        self.engine = engine
        self.writer = writer
    }

    private func startTap(process: pid_t?, writing file: URL) throws {
        guard #available(macOS 14.2, *) else { throw ListeningError.tooOld }
        let tap = SoundTap()
        let writer = try tap.start(process: process, writing: file)
        self.tap = tap
        self.writer = writer
    }
}

/// Why recording could not start, in the owner's words.
enum ListeningError: Error {
    case noMicrophone
    case tooOld
    case refused(OSStatus)
    case noFormat

    var sentence: String {
        switch self {
        case .noMicrophone: return "This Mac has no microphone to record from."
        case .tooOld: return "Recording this Mac's sound needs macOS 14.2 or later."
        case .refused: return "This Mac's sound could not be recorded. Allow Cobalt in System Settings, Privacy & Security, Screen & System Audio Recording, then try again."
        case .noFormat: return "This Mac's sound could not be read."
        }
    }
}

/// Writes what is heard to a WAV file and keeps how loud it was, from
/// whichever thread the sound arrives on.
final class ClipWriter: @unchecked Sendable {
    let url: URL
    /// Let go of to close it: the file finishes its header when released.
    private var file: AVAudioFile?
    private let lock = NSLock()
    private var loudest: Float = 0
    private var frames: AVAudioFramePosition = 0
    private let rate: Double

    init(url: URL, format: AVAudioFormat) throws {
        self.url = url
        rate = format.sampleRate
        // Sixteen-bit WAV: what every model reads, at half the size of the
        // floating-point samples the system hands over.
        let settings: [String: Any] = [
            AVFormatIDKey: kAudioFormatLinearPCM,
            AVSampleRateKey: format.sampleRate,
            AVNumberOfChannelsKey: format.channelCount,
            AVLinearPCMBitDepthKey: 16,
            AVLinearPCMIsFloatKey: false,
            AVLinearPCMIsBigEndianKey: false,
        ]
        file = try AVAudioFile(forWriting: url, settings: settings, commonFormat: format.commonFormat, interleaved: format.isInterleaved)
    }

    func write(_ buffer: AVAudioPCMBuffer) {
        var peak: Float = 0
        if let channel = buffer.floatChannelData?[0] {
            let stride = buffer.stride
            for index in Swift.stride(from: 0, to: Int(buffer.frameLength) * stride, by: stride) {
                peak = max(peak, abs(channel[index]))
            }
        }
        lock.lock()
        defer { lock.unlock() }
        guard let file else { return }
        try? file.write(from: buffer)
        frames += AVAudioFramePosition(buffer.frameLength)
        loudest = max(loudest, peak)
    }

    /// The loudest moment since the last time it was asked, on a scale a
    /// meter reads well: decibels from -50 to 0 as 0 to 1.
    func takeLevel() -> Float {
        lock.lock()
        let peak = loudest
        loudest = 0
        lock.unlock()
        guard peak > 0 else { return 0 }
        return max(0, min(1, (20 * log10(peak) + 50) / 50))
    }

    var seconds: TimeInterval {
        lock.lock()
        defer { lock.unlock() }
        return Double(frames) / rate
    }

    func close() {
        lock.lock()
        file = nil
        lock.unlock()
    }
}

/// This Mac's sound, or one app's, through a Core Audio process tap and a
/// private aggregate device that carries it.
///
/// The tap leaves the sound playing as it was; it only listens. Everything
/// made here is private to Cobalt and taken away by `stop`.
@available(macOS 14.2, *)
final class SoundTap {
    private var tapID = AudioObjectID(kAudioObjectUnknown)
    private var deviceID = AudioObjectID(kAudioObjectUnknown)
    private var procID: AudioDeviceIOProcID?
    private let queue = DispatchQueue(label: "Cobalt listening")

    /// The apps playing sound now, by the name each shows, Cobalt excepted.
    static func playingApps() -> [(pid: pid_t, name: String)] {
        let processes: [AudioObjectID] = (try? array(AudioObjectID(kAudioObjectSystemObject), kAudioHardwarePropertyProcessObjectList)) ?? []
        var found: [(pid: pid_t, name: String)] = []
        let me = ProcessInfo.processInfo.processIdentifier
        for process in processes {
            guard let running: UInt32 = try? value(process, kAudioProcessPropertyIsRunningOutput), running != 0,
                  let pid: pid_t = try? value(process, kAudioProcessPropertyPID), pid != me,
                  let app = NSRunningApplication(processIdentifier: pid), let name = app.localizedName,
                  !found.contains(where: { $0.pid == pid })
            else { continue }
            found.append((pid, name))
        }
        return found.sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
    }

    func start(process: pid_t?, writing file: URL) throws -> ClipWriter {
        let description: CATapDescription
        if let process {
            var pid = process
            var object = AudioObjectID(kAudioObjectUnknown)
            var size = UInt32(MemoryLayout<AudioObjectID>.size)
            var address = Self.address(kAudioHardwarePropertyTranslatePIDToProcessObject)
            let status = AudioObjectGetPropertyData(AudioObjectID(kAudioObjectSystemObject), &address, UInt32(MemoryLayout<pid_t>.size), &pid, &size, &object)
            guard status == noErr, object != kAudioObjectUnknown else { throw ListeningError.refused(status) }
            description = CATapDescription(stereoMixdownOfProcesses: [object])
        } else {
            description = CATapDescription(stereoGlobalTapButExcludeProcesses: [])
        }
        description.uuid = UUID()
        description.muteBehavior = .unmuted
        description.isPrivate = true
        var status = AudioHardwareCreateProcessTap(description, &tapID)
        guard status == noErr else { throw ListeningError.refused(status) }

        let output: AudioObjectID = try Self.value(AudioObjectID(kAudioObjectSystemObject), kAudioHardwarePropertyDefaultSystemOutputDevice)
        let outputUID: CFString = try Self.value(output, kAudioDevicePropertyDeviceUID)
        let aggregate: [String: Any] = [
            kAudioAggregateDeviceNameKey: "Cobalt listening",
            kAudioAggregateDeviceUIDKey: UUID().uuidString,
            kAudioAggregateDeviceMainSubDeviceKey: outputUID as String,
            kAudioAggregateDeviceIsPrivateKey: true,
            kAudioAggregateDeviceIsStackedKey: false,
            kAudioAggregateDeviceTapAutoStartKey: true,
            kAudioAggregateDeviceSubDeviceListKey: [[kAudioSubDeviceUIDKey: outputUID as String]],
            kAudioAggregateDeviceTapListKey: [[
                kAudioSubTapDriftCompensationKey: true,
                kAudioSubTapUIDKey: description.uuid.uuidString,
            ]],
        ]
        status = AudioHardwareCreateAggregateDevice(aggregate as CFDictionary, &deviceID)
        guard status == noErr else {
            stop()
            throw ListeningError.refused(status)
        }

        var stream: AudioStreamBasicDescription = try Self.value(tapID, kAudioTapPropertyFormat)
        guard let format = AVAudioFormat(streamDescription: &stream) else {
            stop()
            throw ListeningError.noFormat
        }
        let writer = try ClipWriter(url: file, format: format)
        status = AudioDeviceCreateIOProcIDWithBlock(&procID, deviceID, queue) { _, input, _, _, _ in
            guard let buffer = AVAudioPCMBuffer(pcmFormat: format, bufferListNoCopy: input, deallocator: nil) else { return }
            writer.write(buffer)
        }
        guard status == noErr else {
            stop()
            throw ListeningError.refused(status)
        }
        status = AudioDeviceStart(deviceID, procID)
        guard status == noErr else {
            stop()
            throw ListeningError.refused(status)
        }
        return writer
    }

    func stop() {
        if deviceID != kAudioObjectUnknown {
            if let procID {
                AudioDeviceStop(deviceID, procID)
                AudioDeviceDestroyIOProcID(deviceID, procID)
            }
            AudioHardwareDestroyAggregateDevice(deviceID)
        }
        if tapID != kAudioObjectUnknown {
            AudioHardwareDestroyProcessTap(tapID)
        }
        procID = nil
        deviceID = AudioObjectID(kAudioObjectUnknown)
        tapID = AudioObjectID(kAudioObjectUnknown)
    }

    private static func address(_ selector: AudioObjectPropertySelector) -> AudioObjectPropertyAddress {
        AudioObjectPropertyAddress(mSelector: selector, mScope: kAudioObjectPropertyScopeGlobal, mElement: kAudioObjectPropertyElementMain)
    }

    private static func value<Value>(_ object: AudioObjectID, _ selector: AudioObjectPropertySelector) throws -> Value {
        var address = address(selector)
        var size = UInt32(MemoryLayout<Value>.size)
        let pointer = UnsafeMutableRawPointer.allocate(byteCount: Int(size), alignment: MemoryLayout<Value>.alignment)
        defer { pointer.deallocate() }
        let status = AudioObjectGetPropertyData(object, &address, 0, nil, &size, pointer)
        guard status == noErr else { throw ListeningError.refused(status) }
        return pointer.load(as: Value.self)
    }

    private static func array(_ object: AudioObjectID, _ selector: AudioObjectPropertySelector) throws -> [AudioObjectID] {
        var address = address(selector)
        var size: UInt32 = 0
        var status = AudioObjectGetPropertyDataSize(object, &address, 0, nil, &size)
        guard status == noErr else { throw ListeningError.refused(status) }
        var items = [AudioObjectID](repeating: AudioObjectID(kAudioObjectUnknown), count: Int(size) / MemoryLayout<AudioObjectID>.size)
        status = AudioObjectGetPropertyData(object, &address, 0, nil, &size, &items)
        guard status == noErr else { throw ListeningError.refused(status) }
        return items
    }
}
