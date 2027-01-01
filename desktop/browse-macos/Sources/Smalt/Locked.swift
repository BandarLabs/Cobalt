import AVKit
import Network

/// A film whose pieces are locked, as those are that are paid for.
///
/// Only the player of the system can open them, and it takes a film from a
/// list of parts at an address, and in no other way. So there is such a list,
/// on this computer and for this player alone: the film from where somebody
/// looks at it to its end, cut into parts of the same length. What the page has
/// given is written into them as it comes, just as locked as it was, and a part
/// that is asked for too early is held back until the page has all of it.
final class LockedFilm: PlayerFilm, InPieces {
    private var tracks: [UInt32: Track]
    private var isWhole = false, length = Double.nan
    var keys: KeyRing? {
        didSet {
            if keys !== oldValue { keys?.films.add(self) }
            settle()
        }
    }
    /// A list as the player has it. All of it is decoded alike. Where the page
    /// goes on in another quality the next one begins, and the player passes
    /// from the one to the other by itself.
    private final class List {
        let name = UUID().uuidString
        /// When the first part begins, when it is to be seen from, and how long
        /// each part is, in billionths of a second.
        let from, start, step: Int64
        let count: Int
        /// The tracks, with the address of the key of each that is locked.
        let keys: [UInt32: String]
        let kinds: [UInt32: Track.Kind]
        var item: AVPlayerItem?
        /// Where the next one takes over.
        var end: Int64?
        /// Up to where the player has been given each track.
        var given: [UInt32: Int64] = [:]
        init(from: Int64, start: Int64, step: Int64, count: Int, keys: [UInt32: String], kinds: [UInt32: Track.Kind]) {
            (self.from, self.start, self.step, self.count, self.keys, self.kinds) = (from, start, step, count, keys, kinds)
        }
        /// What comes before the place it is seen from is only decoded, and
        /// the sound there is heard by nobody.
        func fits(_ s: Track.Sample, _ kind: Track.Kind) -> Bool { s.kind.isLike(kind) || !kind.isPicture && s.end <= start }
    }
    private var list: List?, next: List?
    private var queue: AVQueuePlayer { player as! AVQueuePlayer }
    /// Where it is to go on once the player has something to show.
    private var wanted: Double?
    private var failures = 0
    private struct Question { let list: List, track: UInt32, part: Int, isHead: Bool, caller: Shelf.Caller }
    private var open: [Question] = []

    init(_ film: StreamFilm, of owner: Films) {
        (tracks, isWhole, length) = (film.tracks, film.isWhole, film.length)
        super.init(film.node, AVQueuePlayer(), of: owner)
        (volume, rate) = (film.volume, film.rate)
        (isWanted, wanted) = (film.isWanted, film.seconds)
    }
    override func end() {
        forget()
        super.end()
    }

    private func forget() {
        for l in [list, next].compactMap({ $0 }) { Shelf.shared.films[l.name] = nil }
        (list, next) = (nil, nil)
        open.forEach { $0.caller.answer(nil) }
        open = []
    }

    // MARK: What there is

