import Accelerate
import AppKit
import IOSurface

/// A piece of the page, painted and ready for the graphics processor. Whatever
/// does not add up is none.
struct Tile {
    struct Place: Hashable { let sheet, row: Int }
    /// The highest a page may send.
    static let high = 512

    let plan: Int
    let place: Place
    /// In dots from the corner of its sheet.
    let rect: CGRect
    let isOpaque: Bool
    /// Only some rows of one that is there already.
    let isPart: Bool
    private(set) var surface: IOSurface?
    /// What was shown before the last rows came, to be written on next, and
    /// the rows in which it is older.
    private var spare: (surface: IOSurface, old: Range<Int>)?
    let color: CGColor?
    /// Whether something is painted at a place of its sheet, given in dots.
    func covers(_ p: CGPoint) -> Bool {
        guard rect.contains(p) else { return false }
        guard !isOpaque, let s = surface else { return isOpaque }
        s.lock(options: .readOnly, seed: nil)
        defer { s.unlock(options: .readOnly, seed: nil) }
        let (x, y) = (Int(p.x - rect.minX), Int(p.y - rect.minY))
        guard x < s.width, y < s.height else { return false }
        return s.baseAddress.load(fromByteOffset: y * s.bytesPerRow + x * 4 + 3, as: UInt8.self) > 25
    }
    /// With what it keeps to be written on next.
    var bytes: Int { Self.bytes(surface) + Self.bytes(spare?.surface) }
    private static func bytes(_ s: IOSurface?) -> Int { s.map { $0.bytesPerRow * $0.height } ?? 0 }
    var hasSpare: Bool { spare != nil }
    /// Nothing of it has changed for a while. The next time begins anew.
    mutating func rests() { spare = nil }
    /// All that it has in memory.
    var surfaces: [IOSurface] { [surface, spare?.surface].compactMap { $0 } }

    /// Not on the main thread, as there are megabytes to go through.
    init?(_ m: Msg, _ boards: Boards? = nil) {
        // It has its pixels with it, or they lie where the page has put them.
        let made = m.fields.count == 10 ? boards?.read(m) { Tile(m, $0) } : m.fields.count == 9 ? Tile(m, m.fields[8]) : nil
        guard let made else { return nil }
        self = made
    }
    private init?(_ m: Msg, _ data: Data) {
        guard let plan = Int(m.text(0)), let sheet = Int(m.text(1)), let row = Int(m.text(2)),
              (0..<100_000).contains(sheet), (0..<100_000).contains(row) else { return nil }
        let n = (3...6).compactMap { Int(m.text($0)) }
        guard n.count == 4, (0..<20_000).contains(n[0]), (row * Self.high..<(row + 1) * Self.high).contains(n[1]),
              (1...20_000).contains(n[2]), (1...Self.high).contains(n[3]) else { return nil }
        self.plan = plan
        place = Place(sheet: sheet, row: row)
        rect = CGRect(x: n[0], y: n[1], width: n[2], height: n[3])
        isPart = m.text(7).hasPrefix("part")
        switch m.text(7) {
        case "none" where data.isEmpty:
            (isOpaque, surface, color) = (false, nil, nil)
        case "flat" where data.count == 3:
            let c = data.map { CGFloat($0) / 255 }
            (isOpaque, surface, color) = (true, nil, CGColor(srgbRed: c[0], green: c[1], blue: c[2], alpha: 1))
        case "rgb" where data.count == n[2] * n[3] * 3, "part" where data.count == n[2] * n[3] * 3:
            guard let s = Self.surface(n[2], n[3], data, 3) else { return nil }
            (isOpaque, surface, color) = (true, s, nil)
        case "rgba" where data.count == n[2] * n[3] * 4, "part with holes" where data.count == n[2] * n[3] * 4:
            guard let s = Self.surface(n[2], n[3], data, 4) else { return nil }
            (isOpaque, surface, color) = (false, s, nil)
        default: return nil
        }
    }

