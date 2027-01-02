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
        manufacturer == "Cobalt" && (product == ReaderUSB.legacy || product.hasPrefix("Cobalt on "))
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

    private func property(_ object: MIDIObjectRef, _ key: CFString) -> String {
        var value: Unmanaged<CFString>?
        guard MIDIObjectGetStringProperty(object, key, &value) == noErr, let value else { return "" }
        return value.takeRetainedValue() as String
    }

    private func displayName(_ endpoint: MIDIEndpointRef) -> String {
        let display = property(endpoint, kMIDIPropertyDisplayName)
        var entity = MIDIEntityRef()
        var device = MIDIDeviceRef()
        guard MIDIEndpointGetEntity(endpoint, &entity) == noErr, entity != 0,
              MIDIEntityGetDevice(entity, &device) == noErr, device != 0,
              MIDIDeviceGetNumberOfEntities(device) == 1,
              property(device, kMIDIPropertyManufacturer) == "Cobalt" else { return display }
        let deviceName = property(device, kMIDIPropertyName)
        let entityName = property(entity, kMIDIPropertyName)
        var location: Int32 = 0
        var offline: Int32 = 0
        guard deviceName == ReaderUSB.legacy || entityName == ReaderUSB.legacy,
              MIDIObjectGetIntegerProperty(device, kMIDIPropertyOffline, &offline) == noErr, offline == 0,
              MIDIObjectGetIntegerProperty(device, "USBLocationID" as CFString, &location) == noErr,
              let product = ReaderUSB.replacement(
                device: deviceName, entity: entityName, location: UInt32(bitPattern: location),
                serial: property(device, "SerialNumber" as CFString), readers: ReaderUSB.connected())
        else { return display }

        // Both ports inherit their names. Only repair the factory default.
        // Setting a name can trigger another scan, or update the entity too.
        for object in [device, entity] where property(object, kMIDIPropertyName) == ReaderUSB.legacy {
            if MIDIObjectSetStringProperty(object, kMIDIPropertyName, product as CFString) != noErr { break }
        }
        // Keys can still show the live model if CoreMIDI refuses the change.
        return product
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
        let names = available.map { ($0, displayName($0)) }
        if let current = names.first(where: { $0.0 == source }) {
            if name != current.1 {
                name = current.1
                changed?(name)
            }
            return
        }
        if source != 0 {
            MIDIPortDisconnectSource(port, source)
            source = 0
            name = nil
            decoder = ReaderDecoder()
            changed?(nil)
        }
        generation += 1
        guard let (next, label) = names.first,
              MIDIPortConnectSource(port, next, UnsafeMutableRawPointer(bitPattern: generation)) == noErr else { return }
        source = next
        name = label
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
