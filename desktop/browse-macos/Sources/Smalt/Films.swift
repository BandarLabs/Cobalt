import AVKit
import IOSurface

/// Plays the films and sounds of a page.
///
/// The page never has them: it says what is to be played and leaves a hole
/// where that is seen. The system fetches and decodes them, on the part of the
/// chip that is made for it, and puts the pictures behind the page without
/// anybody copying them.
final class Films {
    private weak var page: PageView?
    private(set) var all: [UInt32: Film] = [:]
    /// A page that asks for more has something else in mind than showing them.
    private static let most = 24

    init(_ page: PageView) { self.page = page }
    deinit { stop() }

    /// Those of a page whose article is read instead. They wait for it.
    private var aside: [UInt32: Film] = [:]
    func setAside() {
        for film in all.values {
            film.pause()
            film.box.removeFromSuperview()
        }
        aside = all
        all = [:]
    }
    func takeBack() {
        all = aside
        aside = [:]
        // The page has not heard of it, as it was not in front.
        all.values.filter { !($0 is Drawing) }.forEach { tell($0.node, "paused") }
    }
    func stop() {
        aside.values.forEach { $0.end() }
        aside = [:]
        all.values.forEach { $0.end() }
        all = [:]
        (rings, ringOf) = ([:], [:])
    }

    /// The keys that a page has, by the number of their set, and the set that
    /// each film is opened with.
    private var rings: [UInt32: KeyRing] = [:], ringOf: [UInt32: UInt32] = [:]
    private func hearOfKeys(_ of: UInt32, _ verb: String, _ m: Msg) {
        func ring(_ set: UInt32) -> KeyRing {
            if let r = rings[set] { return r }
            let r = KeyRing { [weak self] session, what, more in self?.page?.hand("a", [Data("\(session)".utf8), Data(what.utf8), more]) }
            rings[set] = r
            return r
        }
        let set = UInt32(m.text(2)) ?? 0
        switch verb {
        case "k-seller" where m.fields.count == 3: ring(of).seller = m.fields[2]
        case "k-ask" where m.fields.count == 5: ring(set).ask(of, name: m.fields[3], data: m.fields[4])
        case "k-answer" where m.fields.count == 3: rings.values.forEach { $0.answer(of, m.fields[2]) }
        case "k-close": rings.values.forEach { $0.close(of) }
        case "k-for":
            ringOf[of] = set
            (all[of] as? LockedFilm)?.keys = set == 0 ? nil : ring(set)
            if set != 0, let film = all[of] as? FileFilm, film.keys?.isAsked == true { film.open(with: listens(ring(set))) }
        default: break
        }
    }
    /// Has the page hear of the keys that are asked for by films which the
    /// system fetches itself.
    private func listens(_ r: KeyRing) -> KeyRing {
        r.found = { [weak self, weak r] address in
            guard let self, let r else { return }
            for (node, film) in self.all where (film as? FileFilm)?.keys === r { self.page?.hand("a", [Data("\(node)".utf8), Data("k-found".utf8), Data(address.utf8)]) }
        }
        return r
    }
    /// The keys for a film that comes as a list of parts, and may be locked.
    /// Most pages say with which it is to be opened only when they hear so.
    private func keys(for node: UInt32, _ url: URL) -> KeyRing? {
        guard url.pathExtension.lowercased() == "m3u8" else { return nil }
        return listens(rings[ringOf[node] ?? 0] ?? KeyRing { _, _, _ in })
    }
    var isLoud: Bool { all.values.contains { $0.isLoud } }
    #if CHECKS
    // Whoever tries things out may do so at night.
    var isMuted = true { didSet { all.values.forEach { $0.tone() } } }
    #else
    var isMuted = false { didSet { all.values.forEach { $0.tone() } } }
    #endif