    func hear(_ verb: String, _ m: Msg) -> Bool {
        let id = UInt32(m.text(2)) ?? 0
        switch verb {
        case "track":
            guard let kind = Track.Kind(m) else { return true }
            if let t = tracks[id] { t.kind = kind } else { tracks[id] = Track(kind) }
        case "samples":
            guard tracks[id]?.put(m) != nil else { return true }
        case "cut":
            _ = tracks[id]?.cut(m)
            takesBack(id, Int64(m.text(3)) ?? 0, Int64(m.text(4)) ?? 0)
        case "gone": tracks[id] = nil
        case "whole": isWhole = m.number(2) == 1
        case "length": length = m.text(2) == "inf" ? .infinity : m.number(2)
        default: return false
        }
        settle()
        return true
    }
    /// Whether there is no hole between this one and the one before.
    private func follows(_ t: Track, _ at: Int) -> Bool {
        let (a, b) = (t.all[at - 1], t.all[at])
        return b.decoded - a.decoded - a.lasts < 90_000_000
    }
    private var lead: Track? { tracks.values.first { $0.kind.isPicture } ?? tracks.values.first }
    /// The one for the player that begins at this moment, once enough is known.
    private func list(at now: Int64) -> List? {
        guard !length.isNaN, let lead, let i = begins(lead, now) else { return nil }
        let from = lead.all[i].decoded
        let step: Int64 = length < 7200 ? 1_000_000_000 : 2_000_000_000
        // Of what is still being made some hours are said to come.
        let whole = length.isFinite ? length * 1e9 - Double(from) : 14_400e9
        var (keys, kinds) = ([UInt32: String](), [UInt32: Track.Kind]())
        for (id, t) in tracks {
            guard let i = begins(t, now) else { return nil }
            let kind = t.all[t === lead ? i : t.all[i...].firstIndex { $0.shown <= now && $0.end > now } ?? i].kind
            kinds[id] = kind
            guard let key = kind.key else { keys[id] = ""; continue }
            guard let address = self.keys?.address(of: key) else { return nil }
            keys[id] = address
        }
        return List(from: from, start: now, step: step, count: max(Int((whole / Double(step) - 0.02).rounded(.up)), 1), keys: keys, kinds: kinds)
    }
    /// Has the player begin when there is what it takes, and answers what it
    /// has asked for.
    func settle() {
        if let l = list {
            // Another track has come or gone, or it is longer than was said.
            let long = length.isFinite ? Int((length * 1e9 - Double(l.from)) / Double(l.step)) : l.count
            if Set(l.keys.keys) != Set(tracks.keys) || long > l.count + 1 { return restart(at: seconds) }
        } else if let l = list(at: Int64(max(seconds, 0) * 1e9)), isEnough(l) {
            list = l
            wanted = seconds
            open(l) { [weak self] item in
                guard let self else { return }
                self.show(item)
                self.tone()
                if self.isWanted { self.player.playImmediately(atRate: Float(self.rate)) }
            }
        }
        if let list { follow(list) }
        open = open.filter { !$0.caller.isOver && !answer($0) }
    }
    /// Whether the player would have something to play at once. One that has to
    /// wait right at its beginning does not begin by itself later.
    private func isEnough(_ l: List) -> Bool {
        let first = Int((l.start - l.from) / l.step)
        return l.kinds.allSatisfy { id, kind in
            guard let t = tracks[id] else { return false }
            return (first...first + 1).allSatisfy { part($0, of: t, kind, l) != nil || $0 > 0 && isPast($0, of: t, l) }
        }
    }
    /// Whether the film is over before this part.
    private func isPast(_ part: Int, of t: Track, _ l: List) -> Bool {
        isWhole && (t.all.last?.end ?? 0) <= l.from + Int64(part) * l.step + 5_000_000
    }
    /// Looks for where the list ends as something is decoded otherwise from
    /// there on, and has the next one ready.
    private func follow(_ l: List) {
        if l.end == nil, let lead {
            let ends = tracks.compactMap { id, t -> Int64? in
                guard let own = l.kinds[id], var i = begins(t, max(Int64(max(seconds, 0) * 1e9), l.start)) else { return nil }
                while i + 1 < t.all.count, follows(t, i + 1) {
                    i += 1
                    guard !t.all[i].kind.isLike(own) else { continue }
                    // Pictures begin with one that stands for itself.
                    return t === lead ? t.all[i...].first(where: \.isKey)?.shown : t.all[i].shown
                }
                return nil
            }
            l.end = ends.min().flatMap { $0 > l.from ? $0 : nil }
            if let end = l.end { l.item?.forwardPlaybackEndTime = CMTime(value: end - l.from, timescale: 1_000_000_000) }
        }
        guard let end = l.end, next == nil, let n = list(at: end), isEnough(n) else { return }
        next = n
        open(n) { [weak self] item in
            guard let self, self.next === n else { return }
            self.queue.actionAtItemEnd = .advance
            self.queue.insert(item, after: nil)
        }
    }

