import Foundation

/// One message between the window and the broker, as in engine/src/wire.rs.
struct Msg: Equatable {
    /// More fields than this are not read there, and whoever sends them is not
    /// heard any more.
    static let mostFields = 1 << 16
    var kind: Character
    var tab: UInt32
    var fields: [Data] = []

    init(_ kind: Character, _ tab: UInt32, _ fields: [String] = []) {
        self.kind = kind
        self.tab = tab
        self.fields = fields.map { Data($0.utf8) }
    }
    func text(_ at: Int) -> String {
        at < fields.count ? String(decoding: fields[at], as: UTF8.self) : ""
    }
    func number(_ at: Int) -> Double { Double(text(at)) ?? 0 }

    var bytes: Data {
        func four(_ n: Int) -> [UInt8] { withUnsafeBytes(of: UInt32(n).bigEndian) { Array($0) } }
        var out = Data(four(5 + fields.reduce(0) { $0 + $1.count + 4 }))
        out.append(kind.asciiValue ?? 0)
        out.append(contentsOf: four(Int(tab)))
        for f in fields {
            out.append(contentsOf: four(f.count))
            out.append(f)
        }
        return out
    }

    /// Reads what comes after the length. Nothing that does not add up is
    /// taken for a message.
    init?(body: Data) {
        let b = [UInt8](body.prefix(5))
        guard b.count == 5 else { return nil }
        kind = Character(UnicodeScalar(b[0]))
        tab = b[1...4].reduce(0) { $0 << 8 | UInt32($1) }
        var at = body.startIndex + 5
        while at < body.endIndex {
            guard body.endIndex - at >= 4 else { return nil }
            let size = body[at..<at + 4].reduce(0) { $0 << 8 | Int($1) }
            at += 4
            guard body.endIndex - at >= size else { return nil }
            fields.append(body.subdata(in: at..<at + size))
            at += size
        }
    }

    /// A single message can span many pipe reads, especially a PDF or tile.
    static func receive(_ from: FileHandle) -> (Msg, Int)? {
        guard let head = read(4, from) else { return nil }
        let size = head.reduce(0) { $0 << 8 | Int($1) }
        guard (5...(128 << 20)).contains(size), let body = read(size, from), let m = Msg(body: body) else { return nil }
        return (m, size)
    }
    /// Straight into one piece of memory: a tile comes in a hundred parts.
    private static func read(_ size: Int, _ from: FileHandle) -> Data? {
        guard let all = malloc(size) else { return nil }
        var have = 0
        while have < size {
            let more = Darwin.read(from.fileDescriptor, all + have, size - have)
            if more < 0, errno == EINTR { continue }
            guard more > 0 else {
                free(all)
                return nil
            }
            have += more
        }
        return Data(bytesNoCopy: all, count: size, deallocator: .free)
    }
}