    func hear(_ m: Msg) {
        guard let node = UInt32(m.text(0)) else { return }
        let verb = m.text(1)
        if verb == "stop" {
            all.removeValue(forKey: node)?.end()
            page?.placeFilms()
            return
        }
        if verb == "load" || verb == "play" {
            guard let url = URL(string: m.text(2)), url.scheme == "https", m.fields.count == 7 else { return }
            if (all[node] as? FileFilm)?.url != url {
                all.removeValue(forKey: node)?.end()
                guard all.count < Self.most else { return tell(node, "unplayable") }
                all[node] = FileFilm(node, url, cookies: m.text(5), agent: m.text(6), keys: keys(for: node, url), of: self)
            }
        }
        if verb == "surface" {
            if all[node] == nil, all.count >= Self.most { all = all.filter { !($0.value is Drawing) || $0.value.box.superview != nil } }
            if !(all[node] is Drawing) {
                guard all.count < Self.most else { return }
                all.removeValue(forKey: node)?.end()
                all[node] = Drawing(node, of: self)
            }
            (all[node] as? Drawing)?.show(UInt32(m.text(2)) ?? 0, isWhole: m.text(5) == "1")
            if all[node]?.box.superview == nil { page?.placeFilms() }
            return
        }
        if verb.hasPrefix("k-") { return hearOfKeys(node, verb, m) }
        if verb == "track", let film = all[node] as? StreamFilm, m.fields.last?.count == 16 {
            // What is locked only the player of the system can open.
            let locked = LockedFilm(film, of: self)
            film.end()
            locked.keys = rings[ringOf[node] ?? 0]
            all[node] = locked
            page?.placeFilms()
        }
        if verb == "stream" {
            all.removeValue(forKey: node)?.end()
            guard all.count < Self.most else { return tell(node, "unplayable") }
            all[node] = StreamFilm(node, of: self)
        }
        guard let film = all[node] else { return }
        if let pieces = film as? InPieces, pieces.hear(verb, m) { return }
        switch verb {
        case "play": film.play(from: m.number(4))
        // Without a place it goes on from where it is.
        case "go": film.play(from: m.text(2).isEmpty ? .nan : m.number(2))
        case "pause": film.pause()
        case "seek": film.seek(m.number(2))
        case "tone":
            (film.volume, film.rate) = (min(max(m.number(2), 0), 1), min(max(m.number(3), 0.1), 16))
            film.tone()
        default: break
        }
        page?.placeFilms()
    }
    func tell(_ node: UInt32, _ now: String, _ more: [String] = []) {
        page?.send("a", ["\(node)", now] + more)
    }
    func changed() { page?.filmsChanged() }
}

/// What a film stands in within the page. The page counts from its top and the
/// player from its foot, and one that lies right in the page would be seen
/// upside down.
final class FilmBox: NSView {
    init(_ film: NSView) {
        super.init(frame: .zero)
        wantsLayer = true
        film.autoresizingMask = [.width, .height]
        addSubview(film)
    }
    required init?(coder: NSCoder) { fatalError() }
}
/// Without its bar it is only seen, and the mouse is the page's.
final class FilmView: AVPlayerView {
    var hasBar = false
    var playerLayerInside: AVPlayerLayer? {
        func look(_ l: CALayer) -> AVPlayerLayer? { l as? AVPlayerLayer ?? l.sublayers?.lazy.compactMap(look).first }
        return layer.flatMap(look)
    }
    override func hitTest(_ point: NSPoint) -> NSView? { hasBar ? super.hitTest(point) : nil }
}

/// Something that is played for an element of the page.
class Film: NSObject {
    let node: UInt32
    let box: FilmBox
    var volume = 1.0, rate = 1.0
    private(set) weak var owner: Films?
    private(set) var isLoud = false
    /// Whether it is the page that asks for our own bar on it.
    var hasBar = false

    init(_ node: UInt32, _ view: NSView, of owner: Films) {
        (self.node, self.owner, box) = (node, owner, FilmBox(view))
        super.init()
    }
    func end() { box.removeFromSuperview() }
    func play(from: Double) {}
    func pause() {}
    func seek(_ to: Double) {}
    /// Is as loud and as fast as was said.
    func tone() {}
    /// Goes on in a small window of its own, over all others.
    func float() { NSSound.beep() }
    /// How its picture lies in its place.
    func fit(_ how: AVLayerVideoGravity) {}
    var state: String { "" }

