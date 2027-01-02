import AVKit

/// A film that is told what there is of it piece by piece.
protocol InPieces: Film {
    /// What only such a film is told. False for anything else.
    func hear(_ verb: String, _ m: Msg) -> Bool
}
/// The pictures or the sounds of such a film, as far as the page has them.
final class Track {
    /// As a page that is let to have this much is told, and somewhat more.
    static let most = 512 << 20
    /// How what follows is to be decoded, and how it is locked.
    final class Kind {
        let isPicture: Bool
        let entry: Data
        let scale: Int32
        /// The name of the key.
        let key: Data?
        init?(_ m: Msg) {
            guard m.fields.count == 8, !m.fields[5].isEmpty, m.fields[5].count < 1 << 18, let units = Int32(m.text(6)), units > 0 else { return nil }
            (isPicture, entry, scale) = (m.number(3) == 1, m.fields[5], units)
            key = m.fields[7].count == 16 ? m.fields[7] : nil
        }
        /// Whether nothing changes for a decoder from the one to the other.
        func isLike(_ k: Kind) -> Bool { self === k || entry == k.entry && scale == k.scale }
        private(set) lazy var format: CMFormatDescription? = entry.withUnsafeBytes { b in
            let p = b.bindMemory(to: UInt8.self).baseAddress!
            var format: CMFormatDescription?
            _ = isPicture
                ? CMVideoFormatDescriptionCreateFromBigEndianImageDescriptionData(allocator: nil, bigEndianImageDescriptionData: p, size: b.count, stringEncoding: CFStringGetSystemEncoding(), flavor: .isoFamily, formatDescriptionOut: &format)
                : CMAudioFormatDescriptionCreateFromBigEndianSoundDescriptionData(allocator: nil, bigEndianSoundDescriptionData: p, size: b.count, flavor: .isoFamily, formatDescriptionOut: &format)
            return format
        }
    }
    // Keep enough headroom for a difference of two timestamps and a duration.
    // A quarter of the signed nanosecond range is over 73 years.
    static let limit = Int64.max / 4
    struct Sample {
        let decoded, shown, lasts: Int64
        let isKey: Bool
        let bytes: Data
        /// Which parts of it are locked, as MP4 writes it. Empty for none.
        let lock: Data
        let kind: Kind
        var end: Int64 { shown + lasts }
    }
    /// That of what comes next.
    var kind: Kind
    /// In the order in which they are decoded.
    private(set) var all: [Sample] = []
    private(set) var size = 0
    init(_ k: Kind) { kind = k }

    /// The first that is decoded at this time or later.
    func place(_ time: Int64) -> Int {
        var (low, high) = (0, all.count)
        while low < high {
            let half = (low + high) / 2
            if all[half].decoded < time { low = half + 1 } else { high = half }
        }
        return low
    }
    /// Up to where there is something without a hole from this time on, and 0 if
    /// there is nothing for it. The time is given, as asking the clock of the
    /// system for every piece of a long film takes longer than the film has.
    func end(from now: Int64) -> Int64 {
        guard var at = all.firstIndex(where: { $0.end > now }), all[at].shown < now + 250_000_000 || all[max(at - 1, 0)].decoded <= now else { return 0 }
        var end = all[at].end
        while at + 1 < all.count, all[at + 1].decoded - all[at].decoded - all[at].lasts < 90_000_000 {
            at += 1
            end = max(end, all[at].end)
        }
        return end
    }
    /// Takes in what a message has, and says where it is now.
    func put(_ m: Msg) -> Range<Int>? {
        guard m.fields.count == 6, m.fields[3].count % 32 == 0, size + m.fields[4].count < Self.most else { return nil }
        let (table, data, locks) = (m.fields[3], m.fields[4], m.fields[5])
        var new: [Sample] = []
        new.reserveCapacity(table.count / 32)
        var at = data.startIndex, lock = locks.startIndex
        let complete = table.withUnsafeBytes { t -> Bool in
            for row in stride(from: 0, to: table.count, by: 32) {
                let time = { Int64(bigEndian: t.loadUnaligned(fromByteOffset: row + $0, as: Int64.self)) }
                let four = { Int(UInt32(bigEndian: t.loadUnaligned(fromByteOffset: row + $0, as: UInt32.self))) }
                let size = four(24), about = four(28)
                let decoded = time(0), shown = time(8), lasts = time(16)
                let times = -Self.limit...Self.limit
                guard times.contains(decoded), times.contains(shown), (0...Self.limit).contains(lasts),
                      size > 0, at + size <= data.endIndex, lock + (about >> 1) <= locks.endIndex else { return false }
                new.append(Sample(decoded: decoded, shown: shown, lasts: lasts, isKey: about & 1 == 1, bytes: data[at..<at + size], lock: locks[lock..<lock + about >> 1], kind: kind))
                at += size
                lock += about >> 1
            }
            return true
        }
        guard complete, let first = new.first else { return nil }
        size += at - data.startIndex
        let place = place(first.decoded)
        all.insert(contentsOf: new, at: place)
        return place..<place + new.count
    }
    /// Takes out what is decoded between these times, and says where it was.
    func cut(_ m: Msg) -> Range<Int>? {
        let from = Int64(m.text(3)) ?? 0, to = Int64(m.text(4)) ?? 0
        let (a, b) = (place(from), place(to == .max ? to : to + 1))
        guard a < b else { return nil }
        size -= all[a..<b].reduce(0) { $0 + $1.bytes.count }
        all.removeSubrange(a..<b)
        return a..<b
    }
}

