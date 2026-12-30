import CoreMIDI
import Foundation

/// Messages used by the reader. A port appears before the owner chooses a tool.
enum ReaderMessage: Equatable {
    case selected
    case note(UInt8, UInt8, UInt8)
    case silence

    var startsNote: Bool {
        if case let .note(status, _, velocity) = self { return status & 0xf0 == 0x90 && velocity > 0 }
        return false
    }
}

/// Packets can contain several messages, running status, or part of a message.
/// Only the melodic and percussion channels of the reader reach the instrument.
struct ReaderDecoder {
    private var status: UInt8 = 0
    private var first: UInt8?

    mutating func take(_ byte: UInt8) -> ReaderMessage? {
        if byte >= 0xf8 { return nil }
        if byte >= 0x80 {
            status = byte
            first = nil
            return nil
        }
        guard [0x80, 0x89, 0x90, 0x99, 0xb0].contains(status) else { return nil }
        guard let data = first else { first = byte; return nil }
        first = nil
        if status == 0xb0 {
            if data == 123 && byte == 0 { return .selected }
            if data == 120 { return .silence }
            return nil
        }
        return .note(status, data, byte)
    }
}

struct KeysSession {
    private(set) var dismissed = false

    mutating func close() { dismissed = true }

    mutating func shouldOpen(for message: ReaderMessage, automatic: Bool) -> Bool {
        if message == .selected { dismissed = false }
        return automatic && !dismissed && (message == .selected || message.startsNote)
    }
}

@MainActor
final class ReaderMIDI {
    private var client = MIDIClientRef()
    private var port = MIDIPortRef()
    private var source = MIDIEndpointRef()
    private var decoder = ReaderDecoder()
    private var generation = 0
    var changed: ((String?) -> Void)?
    var receive: ((ReaderMessage) -> Void)?
    private(set) var name: String?

    static func accepts(manufacturer: String, product: String) -> Bool {
        manufacturer == "Cobalt" && (product == "Kobo reader" || product.hasPrefix("Cobalt on "))
    }

    func start() {
        guard client == 0 else { return }
        guard MIDIClientCreateWithBlock("Cobalt Keys" as CFString, &client, { [weak self] _ in
            DispatchQueue.main.async { self?.scan() }
        }) == noErr else { return }
        guard MIDIInputPortCreateWithBlock(client, "Kobo" as CFString, &port, { [weak self] list, context in
            let token = Int(bitPattern: context)
            // CoreMIDI owns the variable-length packet list only during this callback.
            guard let start = MemoryLayout<MIDIPacketList>.offset(of: \.packet),
                  let data = MemoryLayout<MIDIPacket>.offset(of: \.data) else { return }
            var packet = UnsafeRawPointer(list).advanced(by: start).assumingMemoryBound(to: MIDIPacket.self)
            var bytes: [UInt8] = []
            for _ in 0..<list.pointee.numPackets {
                let first = UnsafeRawPointer(packet).advanced(by: data).assumingMemoryBound(to: UInt8.self)
                bytes.append(contentsOf: UnsafeBufferPointer(start: first, count: Int(packet.pointee.length)))
                packet = UnsafePointer(MIDIPacketNext(packet))
            }
            DispatchQueue.main.async { [bytes] in self?.deliver(bytes, token: token) }
        }) == noErr else { stop(); return }
        scan()
    }

    private func deliver(_ bytes: [UInt8], token: Int) {
        guard token == generation, source != 0 else { return }
        for byte in bytes {
            if let event = decoder.take(byte) { receive?(event) }
        }
    }

    private func property(_ endpoint: MIDIEndpointRef, _ key: CFString) -> String {
        var value: Unmanaged<CFString>?
        guard MIDIObjectGetStringProperty(endpoint, key, &value) == noErr, let value else { return "" }
        return value.takeRetainedValue() as String
    }

    private func scan() {
        guard port != 0 else { return }
        let available = (0..<MIDIGetNumberOfSources()).map { MIDIGetSource($0) }.filter { endpoint in
            var offline: Int32 = 0
            MIDIObjectGetIntegerProperty(endpoint, kMIDIPropertyOffline, &offline)
            return offline == 0 && Self.accepts(
                manufacturer: property(endpoint, kMIDIPropertyManufacturer),
                product: property(endpoint, kMIDIPropertyName))
        }
        if available.contains(source) { return }
        if source != 0 {
            MIDIPortDisconnectSource(port, source)
            source = 0
            name = nil
            decoder = ReaderDecoder()
            changed?(nil)
        }
        generation += 1
        guard let next = available.first,
              MIDIPortConnectSource(port, next, UnsafeMutableRawPointer(bitPattern: generation)) == noErr else { return }
        source = next
        name = property(source, kMIDIPropertyDisplayName)
        changed?(name)
    }

    func stop() {
        if source != 0 { MIDIPortDisconnectSource(port, source) }
        if port != 0 { MIDIPortDispose(port) }
        if client != 0 { MIDIClientDispose(client) }
        source = 0
        port = 0
        client = 0
        name = nil
        decoder = ReaderDecoder()
    }
}