    func sounds(_ loud: Bool) {
        if loud != isLoud {
            isLoud = loud
            owner?.changed()
        }
    }
}

/// What a page draws on the graphics processor. It is shown from the memory that
/// it was drawn into, and no point of it is copied on the way.
final class Drawing: Film {
    private let picture = CALayer()

    init(_ node: UInt32, of owner: Films) {
        let view = NSView()
        view.layer = picture
        view.wantsLayer = true
        picture.contentsGravity = .resize
        super.init(node, view, of: owner)
    }
    private static let colors = CGColorSpace(name: CGColorSpace.sRGB)?.copyPropertyList()
    func show(_ id: UInt32, isWhole: Bool) {
        guard let surface = IOSurfaceLookup(id) else { return }
        // Pages mean these colors, and a screen may have others.
        if let colors = Self.colors { IOSurfaceSetValue(surface, kIOSurfaceColorSpace, colors) }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        picture.isOpaque = isWhole
        picture.contents = surface
        CATransaction.commit()
    }
}

/// One that the system plays with everything that belongs to it.
class PlayerFilm: Film {
    let player: AVPlayer
    private let view = FilmView()
    private var watches: [NSKeyValueObservation] = [], of: [NSKeyValueObservation] = []
    private var clock: Any?
    private var floats: AVPictureInPictureController?
    var isWanted = false
    private(set) var last = ""
    /// The second of the film that the player counts from.
    var begins: Double { 0 }
    var seconds: Double { let at = player.currentTime().seconds; return at.isFinite ? at + begins : begins }