/// A film that comes picture by picture, as a script of the page puts it
/// together.
///
/// The page has taken the pieces apart. What comes here are pictures and sounds
/// as they were compressed, each with its time, and they go to the system as
/// they are: the chip decodes them, and nobody copies what comes out of it. A
/// clock that all tracks share keeps what is seen and what is heard together.
final class StreamFilm: Film, InPieces {
    private final class Lane {
        let renderer: AVQueuedSampleBufferRendering
        let track: Track
        /// The first that the renderer has not been given.
        var next = 0
        var isFed = false
        /// Up to where there is something without a hole, if that is known.
        var end: Int64?
        init(_ r: AVQueuedSampleBufferRendering, _ t: Track) { (renderer, track) = (r, t) }
        var all: [Track.Sample] { track.all }
    }
    private let clock = AVSampleBufferRenderSynchronizer()
    private let screen: StreamView
    private var lanes: [UInt32: Lane] = [:]
    /// The page wants it to go on.
    private(set) var isWanted = false
    private(set) var isWhole = false
    private var hasEnded = false
    private(set) var length = Double.nan
    /// Before this nothing is seen of what has to be decoded.
    private var from: Int64 = 0
    private var ticks: Timer?
    private var last = "", told = 0.0
    private var floats: AVPictureInPictureController?

    init(_ node: UInt32, of owner: Films) {
        screen = StreamView()
        super.init(node, screen, of: owner)
        clock.delaysRateChangeUntilHasSufficientMediaData = false
        screen.film = self
    }
    override func end() {
        ticks?.invalidate()
        ticks = nil
        clock.setRate(0, time: clock.currentTime())
        for l in lanes.values { l.renderer.stopRequestingMediaData(); l.renderer.flush() }
        lanes = [:]
        super.end()
    }
    override var hasBar: Bool { didSet { screen.hasBar = hasBar } }
    override func fit(_ how: AVLayerVideoGravity) { screen.screen.videoGravity = how }
    override var state: String {
        let sizes = lanes.values.map { "\($0.next)/\($0.all.count)" }.sorted().joined(separator: "+")
        let status = screen.screen.sampleBufferRenderer.status.rawValue
        return "\(last)@\(String(format: "%.2f", seconds)) stream \(sizes) \(clock.rate) \(status) \(screen.screen.sampleBufferRenderer.error.map { "\($0)" } ?? "")"
    }
    var seconds: Double {
        let time = clock.currentTime().seconds
        return time.isFinite ? min(max(time, 0), Double(Track.limit) / 1e9) : 0
    }
    var lasts: Double { length }
    var isPlaying: Bool { isWanted }

    /// What another player has to know that takes it over.
    var tracks: [UInt32: Track] { lanes.mapValues(\.track) }