    /// Puts a newer part in. The system may still show what is there, so it is
    /// written on another surface that takes its place.
    mutating func takes(_ rows: Tile) {
        guard let now = surface, let new = rows.surface, !isPart else { return }
        let left = Int(rows.rect.minX - rect.minX)
        guard left >= 0, left + new.width <= now.width else { return }
        let from = Int(rows.rect.minY - rect.minY)
        let changed = from..<from + new.height
        guard from >= 0, changed.upperBound <= now.height else { return }
        var old = 0..<now.height
        var next: IOSurface?
        if let spare, !spare.surface.isInUse, spare.surface.bytesPerRow == now.bytesPerRow {
            (next, old) = (spare.surface, spare.old)
        }
        guard let to = next ?? Self.empty(now.width, now.height), to.bytesPerRow == now.bytesPerRow else { return }
        to.lock(options: [], seed: nil)
        now.lock(options: .readOnly, seed: nil)
        new.lock(options: .readOnly, seed: nil)
        defer {
            to.unlock(options: [], seed: nil)
            now.unlock(options: .readOnly, seed: nil)
            new.unlock(options: .readOnly, seed: nil)
        }
        let row = now.bytesPerRow
        if !old.isEmpty {
            memcpy(to.baseAddress + old.lowerBound * row, now.baseAddress + old.lowerBound * row, old.count * row)
        }
        for y in 0..<new.height {
            memcpy(to.baseAddress + (from + y) * row + left * 4, new.baseAddress + y * new.bytesPerRow, new.width * 4)
        }
        surface = to
        spare = (now, changed)
    }

    private static let space = CGColorSpace(name: CGColorSpace.sRGB)?.copyPropertyList()
    private static func empty(_ w: Int, _ h: Int) -> IOSurface? {
        let s = IOSurface(properties: [
            .width: w, .height: h, .bytesPerElement: 4, .pixelFormat: kCVPixelFormatType_32BGRA,
        ])
        if let s, let space { s.setAttachment(space, forKey: kIOSurfaceColorSpace as String) }
        return s
    }
    private static func surface(_ w: Int, _ h: Int, _ data: Data, _ each: Int) -> IOSurface? {
        guard let s = empty(w, h) else { return nil }
        s.lock(options: [], seed: nil)
        defer { s.unlock(options: [], seed: nil) }
        let done = data.withUnsafeBytes { from -> vImage_Error in
            var a = vImage_Buffer(data: UnsafeMutableRawPointer(mutating: from.baseAddress!), height: UInt(h), width: UInt(w), rowBytes: w * each)
            var b = vImage_Buffer(data: s.baseAddress, height: UInt(h), width: UInt(w), rowBytes: s.bytesPerRow)
            if each == 3 { return vImageConvert_RGB888toBGRA8888(&a, nil, 255, &b, false, vImage_Flags(kvImageDoNotTile)) }
            return vImagePermuteChannels_ARGB8888(&a, &b, [2, 1, 0, 3], vImage_Flags(kvImageDoNotTile))
        }
        return done == kvImageNoError ? s : nil
    }
}

/// How the page is put together from its sheets. It comes from the page, so
/// every number in it is looked at.
struct Plan {
    struct Stick: Equatable {
        let top, bottom: Double?
        let least, most: Double
        /// How far down from its place it is on a screen, as in the engine.
        func moved(_ from: Double, _ to: Double) -> Double {
            let down = min(top.map { from - $0 } ?? 0, most)
            if down > 0 { return down }
            return min(max(bottom.map { to - $0 } ?? 0, least), 0)
        }
    }
    enum Way: Equatable { case page, screen, stick([Stick]), moved(Double, Double) }
    struct Sheet { let id: Int, way: Way, clip: CGRect? }
    enum Go: Equatable { case to(Double), by(Double) }
    /// A place where the wheel may be meant for something else than the page.
    struct Zone {
        let isStill: Bool
        let ways: String
        let rect: CGRect
    }
    struct Mark { let isStill: Bool, rect: CGRect }
    /// Where a film is seen through the page.
    struct Hole {
        let sheet: Int
        let node: UInt32
        let rect: CGRect
        let hasBar: Bool
        let fit: String
    }

    let number: Int
    let size: CGSize
    let high, scale: Double
    let ground: CGColor
    let moves: Int
    let go: Go?
    let isLocked: Bool
    let sheets: [Sheet]
    let zones: [Zone]
    let gone: [Tile.Place]
    let marks: [Mark]
    let holes: [Hole]