    /// The page has taken something out, as when somebody chooses another
    /// language. What the player has of it already it would play nevertheless.
    private func takesBack(_ id: UInt32, _ from: Int64, _ to: Int64) {
        let now = Int64(max(seconds, 0) * 1e9), slip: Int64 = 100_000_000
        guard let l = list, to > now else { return }
        if let n = next, (n.given[id] ?? 0) > from + slip {
            Shelf.shared.films[n.name] = nil
            if let item = n.item { queue.remove(item) }
            queue.actionAtItemEnd = .pause
            next = nil
        }
        guard (l.given[id] ?? 0) > max(from, now) + slip else { return }
        if from <= now + 3 * slip { return restart(at: seconds) }
        l.end = min(l.end ?? .max, from)
        l.item?.forwardPlaybackEndTime = CMTime(value: from - l.from, timescale: 1_000_000_000)
    }

    // MARK: The player

    override var begins: Double {
        let l = next?.item.map { $0 === queue.currentItem } == true ? next : list
        return Double(l?.from ?? 0) / 1e9
    }
    override var seconds: Double { wanted ?? super.seconds }
    private func open(_ l: List, _ then: @escaping (AVPlayerItem) -> Void) {
        Shelf.shared.address { [weak self] address in
            guard let self, l === self.list || l === self.next, let address, let keys = self.keys else { return }
            Shelf.shared.films[l.name] = Shelf.Weak(self)
            let asset = AVURLAsset(url: address.appendingPathComponent(l.name).appendingPathComponent("film.m3u8"))
            keys.session.addContentKeyRecipient(asset)
            let item = AVPlayerItem(asset: asset)
            l.item = item
            if let end = l.end { item.forwardPlaybackEndTime = CMTime(value: end - l.from, timescale: 1_000_000_000) }
            then(item)
        }
    }
    /// What was seen last stays until there is something else.
    private func restart(at: Double) {
        forget()
        unwatch()
        player.pause()
        wanted = at
        if isWanted { say("waiting") }
        settle()
    }
    override func show(_ item: AVPlayerItem) {
        queue.removeAllItems()
        queue.actionAtItemEnd = .pause
        queue.insert(item, after: nil)
        watch(item)
    }
    /// The player has come to the end of a list, or of the film.
    override func isOver() {
        guard let l = list, let end = l.end else { return super.isOver() }
        guard let n = next, let item = n.item else { return restart(at: Double(end) / 1e9) }
        Shelf.shared.films[l.name] = nil
        (list, next) = (n, nil)
        queue.actionAtItemEnd = .pause
        watch(item)
        settle()
    }
    /// The player gives up on a part that is long in coming. That is the page's
    /// network and nothing wrong with the film, so it is begun anew where it
    /// stands. With everything there it is lost indeed.
    override func isLost() {
        open.contains { !$0.isHead } || failures < 2 ? again() : super.isLost()
    }
    private func again() {
        failures += 1
        restart(at: seconds)
    }
    override func status(_ item: AVPlayerItem) {
        switch item.status {
        case .readyToPlay:
            if let to = wanted {
                wanted = nil
                if abs(to - super.seconds) > 0.1 { super.seek(to) }
            }
        case .failed where failures < 2 && list != nil:
            again()
        case .failed: say("unplayable")
        default: break
        }
    }
    override func play(from: Double) {
        guard wanted == nil, list != nil else {
            isWanted = true
            if from.isFinite, abs(from - seconds) > 0.3 { return restart(at: from) }
            if list != nil { player.playImmediately(atRate: Float(rate)) }
            return say("waiting")
        }
        super.play(from: from)
    }
    override func seek(_ to: Double) {
        guard to.isFinite else { return }
        // A new list begins there, once the page has something of it. In this
        // one the player would look for a picture that stands for itself where
        // none is.
        restart(at: to)
    }
    override func pause() {
        super.pause()
        // Always, as the page counts the answers to what it has asked for.
        say("paused")
    }
    override func moves() {
        if player.timeControlStatus == .playing { failures = 0 }
        // It waits for more of what ends here, instead of passing on.
        if player.timeControlStatus == .waitingToPlayAtSpecifiedRate, let l = list, let end = l.end, wanted == nil, next?.item != nil,
           queue.currentItem === l.item, seconds > Double(end) / 1e9 - 0.5 {
            queue.advanceToNextItem()
            return isOver()
        }
        // It stands still for a moment when it is begun anew.
        if player.timeControlStatus == .paused, isWanted { return }
        super.moves()
    }
    override func say(_ now: String) {
        // The last part of a film may turn out to have nothing in it.
        super.say(now == "lost" && isWhole && length - seconds < 1 ? "ended" : now)
    }
    /// The page knows how long it is and how large.
    override func about(_ now: String) -> [String] { ["", "0", "0"] }
    override var state: String {
        let item = player.currentItem
        let sizes = tracks.values.map { "\($0.all.count)" }.sorted().joined(separator: "+")
        let error = item?.error.map { "\($0)" } ?? ""
        return "\(super.state) locked \(sizes) parts=\(list?.count ?? 0) next=\(list?.end.map { Double($0) / 1e9 } ?? -1) \(next != nil) open=\(open.count) size=\(item?.presentationSize ?? .zero) dropped=\(item?.accessLog()?.events.last?.numberOfDroppedVideoFrames ?? -1) \(last) \(error)"
    }