    func hear(_ verb: String, _ m: Msg) -> Bool {
        let lane = UInt32(m.text(2)) ?? 0
        switch verb {
        case "stream": break
        case "track": track(lane, m)
        case "samples": take(lane, m)
        case "cut": cut(lane, m)
        case "gone":
            guard let l = lanes.removeValue(forKey: lane) else { break }
            l.renderer.stopRequestingMediaData()
            clock.removeRenderer(l.renderer, at: .invalid)
        case "whole": isWhole = m.number(2) == 1
        case "length":
            length = m.text(2) == "inf" ? .infinity : m.number(2)
            screen.bar?.show()
        default: return false
        }
        look()
        return true
    }

    // MARK: What is there

    private func track(_ id: UInt32, _ m: Msg) {
        guard let kind = Track.Kind(m), kind.format != nil else { return fail() }
        if let l = lanes[id] { return l.track.kind = kind }
        let renderer: AVQueuedSampleBufferRendering
        if kind.isPicture {
            renderer = screen.screen.sampleBufferRenderer
            guard !lanes.values.contains(where: { $0.renderer === renderer }) else { return }
        } else {
            let sound = AVSampleBufferAudioRenderer()
            // Voices stay as they are when a film runs faster.
            sound.audioTimePitchAlgorithm = .timeDomain
            renderer = sound
        }
        lanes[id] = Lane(renderer, Track(kind))
        clock.addRenderer(renderer)
        tone()
    }
    private func take(_ id: UInt32, _ m: Msg) {
        guard let l = lanes[id], let place = l.track.put(m) else { return }
        l.end = nil
        if place.lowerBound < l.next {
            // Something else was there for a time that is still to come.
            l.next += place.count
            let now = self.now
            if l.all[place].contains(where: { $0.end > now }) { again(l) }
        }
        feed(l)
    }
    private func cut(_ id: UInt32, _ m: Msg) {
        guard let l = lanes[id], let place = l.track.cut(m) else { return }
        if l.next > place.lowerBound { l.next = max(place.lowerBound, l.next - place.count) }
        l.end = nil
    }
    private func fail() { owner?.tell(node, "unplayable") }

    // MARK: To the screen

    /// Asks the clock of the system, which takes its time. Whoever goes through
    /// a track asks once and not for every piece of it.
    private var now: Int64 { Int64(seconds * 1e9) }
    /// Begins once more with what a renderer has, from the picture that the
    /// one of now depends on.
    private func again(_ l: Lane) {
        l.renderer.stopRequestingMediaData()
        l.isFed = false
        l.renderer.flush()
        from = now
        var at = l.all.firstIndex { $0.end > from } ?? l.all.count
        while at > 0, at < l.all.count, !l.all[at].isKey { at -= 1 }
        // Pictures are not decoded in the order in which they are shown.
        while at > 0, at < l.all.count, l.all[at].shown > from, l.all[at - 1].end > from || !l.all[at].isKey { at -= 1 }
        l.next = at
        l.end = nil
    }
    private func feed(_ l: Lane) {
        guard !l.isFed, l.next < l.all.count else { return }
        l.isFed = true
        l.renderer.requestMediaDataWhenReady(on: .main) { [weak self, weak l] in
            guard let self, let l else { return }
            while l.renderer.isReadyForMoreMediaData {
                guard l.next < l.all.count else {
                    l.renderer.stopRequestingMediaData()
                    l.isFed = false
                    return
                }
                // Not over a hole: what is behind it may yet be put in.
                if l.next > 0, l.all[l.next].decoded - l.all[l.next - 1].decoded - l.all[l.next - 1].lasts > 500_000_000, l.all[l.next].shown > self.now + 500_000_000 {
                    l.renderer.stopRequestingMediaData()
                    l.isFed = false
                    return
                }
                if let b = Self.buffer(l.all[l.next], hidden: l.all[l.next].end <= self.from) { l.renderer.enqueue(b) }
                l.next += 1
            }
        }
    }
    private static func buffer(_ s: Track.Sample, hidden: Bool) -> CMSampleBuffer? {
        var block: CMBlockBuffer?
        let size = s.bytes.count
        guard CMBlockBufferCreateWithMemoryBlock(allocator: nil, memoryBlock: nil, blockLength: size, blockAllocator: nil, customBlockSource: nil, offsetToData: 0, dataLength: size, flags: kCMBlockBufferAssureMemoryNowFlag, blockBufferOut: &block) == noErr, let block,
              s.bytes.withUnsafeBytes({ CMBlockBufferReplaceDataBytes(with: $0.baseAddress!, blockBuffer: block, offsetIntoDestination: 0, dataLength: size) }) == noErr else { return nil }
        let time = { CMTime(value: $0, timescale: 1_000_000_000) }
        var timing = CMSampleTimingInfo(duration: time(s.lasts), presentationTimeStamp: time(s.shown), decodeTimeStamp: time(s.decoded))
        var length = size, out: CMSampleBuffer?
        guard CMSampleBufferCreateReady(allocator: nil, dataBuffer: block, formatDescription: s.kind.format, sampleCount: 1, sampleTimingEntryCount: 1, sampleTimingArray: &timing, sampleSizeEntryCount: 1, sampleSizeArray: &length, sampleBufferOut: &out) == noErr, let out else { return nil }
        if let all = CMSampleBufferGetSampleAttachmentsArray(out, createIfNecessary: true) as? [NSMutableDictionary], let a = all.first {
            if !s.isKey { a[kCMSampleAttachmentKey_NotSync] = true }
            if hidden { a[kCMSampleAttachmentKey_DoNotDisplay] = true }
        }
        return out
    }

