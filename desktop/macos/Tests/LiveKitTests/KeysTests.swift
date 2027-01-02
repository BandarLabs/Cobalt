import Testing
@testable import LiveKit

struct KeysTests {
    @Test @MainActor func onlyPhysicalReaderSourcesAreSelected() {
        for name in ["Kobo reader", "Cobalt on Clara BW", "Cobalt on Libra Colour"] {
            #expect(ReaderMIDI.accepts(manufacturer: "Cobalt", product: name))
        }
        #expect(!ReaderMIDI.accepts(manufacturer: "Other", product: "Kobo reader"))
        #expect(!ReaderMIDI.accepts(manufacturer: "Cobalt", product: "Cobalt Organ"))
    }

    @Test func cachedNamesFollowOnlyTheMatchingUSBReader() {
        let clara = ReaderUSB(location: 1, serial: "cobalt123", product: "Cobalt on Clara BW")
        let libra = ReaderUSB(location: 2, serial: "cobalt456", product: "Cobalt on Libra Colour")
        func label(_ device: String, _ entity: String, _ reader: ReaderUSB) -> String? {
            ReaderUSB.replacement(device: device, entity: entity, location: reader.location,
                                  serial: reader.serial, readers: [libra, clara])
        }
        let old = "Kobo reader"
        #expect(label(old, old, clara) == clara.product)
        #expect(label(old, old, libra) == libra.product)
        #expect(label(old, clara.product, clara) == clara.product)
        #expect(label(clara.product, old, clara) == clara.product)
        #expect(label(clara.product, clara.product, clara) == nil)
        #expect(label("My reader", old, clara) == nil)
        #expect(label(old, "Studio", clara) == nil)
        #expect(label(old, libra.product, clara) == nil)
    }

    @Test func missingAmbiguousAndStaleDescriptorsCannotRenamePorts() {
        let reader = ReaderUSB(location: 1, serial: "cobalt123", product: "Cobalt on Tolino Shine 5")
        func label(_ readers: [ReaderUSB]) -> String? {
            ReaderUSB.replacement(device: "Kobo reader", entity: "Kobo reader", location: 1,
                                  serial: "cobalt123", readers: readers)
        }
        #expect(label([reader]) == reader.product)
        #expect(label([]) == nil)
        #expect(label([reader, reader]) == nil)
        #expect(label([ReaderUSB(location: 2, serial: reader.serial, product: reader.product)]) == nil)
        #expect(label([ReaderUSB(location: 1, serial: "cobalt456", product: reader.product)]) == nil)
        for invalid in ["Kobo reader", "Cobalt on ", "Cobalt on X\nY", "Another device"] {
            #expect(label([ReaderUSB(location: 1, serial: reader.serial, product: invalid)]) == nil)
        }
    }

    @Test func messagesCanSharePacketsAndCrossBoundaries() {
        var decoder = ReaderDecoder()
        let first: [UInt8] = [0xb0, 123, 0, 0x90, 60, 0xf8]
        #expect(first.compactMap { decoder.take($0) } == [.selected])
        let rest: [UInt8] = [90, 60, 0, 0x99, 42, 100, 0x89, 42, 0, 0xb0, 120, 0]
        let notes = rest.compactMap { decoder.take($0) }
        #expect(notes == [.note(144, 60, 90), .note(144, 60, 0),
                          .note(153, 42, 100), .note(137, 42, 0), .silence])
        #expect(!notes[1].startsNote)
        #expect(!notes[3].startsNote)
    }

    @Test func unrelatedAndTruncatedMessagesDoNotStartPlayback() {
        var decoder = ReaderDecoder()
        let bytes: [UInt8] = [0, 60, 100, 0x91, 60, 88, 0xb0, 7, 100, 0xf0, 90, 1, 2, 0xf7, 0x90, 49]
        #expect(bytes.compactMap { decoder.take($0) }.isEmpty)
    }

    @Test func chooseMidiOrPlayOnAnOlderReaderAndRespectWindowClose() {
        var session = KeysSession()
        func opens(_ event: ReaderMessage, automatic: Bool) -> Bool {
            session.shouldOpen(for: event, automatic: automatic)
        }
        let strike = ReaderMessage.note(0x90, 60, 100)
        #expect(!opens(.silence, automatic: true))
        #expect(!opens(.note(0x80, 60, 0), automatic: true))
        #expect(opens(strike, automatic: true))
        session.close()
        #expect(!opens(strike, automatic: true))
        #expect(opens(.selected, automatic: true))
        #expect(!opens(.selected, automatic: false))
        #expect(!opens(strike, automatic: false))
    }

    @Test func padsAndSequencerUseTheSameKit() {
        let kick = Strike(input: 48, sequencer: false)
        #expect(kick.pitch(.piano) == 48)
        #expect(kick.pitch(.pads) == 36)
        #expect(Strike(input: 50, sequencer: false).pitch(.pads) == 38)
        #expect(Strike(input: 42, sequencer: true).pitch(.pads) == 42)
        #expect(Strike(input: 46, sequencer: true).pitch(.piano) == 46)
        #expect(Kit.electronic.program == 24)
        #expect(Kit.machine.program == 25)
    }
}