    // MARK: Its parts

    fileprivate func asked(_ what: String, of name: String, by caller: Shelf.Caller) {
        guard let l = [list, next].compactMap({ $0 }).first(where: { $0.name == name }) else { return caller.answer(nil) }
        if what == "film.m3u8" { return caller.answer(all(l), as: Shelf.list) }
        let words = what.split(whereSeparator: { "-.".contains($0) })
        guard words.count >= 2, let id = UInt32(words[0]), l.keys[id] != nil else { return caller.answer(nil) }
        if words[1] == "m3u8" { return caller.answer(parts(l, id), as: Shelf.list) }
        guard words.count == 3, let part = Int(words[1]), -1..<l.count ~= part else { return caller.answer(nil) }
        let q = Question(list: l, track: id, part: max(part, 0), isHead: words[2] == "mp4", caller: caller)
        if !answer(q) { open.append(q) }
    }
    private func all(_ l: List) -> Data {
        let sounds = tracks.filter { !$0.value.kind.isPicture && l.keys[$0.key] != nil }.keys.sorted()
        guard let pictures = tracks.first(where: { $0.value.kind.isPicture && l.keys[$0.key] != nil })?.key else {
            return parts(l, sounds.first ?? 0)
        }
        var t = "#EXTM3U\n#EXT-X-VERSION:7\n"
        for (i, s) in sounds.enumerated() {
            t += "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"sound\",NAME=\"\(i + 1)\",DEFAULT=\(i == 0 ? "YES" : "NO"),AUTOSELECT=YES,URI=\"\(s).m3u8\"\n"
        }
        t += "#EXT-X-STREAM-INF:BANDWIDTH=5000000\(sounds.isEmpty ? "" : ",AUDIO=\"sound\"")\n\(pictures).m3u8\n"
        return Data(t.utf8)
    }
    private func parts(_ l: List, _ id: UInt32) -> Data {
        let from = Double(l.from) / 1e9, long = Double(l.step) / 1e9
        var t = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-TARGETDURATION:\(Int(long.rounded(.up)))\n"
        let at = Double(l.start) / 1e9
        if at - from > 0.1 { t += "#EXT-X-START:TIME-OFFSET=\(at - from),PRECISE=YES\n" }
        if let key = l.keys[id], !key.isEmpty {
            t += "#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"\(key)\",KEYFORMAT=\"com.apple.streamingkeydelivery\",KEYFORMATVERSIONS=\"1\"\n"
        }
        t += "#EXT-X-MAP:URI=\"\(id)-0.mp4\"\n"
        for i in 0..<l.count {
            let left = length.isFinite && i == l.count - 1 ? max(length - from - Double(i) * long, 0.02) : long
            t += "#EXTINF:\(String(format: "%.6f", left)),\n\(id)-\(i).m4s\n"
        }
        return Data((t + "#EXT-X-ENDLIST\n").utf8)
    }
    /// False when the page has not given all of it yet.
    private func answer(_ q: Question) -> Bool {
        let l = q.list
        guard let t = tracks[q.track], let kind = l.kinds[q.track] else { q.caller.answer(nil); return true }
        // All that a head has to say is known before the list is.
        if q.isHead { q.caller.answer(Writer(kind, from: l.from).head(), as: "video/mp4"); return true }
        guard let own = part(q.part, of: t, kind, l) else {
            guard isPast(q.part, of: t, l) else { return false }
            q.caller.answer(nil)
            return true
        }
        l.given[q.track] = max(l.given[q.track] ?? 0, t.all[own.upperBound - 1].end)
        q.caller.answer(Writer(kind, from: l.from).part(t.all[own], q.part), as: "video/mp4")
        return true
    }
    /// What has to be decoded first for something at this moment.
    private func begins(_ t: Track, _ now: Int64) -> Int? {
        guard var i = t.all.firstIndex(where: { $0.shown <= now + 100_000_000 && $0.end > now }) else { return nil }
        while !t.all[i].isKey {
            guard i > 0, follows(t, i) else { return nil }
            i -= 1
        }
        return i
    }
    private func part(_ number: Int, of t: Track, _ kind: Track.Kind, _ l: List) -> Range<Int>? {
        // Times were rounded, so what begins a moment early belongs to it too.
        let from = l.from + Int64(number) * l.step - 5_000_000, to = from + l.step
        let a = t.place(from)
        guard a < t.all.count, t.all[a].decoded < to, l.fits(t.all[a], kind) else { return nil }
        // What it begins with may still be missing.
        guard a > 0 && follows(t, a) || t.all[a].decoded < from + 100_000_000 || number == 0 && t.all[a].shown <= l.start + 100_000_000 else { return nil }
        var b = a + 1
        while b < t.all.count, follows(t, b) {
            if t.all[b].decoded >= to || !l.fits(t.all[b], kind) { return a..<b }
            b += 1
        }
        let last = t.all[b - 1]
        return last.decoded + last.lasts >= to || isWhole && b == t.all.count ? a..<b : nil
    }
}