    // MARK: The clock

    override func play(from: Double) {
        isWanted = true
        hasEnded = false
        if from.isFinite, abs(from - seconds) > 0.3 { seek(from) }
        look()
    }
    override func pause() {
        isWanted = false
        clock.rate = 0
        // Always, as the page counts the answers to what it has asked for.
        say("paused")
        look()
    }
    override func seek(_ to: Double) {
        guard to.isFinite, to >= 0, to * 1e9 <= Double(Track.limit) else { return }
        hasEnded = false
        clock.setRate(0, time: CMTime(seconds: to, preferredTimescale: 1_000_000_000))
        from = Int64(to * 1e9)
        for l in lanes.values { again(l); feed(l) }
        look()
    }
    override func tone() {
        let isMuted = volume == 0 || owner?.isMuted == true
        for l in lanes.values {
            guard let sound = l.renderer as? AVSampleBufferAudioRenderer else { continue }
            (sound.volume, sound.isMuted) = (Float(volume), isMuted)
        }
        // The same speed once more would have the sound begin anew.
        if clock.rate != 0, clock.rate != Float(rate) { clock.rate = Float(rate) }
        hears()
    }
    private func hears() {
        let hasSound = lanes.values.contains { $0.renderer is AVSampleBufferAudioRenderer }
        sounds(hasSound && clock.rate != 0 && volume > 0 && owner?.isMuted != true)
    }
    /// Up to where each track has something from now on.
    private func end(of l: Lane, from now: Int64) -> Int64 {
        if let end = l.end, end > now { return end }
        let end = l.track.end(from: now)
        if end > 0 { l.end = end }
        return end
    }
    /// Starts, stops and says so, as there is something to be shown or not.
    private func look() {
        if isWanted, ticks == nil {
            let t = Timer(timeInterval: 0.1, repeats: true) { [weak self] _ in self?.look() }
            RunLoop.main.add(t, forMode: .common)
            ticks = t
        } else if !isWanted {
            ticks?.invalidate()
            ticks = nil
        }
        screen.bar?.show()
        for l in lanes.values where !l.isFed { feed(l) }
        guard isWanted, !lanes.isEmpty else { return hears() }
        if screen.screen.sampleBufferRenderer.status == .failed || lanes.values.contains(where: { ($0.renderer as? AVSampleBufferAudioRenderer)?.status == .failed }) {
            isWanted = false
            return fail()
        }
        let now = self.now
        let ends = lanes.values.map { self.end(of: $0, from: now) }
        // Of a film that is whole one track may end before the other.
        let end = (isWhole ? ends.max() : ends.min()) ?? 0
        let left = Double(end - now) / 1e9
        if isWhole, left < 0.05, !(length - seconds > 0.5) {
            if !hasEnded {
                hasEnded = true
                clock.rate = 0
                isWanted = false
                say("ended")
            }
        } else if clock.rate == 0, left > 0.4 || isWhole && left > 0 {
            clock.rate = Float(rate)
            say("playing")
        } else if clock.rate != 0, left < 0.05 {
            clock.rate = 0
            say("waiting")
        } else if clock.rate != 0, CACurrentMediaTime() - told > 0.24 {
            say("playing")
        } else if clock.rate == 0, last != "waiting" {
            say("waiting")
        }
        hears()
    }
    private func say(_ now: String) {
        (last, told) = (now, CACurrentMediaTime())
        owner?.tell(node, now, ["\(seconds)", "", "0", "0"])
    }