    init?(_ m: Msg) {
        guard m.fields.count == 14, let number = Int(m.text(0)), let moves = Int(m.text(6)) else { return nil }
        let n = (1...4).map(m.number)
        guard n.allSatisfy(\.isFinite), (1...20_000).contains(n[0]), (1...20_000).contains(n[1]),
              (0...20_000_000).contains(n[2]), (0.1...16).contains(n[3]) else { return nil }
        self.number = number
        self.moves = moves
        size = CGSize(width: n[0], height: n[1])
        (high, scale) = (n[2], n[3])
        let c = m.text(5).split(separator: ",").compactMap { Int($0) }.map { CGFloat(min(max($0, 0), 255)) / 255 }
        ground = c.count == 3 ? CGColor(srgbRed: c[0], green: c[1], blue: c[2], alpha: 1) : .white
        let to = m.text(7).split(separator: " ")
        if to.count == 2, let y = Double(to[1]), y.isFinite, abs(y) < 1e8 {
            go = to[0] == "to" ? .to(max(y, 0)) : .by(y)
        } else {
            go = nil
        }
        isLocked = m.text(8) == "1"
        func lines(_ at: Int, _ most: Int) -> [[Substring]] {
            m.text(at).split(separator: "\n").prefix(most).map { $0.split(separator: " ") }
        }
        func rect(_ s: ArraySlice<Substring>) -> CGRect? {
            let v = s.compactMap { Double($0) }.map { min(max($0, -1e8), 1e8) }
            guard v.count == 4, v.allSatisfy(\.isFinite), v[2] >= v[0], v[3] >= v[1] else { return nil }
            return CGRect(x: v[0], y: v[1], width: v[2] - v[0], height: v[3] - v[1])
        }
        sheets = lines(9, 200).compactMap { l in
            guard l.count >= 2, let id = Int(l[0]) else { return nil }
            var way = Way.page
            if l[1] == "screen" { way = .screen }
            if l[1].hasPrefix("moved:") {
                let v = l[1].dropFirst(6).split(separator: ",").compactMap { Double($0) }
                guard v.count == 2, v.allSatisfy({ $0.isFinite && abs($0) < 1e8 }) else { return nil }
                way = .moved(v[0], v[1])
            }
            if l[1].hasPrefix("stick:") {
                way = .stick(l[1].dropFirst(6).split(separator: ";").compactMap { s in
                    let v = s.split(separator: ",").map { Double($0) }
                    guard v.count == 4, let least = v[2], let most = v[3],
                          v.allSatisfy({ $0?.isFinite ?? true }), least <= 0, most >= 0 else { return nil }
                    return Stick(top: v[0], bottom: v[1], least: least, most: most)
                })
            }
            return Sheet(id: id, way: way, clip: l.count > 2 ? rect(l[2].split(separator: ",")[...]) : nil)
        }
        zones = lines(10, 400).compactMap { l in
            guard l.count == 6, let r = rect(l[2...]) else { return nil }
            return Zone(isStill: l[0] == "s", ways: String(l[1]), rect: r)
        }
        gone = Self.places(m.text(11))
        marks = lines(12, 3000).compactMap { l in
            let v = l.dropFirst().compactMap { Double($0) }
            guard l.count == 5, v.count == 4, v.allSatisfy({ $0.isFinite && abs($0) < 1e8 }) else { return nil }
            return Mark(isStill: l[0] == "s", rect: CGRect(x: v[0], y: v[1], width: max(v[2], 0), height: max(v[3], 0)))
        }
        holes = lines(13, 100).compactMap { l in
            guard l.count == 8, let sheet = Int(l[0]), let node = UInt32(l[1]), let r = rect(l[2..<6]) else { return nil }
            return Hole(sheet: sheet, node: node, rect: r, hasBar: l[6] == "1", fit: String(l[7]))
        }
    }
    static func places(_ text: String) -> [Tile.Place] {
        text.split(separator: " ").compactMap {
            let n = $0.split(separator: ":").compactMap { Int($0) }
            return n.count == 2 ? Tile.Place(sheet: n[0], row: n[1]) : nil
        }
    }
}