/// Writes samples as a part of an MP4, with what a decoder has to know in a
/// head of its own.
private struct Writer {
    private let kind: Track.Kind
    private let from: Int64
    init(_ k: Track.Kind, from: Int64) { (kind, self.from) = (k, from) }
    private static func four(_ n: Int) -> Data { withUnsafeBytes(of: UInt32(truncatingIfNeeded: n).bigEndian) { Data($0) } }
    private static func eight(_ n: Int64) -> Data { withUnsafeBytes(of: n.bigEndian) { Data($0) } }
    private static func box(_ name: String, _ inside: Data...) -> Data {
        let size = inside.reduce(8) { $0 + $1.count }
        return inside.reduce(four(size) + Data(name.utf8), +)
    }
    private static func fours(_ all: Int...) -> Data { all.reduce(Data()) { $0 + four($1) } }
    private static let still = fours(0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x40000000)

    /// How many descriptions there are: a second one for what is open.
    private var many: Int {
        var (at, n) = (kind.entry.startIndex, 0)
        while at + 8 <= kind.entry.endIndex {
            at += max(kind.entry[at..<at + 4].reduce(0) { $0 << 8 | Int($1) }, 8)
            n += 1
        }
        return n
    }
    func head() -> Data {
        let k = kind, e = k.entry, i = e.startIndex
        let size = k.isPicture && e.count > 36 ? (Int(e[i + 32]) << 24 | Int(e[i + 33]) << 16, Int(e[i + 34]) << 24 | Int(e[i + 35]) << 16) : (0, 0)
        let W = Self.self
        let none = W.fours(0, 0)
        let table = W.box("stbl", W.box("stsd", W.fours(0, many), e), W.box("stts", none), W.box("stsc", none), W.box("stsz", W.fours(0, 0, 0)), W.box("stco", none))
        let media = W.box("minf", k.isPicture ? W.box("vmhd", W.fours(1, 0, 0)) : W.box("smhd", none), W.box("dinf", W.box("dref", W.fours(0, 1), W.box("url ", W.four(1)))), table)
        let handler = W.box("hdlr", none, Data((k.isPicture ? "vide" : "soun").utf8), Data(count: 13))
        let track = W.box("trak",
            W.box("tkhd", W.fours(3, 0, 0, 1, 0, 0, 0, 0, 0, k.isPicture ? 0 : 0x1000000), W.still, W.fours(size.0, size.1)),
            W.box("mdia", W.box("mdhd", W.fours(0, 0, 0, Int(k.scale), 0, 0x55c40000)), handler, media))
        let all = W.box("moov", W.box("mvhd", W.fours(0, 0, 0, Int(k.scale), 0, 0x10000, 0x1000000, 0, 0), W.still, Data(count: 24), W.four(2)), track, W.box("mvex", W.box("trex", W.fours(0, 1, 1, 0, 0, 0))))
        return W.box("ftyp", Data("iso6".utf8), W.four(1), Data("iso6cmfcdash".utf8)) + all
    }
    private func ticks(_ t: Int64) -> Int64 { max(Int64((Double(t - from) * Double(kind.scale) / 1e9).rounded()), 0) }