    override func float() {
        guard AVPictureInPictureController.isPictureInPictureSupported() else { return NSSound.beep() }
        let c = AVPictureInPictureController(contentSource: .init(sampleBufferDisplayLayer: screen.screen, playbackDelegate: self))
        floats = c
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.2) { c.startPictureInPicture() }
    }
}
extension StreamFilm: AVPictureInPictureSampleBufferPlaybackDelegate {
    func pictureInPictureController(_: AVPictureInPictureController, setPlaying playing: Bool) { playing ? play(from: seconds) : pause() }
    func pictureInPictureControllerTimeRangeForPlayback(_: AVPictureInPictureController) -> CMTimeRange {
        CMTimeRange(start: .zero, duration: length.isFinite ? CMTime(seconds: length, preferredTimescale: 600) : .positiveInfinity)
    }
    func pictureInPictureControllerIsPlaybackPaused(_: AVPictureInPictureController) -> Bool { !isWanted }
    func pictureInPictureController(_: AVPictureInPictureController, didTransitionToRenderSize _: CMVideoDimensions) {}
    func pictureInPictureController(_: AVPictureInPictureController, skipByInterval by: CMTime) async { await MainActor.run { seek(seconds + by.seconds) } }
}

/// Where such a film is seen, with a bar when the page leaves that to us.
final class StreamView: NSView {
    let screen = AVSampleBufferDisplayLayer()
    weak var film: StreamFilm?
    private(set) var bar: StreamBar?
    var hasBar = false {
        didSet {
            guard hasBar != oldValue else { return }
            bar?.removeFromSuperview()
            bar = hasBar ? StreamBar(self) : nil
        }
    }
    init() {
        super.init(frame: .zero)
        wantsLayer = true
        layer?.backgroundColor = .black
        layer?.addSublayer(screen)
    }
    required init?(coder: NSCoder) { fatalError() }
    override func layout() {
        super.layout()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        screen.frame = bounds
        CATransaction.commit()
        bar?.frame = NSRect(x: 12, y: 12, width: max(bounds.width - 24, 0), height: 36)
    }
    override func hitTest(_ point: NSPoint) -> NSView? { hasBar ? super.hitTest(point) : nil }
    override func mouseDown(with e: NSEvent) { bar?.press() }
}
final class StreamBar: NSVisualEffectView {
    private weak var view: StreamView?
    private let button = NSButton(), slider = NSSlider(), time = NSTextField(labelWithString: "0:00")

    init(_ v: StreamView) {
        view = v
        super.init(frame: .zero)
        (material, blendingMode, state) = (.hudWindow, .withinWindow, .active)
        wantsLayer = true
        layer?.cornerRadius = 10
        (button.isBordered, button.target, button.action) = (false, self, #selector(press))
        (slider.target, slider.action, slider.controlSize) = (self, #selector(slid), .small)
        time.font = .monospacedDigitSystemFont(ofSize: 11, weight: .regular)
        let row = NSStackView(views: [button, slider, time])
        row.edgeInsets = NSEdgeInsets(top: 0, left: 12, bottom: 0, right: 12)
        row.frame = bounds
        row.autoresizingMask = [.width, .height]
        addSubview(row)
        v.addSubview(self)
        v.needsLayout = true
        show()
    }
    required init?(coder: NSCoder) { fatalError() }
    @objc func press() {
        guard let f = view?.film else { return }
        f.isPlaying ? f.pause() : f.play(from: f.seconds)
    }
    @objc private func slid() { view?.film?.seek(slider.doubleValue) }
    func show() {
        guard let f = view?.film else { return }
        button.image = NSImage(systemSymbolName: f.isPlaying ? "pause.fill" : "play.fill", accessibilityDescription: f.isPlaying ? "Pause" : "Play")
        let at = Int(f.seconds)
        time.stringValue = "\(at / 60):" + String(format: "%02d", at % 60)
        slider.isEnabled = f.lasts.isFinite && f.lasts > 0
        slider.maxValue = slider.isEnabled ? f.lasts : 1
        if slider.isEnabled { slider.doubleValue = f.seconds }
    }
}
