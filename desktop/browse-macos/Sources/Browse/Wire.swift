import CoreGraphics
import Foundation

/// One message between the window and the broker, as in engine/src/wire.rs.
struct Msg: Equatable {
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
}

/// A picture of the page, if its size and its bytes agree.
struct Frame {
    let top, high: Double
    let image: CGImage

    init?(_ m: Msg) {
        let (w, h) = (Int(m.number(2)), Int(m.number(3)))
        guard m.fields.count == 6, (1...20000).contains(w), (1...20000).contains(h),
              m.fields[5].count == w * h * 3,
              let from = CGDataProvider(data: m.fields[5] as CFData),
              let image = CGImage(
                width: w, height: h, bitsPerComponent: 8, bitsPerPixel: 24, bytesPerRow: w * 3,
                space: CGColorSpace(name: CGColorSpace.sRGB)!,
                bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.none.rawValue),
                provider: from, decode: nil, shouldInterpolate: false, intent: .defaultIntent)
        else { return nil }
        (top, high, self.image) = (m.number(0), m.number(1), image)
    }
}