    func part(_ all: ArraySlice<Track.Sample>, _ number: Int) -> Data {
        var out = Self.box("styp", Data("msdh".utf8), Self.four(0), Data("msdhmsix".utf8))
        // One after another those that are described and locked alike.
        var at = all.startIndex, count = number * 64
        while at < all.endIndex {
            let first = all[at]
            let end = all[at...].firstIndex { $0.lock.isEmpty != first.lock.isEmpty } ?? all.endIndex
            count += 1
            out += run(all[at..<end], count)
            at = end
        }
        return out
    }
    private func run(_ own: ArraySlice<Track.Sample>, _ number: Int) -> Data {
        guard let first = own.first, let last = own.last else { return Data() }
        let W = Self.self, isLocked = !first.lock.isEmpty
        let which = kind.key != nil && !isLocked && many > 1 ? 2 : 1
        var rows = Data(capacity: own.count * 16)
        for (i, s) in zip(own.indices, own) {
            let time = ticks(s.decoded)
            let next = s.decoded == last.decoded ? ticks(s.decoded + s.lasts) : ticks(own[i + 1].decoded)
            rows += W.fours(Int(next - time), s.bytes.count, s.isKey ? 0x2000000 : 0x1010000, Int(ticks(s.shown) - time))
        }
        let hasParts = own.contains { $0.lock.count > each + 2 }
        let start = W.box("tfdt", W.four(0x1000000), W.eight(ticks(first.decoded)))
        let header = W.box("tfhd", W.fours(0x20002, 1, which))
        func make(_ at: Int, _ locksAt: Int) -> Data {
            var traf = header + start + W.box("trun", W.fours(0x1000f01, own.count, at), rows)
            if isLocked { traf += locks(own, hasParts, at: locksAt) }
            return W.box("moof", W.box("mfhd", W.fours(0, number)), W.box("traf", traf))
        }
        let size = make(0, 0).count
        // Where the first of the locks stands, counted from the beginning.
        let locksAt = size - own.reduce(0) { $0 + entry($1, hasParts).count }
        let bytes = own.reduce(into: Data(capacity: own.reduce(0) { $0 + $1.bytes.count })) { $0 += $1.bytes }
        return make(size + 8, locksAt) + W.box("mdat", bytes)
    }
    /// How many bytes each sample begins with that are its own.
    private var each: Int {
        guard let at = kind.entry.range(of: Data("tenc".utf8))?.upperBound, at + 8 <= kind.entry.endIndex else { return 0 }
        return Int(kind.entry[at + 7])
    }
    private func entry(_ s: Track.Sample, _ hasParts: Bool) -> Data { hasParts ? s.lock : s.lock.prefix(each) }
    private func locks(_ own: ArraySlice<Track.Sample>, _ hasParts: Bool, at: Int) -> Data {
        let W = Self.self
        let entries = own.map { entry($0, hasParts) }
        let senc = W.box("senc", W.fours(hasParts ? 2 : 0, own.count), entries.reduce(Data(), +))
        guard entries.contains(where: { !$0.isEmpty }), entries.allSatisfy({ $0.count < 256 }) else { return senc }
        return W.box("saiz", W.four(0), Data([0]), W.four(own.count), Data(entries.map { UInt8($0.count) })) + W.box("saio", W.fours(0, 1, at)) + senc
    }
}

