import Foundation
import IOKit

/// A live USB descriptor. CoreMIDI can keep both the old model and the old
/// names across firmware upgrades, even on a newly connected reader.
struct ReaderUSB {
    let location: UInt32
    let serial: String
    let product: String

    static let legacy = "Kobo reader"

    static func replacement(device: String, entity: String, location: UInt32, serial: String,
                            readers: [ReaderUSB]) -> String? {
        guard device == legacy || entity == legacy, location != 0, serial.hasPrefix("cobalt") else { return nil }
        let matches = readers.filter { $0.location == location && $0.serial == serial }
        guard matches.count == 1, let product = matches.first?.product,
              product.hasPrefix("Cobalt on "), product.count > "Cobalt on ".count,
              product == product.trimmingCharacters(in: .whitespacesAndNewlines),
              product.rangeOfCharacter(from: .controlCharacters) == nil,
              device == legacy || device == product,
              entity == legacy || entity == product else { return nil }
        return product
    }

    static func connected() -> [ReaderUSB] {
        var iterator: io_iterator_t = 0
        guard IOServiceGetMatchingServices(kIOMainPortDefault, IOServiceMatching("IOUSBHostDevice"),
                                           &iterator) == KERN_SUCCESS else { return [] }
        defer { IOObjectRelease(iterator) }
        var readers: [ReaderUSB] = []
        while true {
            let entry = IOIteratorNext(iterator)
            if entry == 0 { break }
            defer { IOObjectRelease(entry) }
            func value(_ key: String) -> Any? {
                IORegistryEntryCreateCFProperty(entry, key as CFString, kCFAllocatorDefault, 0)?.takeRetainedValue()
            }
            // The composite gadget IDs from kobo-abi are shared by other Linux devices.
            guard value("idVendor") as? UInt16 == 0x1d6b, value("idProduct") as? UInt16 == 0x0104,
                  value("USB Vendor Name") as? String == "Cobalt",
                  let location = value("locationID") as? UInt32,
                  let serial = value("USB Serial Number") as? String,
                  let product = value("USB Product Name") as? String else { continue }
            readers.append(ReaderUSB(location: location, serial: serial, product: product))
        }
        return readers
    }
}