    init(_ node: UInt32, _ player: AVPlayer = AVPlayer(), of owner: Films) {
        self.player = player
        super.init(node, view, of: owner)
        view.player = player
        view.controlsStyle = .none
        view.allowsPictureInPicturePlayback = true
        view.showsFullScreenToggleButton = true
        view.updatesNowPlayingInfoCenter = false
        view.wantsLayer = true
        watches = [
            player.observe(\.timeControlStatus) { [weak self] _, _ in DispatchQueue.main.async { self?.moves() } },
            player.observe(\.isMuted) { [weak self] _, _ in DispatchQueue.main.async { self?.hears() } },
        ]
        clock = player.addPeriodicTimeObserver(forInterval: CMTime(value: 1, timescale: 4), queue: .main) { [weak self] _ in
            guard let self, self.player.timeControlStatus == .playing else { return }
            self.say("playing")
        }
    }
    func show(_ item: AVPlayerItem) {
        watch(item)
        player.replaceCurrentItem(with: item)
    }
    /// Hears from now on how this one is doing.
    func watch(_ item: AVPlayerItem) {
        unwatch()
        let center = NotificationCenter.default
        of = [
            item.observe(\.status) { [weak self] i, _ in DispatchQueue.main.async { self?.status(i) } },
            item.observe(\.presentationSize) { [weak self] i, _ in
                DispatchQueue.main.async { if i.status == .readyToPlay { self?.say("ready") } }
            },
        ]
        center.addObserver(self, selector: #selector(ended), name: AVPlayerItem.didPlayToEndTimeNotification, object: item)
        center.addObserver(self, selector: #selector(failed), name: AVPlayerItem.failedToPlayToEndTimeNotification, object: item)
    }
    func unwatch() {
        of = []
        NotificationCenter.default.removeObserver(self)
    }
    override func end() {
        unwatch()
        watches = []
        if let clock { player.removeTimeObserver(clock) }
        clock = nil
        player.pause()
        player.replaceCurrentItem(with: nil)
        view.player = nil
        super.end()
    }

    override var hasBar: Bool { didSet { if hasBar != oldValue { (view.hasBar, view.controlsStyle) = (hasBar, hasBar ? .inline : .none) } } }
    override func fit(_ how: AVLayerVideoGravity) { view.videoGravity = how }
    override func pause() {
        isWanted = false
        player.pause()
    }
    override var state: String { "\(player.timeControlStatus.rawValue)@\(String(format: "%.1f", seconds))" }

    override func float() {
        guard AVPictureInPictureController.isPictureInPictureSupported(), let layer = view.playerLayerInside else { return NSSound.beep() }
        let c = AVPictureInPictureController(playerLayer: layer)
        floats = c
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.2) { c?.startPictureInPicture() }
    }
    override func play(from: Double) {
        isWanted = true
        if from.isFinite, abs(from - seconds) > 0.3 { seek(from) }
        player.playImmediately(atRate: Float(rate))
    }
    override func seek(_ to: Double) {
        guard to.isFinite, to >= begins else { return }
        player.seek(to: CMTime(seconds: to - begins, preferredTimescale: 600), toleranceBefore: .zero, toleranceAfter: .zero)
    }
    override func tone() {
        player.volume = Float(volume)
        player.isMuted = volume == 0 || owner?.isMuted == true
        player.defaultRate = Float(rate)
        if player.rate != 0 { player.rate = Float(rate) }
        hears()
    }
    private func hears() {
        sounds(player.timeControlStatus == .playing && !player.isMuted && player.volume > 0)
    }
    func status(_ item: AVPlayerItem) {
        switch item.status {
        case .readyToPlay: say("ready")
        case .failed:
            // The network, or something that cannot be played.
            let e = item.error as NSError?
            let isNetwork = e?.domain == NSURLErrorDomain || (e?.userInfo[NSUnderlyingErrorKey] as? NSError)?.domain == NSURLErrorDomain
            say(isNetwork ? "lost" : "unplayable")
        default: break
        }
    }
    func moves() {
        hears()
        switch player.timeControlStatus {
        case .playing: say("playing")
        case .waitingToPlayAtSpecifiedRate: say("waiting")
        default: if last == "playing" || last == "waiting" { say("paused") }
        }
    }
    @objc private func ended() { DispatchQueue.main.async { [weak self] in self?.isOver() } }
    func isOver() { say("ended") }
    @objc private func failed() { DispatchQueue.main.async { [weak self] in self?.isLost() } }
    func isLost() { say("lost") }

    func say(_ now: String) {
        last = now
        owner?.tell(node, now, ["\(seconds)"] + about(now))
    }
    /// How long it is, and how large.
    func about(_ now: String) -> [String] {
        guard let item = player.currentItem else { return ["", "0", "0"] }
        let long = item.duration, size = item.presentationSize
        let length = long.isIndefinite && now != "waiting" ? "inf" : long.isNumeric ? "\(long.seconds)" : ""
        return [length, "\(Int(size.width))", "\(Int(size.height))"]
    }
}

/// One whose file the system fetches by itself.
final class FileFilm: PlayerFilm {
    let url: URL
    private(set) var keys: KeyRing?
    private var how: [String: Any] = [:]
    fileprivate init(_ node: UInt32, _ url: URL, cookies: String, agent: String, keys: KeyRing?, of owner: Films) {
        self.url = url
        super.init(node, of: owner)
        let own = cookies.components(separatedBy: "; ").compactMap { one -> HTTPCookie? in
            guard let at = one.firstIndex(of: "=") else { return nil }
            return HTTPCookie(properties: [
                .name: String(one[..<at]), .value: String(one[one.index(after: at)...]),
                .domain: url.host ?? "", .path: "/", .secure: "TRUE",
            ])
        }
        how = [
            AVURLAssetHTTPCookiesKey: own, AVURLAssetHTTPUserAgentKey: agent,
            // Nothing that a film names may lead to a file on this computer.
            AVURLAssetReferenceRestrictionsKey: AVAssetReferenceRestrictions.forbidRemoteReferenceToLocal.rawValue,
        ]
        open(with: keys)
    }
    /// Begins with these keys at hand for what is locked in it.
    func open(with keys: KeyRing?) {
        self.keys = keys
        let asset = AVURLAsset(url: url, options: how)
        keys?.session.addContentKeyRecipient(asset)
        show(AVPlayerItem(asset: asset))
    }
}