/// Gives the parts of films to the player of the system, and to nobody else:
/// it is reached only from this computer, and only at addresses that cannot be
/// guessed.
final class Shelf {
    static let shared = Shelf()
    static let list = "application/vnd.apple.mpegurl"
    struct Weak { weak var film: LockedFilm?; init(_ f: LockedFilm) { film = f } }
    var films: [String: Weak] = [:]
    private let secret = UUID().uuidString
    private var listener: NWListener?, port: NWEndpoint.Port?
    private var waiting: [(URL?) -> Void] = []

    /// One who has asked for something and waits for it.
    final class Caller {
        private let line: NWConnection
        fileprivate(set) var isOver = false
        private var next: () -> Void
        fileprivate init(_ c: NWConnection, _ next: @escaping () -> Void) { (line, self.next) = (c, next) }
        func answer(_ body: Data?, as kind: String = "text/plain") {
            guard !isOver else { return }
            isOver = true
            let head = "HTTP/1.1 \(body == nil ? "404 Not Found" : "200 OK")\r\nContent-Type: \(kind)\r\nContent-Length: \(body?.count ?? 0)\r\nCache-Control: no-store\r\n\r\n"
            line.send(content: Data(head.utf8) + (body ?? Data()), completion: .contentProcessed { [next] _ in next() })
        }
    }

    func address(_ then: @escaping (URL?) -> Void) {
        if let port { return then(URL(string: "http://127.0.0.1:\(port)/\(secret)")) }
        waiting.append(then)
        guard listener == nil else { return }
        let how = NWParameters.tcp
        how.requiredLocalEndpoint = .hostPort(host: "127.0.0.1", port: 0)
        let l = try? NWListener(using: how)
        listener = l
        l?.newConnectionHandler = { [weak self] c in
            c.start(queue: .main)
            self?.serve(c, Data())
        }
        l?.stateUpdateHandler = { [weak self] s in
            guard let self else { return }
            switch s {
            case .ready: self.port = l?.port
            case .failed, .cancelled: (self.listener, self.port) = (nil, nil)
            default: return
            }
            let all = self.waiting
            self.waiting = []
            all.forEach { then in self.port == nil ? then(nil) : self.address(then) }
        }
        l?.start(queue: .main)
        if l == nil { waiting = []; then(nil) }
    }
    private func serve(_ c: NWConnection, _ had: Data) {
        guard let end = had.range(of: Data("\r\n\r\n".utf8)) else {
            guard had.count < 1 << 16 else { return c.cancel() }
            return c.receive(minimumIncompleteLength: 1, maximumLength: 1 << 16) { [weak self] d, _, isOver, e in
                guard let d, !d.isEmpty, e == nil else { return c.cancel() }
                self?.serve(c, had + d)
            }
        }
        let rest = had.subdata(in: end.upperBound..<had.endIndex)
        let line = String(decoding: had[..<end.lowerBound], as: UTF8.self).prefix { $0 != "\r\n" }.split(separator: " ")
        let caller = Caller(c) { [weak self] in self?.serve(c, rest) }
        c.stateUpdateHandler = { [weak caller] s in
            switch s {
            case .failed, .cancelled: caller?.isOver = true
            default: break
            }
        }
        let path = line.count > 1 ? line[1].split(separator: "/") : []
        guard line.first == "GET", path.count == 3, path[0] == secret, let film = films[String(path[1])]?.film else { return caller.answer(nil) }
        film.asked(String(path[2]), of: String(path[1]), by: caller)
    }
}

