import AppKit

/// Shows the last picture of a page and passes on the mouse and the keys.
final class PageView: NSView {
    var send: (Character, [String]) -> Void = { _, _ in }
    private var frame_: Frame?
    /// What has been scrolled since the page was last asked. One question at a
    /// time, or a page that paints slowly would fall ever further behind.
    private var owed = CGSize.zero
    private var asked: Date?
    private let bar = NSScroller()
    private var cursor = NSCursor.arrow

    override init(frame: NSRect) {
        super.init(frame: frame)
        wantsLayer = true
        layerContentsRedrawPolicy = .never
        layer?.contentsGravity = .topLeft
        layer?.backgroundColor = .white
        bar.scrollerStyle = .overlay
        bar.controlSize = .small
        bar.target = self
        bar.action = #selector(dragged)
        addSubview(bar)
    }
    required init?(coder: NSCoder) { fatalError() }

    override var isFlipped: Bool { true }
    override var acceptsFirstResponder: Bool { true }

    func show(_ f: Frame) {
        frame_ = f
        layer?.contentsScale = window?.backingScaleFactor ?? 2
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        layer?.contents = f.image
        CATransaction.commit()
        let room = Double(bounds.height) / zoom
        bar.isHidden = f.high <= room + 1
        bar.isEnabled = true
        bar.knobProportion = room / max(f.high, 1)
        bar.doubleValue = f.top / max(f.high - room, 1)
        asked = nil
        scrollOn()
    }
    var zoom = 1.0 { didSet { tellSize() } }

    override func layout() {
        super.layout()
        bar.frame = NSRect(x: bounds.width - 12, y: 0, width: 12, height: bounds.height)
    }
    override func setFrameSize(_ size: NSSize) {
        super.setFrameSize(size)
        tellSize()
    }
    override func viewDidChangeBackingProperties() { tellSize() }
    func tellSize() {
        let dots = Double(window?.backingScaleFactor ?? 2)
        let (w, h) = (Int(bounds.width / zoom), Int(bounds.height / zoom))
        if w > 0, h > 0 { send("r", ["\(w)", "\(h)", "\(dots * zoom)"]) }
    }

    private func place(_ e: NSEvent) -> [String] {
        let p = convert(e.locationInWindow, from: nil)
        return ["\(p.x / zoom)", "\(p.y / zoom)"]
    }
    override func updateTrackingAreas() {
        trackingAreas.forEach(removeTrackingArea)
        addTrackingArea(NSTrackingArea(
            rect: .zero, options: [.mouseMoved, .activeInKeyWindow, .inVisibleRect, .cursorUpdate], owner: self))
    }
    override func cursorUpdate(with event: NSEvent) { cursor.set() }
    func point(_ kind: Int) {
        cursor = [NSCursor.arrow, .pointingHand, .iBeam][min(max(kind, 0), 2)]
        cursor.set()
    }
    override func mouseMoved(with e: NSEvent) { send("m", place(e)) }
    override func mouseDragged(with e: NSEvent) { send("m", place(e)) }
    override func mouseDown(with e: NSEvent) {
        window?.makeFirstResponder(self)
        send("d", place(e) + ["\(e.clickCount)"])
    }
    override func mouseUp(with e: NSEvent) { send("u", place(e)) }

    override func scrollWheel(with e: NSEvent) {
        let by = e.hasPreciseScrollingDeltas ? 1.0 : 16.0
        owed.width -= e.scrollingDeltaX * by / zoom
        owed.height -= e.scrollingDeltaY * by / zoom
        lastPlace = place(e)
        scrollOn()
    }
    private var lastPlace = ["0", "0"]
    private func scrollOn() {
        guard owed != .zero, asked.map({ -$0.timeIntervalSinceNow > 0.15 }) ?? true else { return }
        asked = Date()
        send("w", lastPlace + ["\(owed.width)", "\(owed.height)"])
        owed = .zero
    }
    @objc private func dragged() {
        guard let f = frame_ else { return }
        send("s", ["0", "\(bar.doubleValue * max(f.high - Double(bounds.height) / zoom, 0))"])
    }

    private static let names: [Int: String] = [
        36: "Enter", 76: "Enter", 48: "Tab", 51: "Backspace", 53: "Escape", 117: "Delete",
        115: "Home", 119: "End", 116: "PageUp", 121: "PageDown",
        123: "ArrowLeft", 124: "ArrowRight", 125: "ArrowDown", 126: "ArrowUp",
    ]
    override func keyDown(with e: NSEvent) {
        if let name = Self.names[Int(e.keyCode)] { return send("k", [name, held(e)]) }
        if e.charactersIgnoringModifiers == " " { return send("k", [" ", held(e)]) }
        // Other keys go by way of the system, for accents and input methods.
        interpretKeyEvents([e])
    }
    private func held(_ e: NSEvent) -> String {
        [(NSEvent.ModifierFlags.shift, "s"), (.control, "c"), (.option, "a"), (.command, "m")]
            .filter { e.modifierFlags.contains($0.0) }.map(\.1).joined()
    }
    override func insertText(_ text: Any) {
        let text = (text as? NSAttributedString)?.string ?? text as? String ?? ""
        for c in text { send(c.unicodeScalars.count == 1 ? "k" : "t", [String(c)]) }
    }
    override func doCommand(by: Selector) {}
    @objc func copy(_: Any?) { send("k", ["c", "m"]) }
    @objc func cut(_: Any?) { send("k", ["x", "m"]) }
    override func selectAll(_: Any?) { send("k", ["a", "m"]) }
    @objc func paste(_: Any?) {
        if let text = NSPasteboard.general.string(forType: .string) { send("t", [text]) }
    }
}