/// The keys to such films, as one page has them. What passes through here is
/// written for the seller of the film or for the system, and says nothing to
/// anybody else.
final class KeyRing: NSObject, AVContentKeySessionDelegate {
    let session = AVContentKeySession(keySystem: .fairPlayStreaming)
    /// Who sells the film, in the words of a certificate.
    var seller: Data?
    let films = NSHashTable<LockedFilm>.weakObjects()
    private struct One {
        let name: Data, address: String
        var request: AVContentKeyRequest?
        var isUsable = false
    }
    /// By the number of the page's session.
    private var all: [UInt32: One] = [:]
    private let tell: (UInt32, String, Data) -> Void
    /// What a player has asked for that the page has not heard of yet, by the
    /// address of the key.
    private var offered: [String: AVContentKeyRequest] = [:]
    var isAsked: Bool { !offered.isEmpty }
    /// Hears where the key is that a player has come across.
    var found: ((String) -> Void)?

    init(_ tell: @escaping (UInt32, String, Data) -> Void) {
        self.tell = tell
        super.init()
        session.setDelegate(self, queue: .main)
    }
    /// Where the player is to look for the key with this name. Nothing as long
    /// as it would not find it there.
    func address(of name: Data) -> String? {
        let there = all.values.filter(\.isUsable)
        return (there.first { $0.name == name } ?? (there.count == 1 ? there.first : nil))?.address
    }
    func ask(_ id: UInt32, name: Data, data: Data) {
        guard seller != nil else { return fails(id, "Nobody has said who sells the film.") }
        // A page may name the address by itself, and then it is no secret.
        let own = name == data ? String(decoding: name, as: UTF8.self) : ""
        let address = own.hasPrefix("skd://") && !own.contains(where: { "\"\r\n".contains($0) }) ? own : "skd://" + name.map { String(format: "%02x", $0) }.joined()
        all[id] = One(name: name, address: address)
        if let r = offered.removeValue(forKey: address) { return contentKeySession(session, didProvide: r) }
        session.processContentKeyRequest(withIdentifier: address, initializationData: nil, options: nil)
    }
    func answer(_ id: UInt32, _ bytes: Data) {
        guard let one = all[id] else { return }
        guard let request = one.request else { return fails(id, "Nothing was asked for.") }
        request.processContentKeyResponse(AVContentKeyResponse(fairPlayStreamingKeyResponseData: bytes))
    }
    func close(_ id: UInt32) { all[id] = nil }
    private func fails(_ id: UInt32, _ why: String) { tell(id, "k-failed", Data(why.utf8)) }
    private func session(of r: AVContentKeyRequest) -> UInt32? {
        all.first { $0.value.request === r }?.key
    }

    func contentKeySession(_: AVContentKeySession, didProvide r: AVContentKeyRequest) {
        let address = r.identifier as? String
        let own = all.filter { $0.value.address == address }
        guard let id = (own.first { $0.value.request == nil } ?? own.first)?.key, let one = all[id], let seller else {
            if let address { offered[address] = r; found?(address) }
            return
        }
        all[id]?.request = r
        r.makeStreamingContentKeyRequestData(forApp: seller, contentIdentifier: one.name, options: [AVContentKeyRequestProtocolVersionsKey: [1]]) { [weak self] data, e in
            DispatchQueue.main.async {
                guard let data else { self?.fails(id, e?.localizedDescription ?? "The system refuses."); return }
                self?.tell(id, "k-request", data)
            }
        }
    }
    func contentKeySession(_ s: AVContentKeySession, didProvideRenewingContentKeyRequest r: AVContentKeyRequest) {
        contentKeySession(s, didProvide: r)
    }
    func contentKeySession(_: AVContentKeySession, contentKeyRequestDidSucceed r: AVContentKeyRequest) {
        guard let id = session(of: r) else { return }
        all[id]?.isUsable = true
        tell(id, "k-usable", Data())
        films.allObjects.forEach { $0.settle() }
    }
    func contentKeySession(_: AVContentKeySession, contentKeyRequest r: AVContentKeyRequest, didFailWithError e: Error) {
        guard let id = session(of: r) else { return }
        fails(id, e.localizedDescription)
    }
}
