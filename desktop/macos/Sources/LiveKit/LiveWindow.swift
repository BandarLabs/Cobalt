import AppKit
import SwiftUI

@MainActor
public final class LiveWindow: NSObject, NSWindowDelegate {
    private let link: Link
    public init(command: URL) {
        self.link = Link(command: command)
        super.init()
    }
    private var window: NSWindow?

    public func show(readers: [String]) {
        if !link.running {
            link.readers = readers
            if !readers.contains(link.nickname) { link.nickname = readers.first ?? "" }
        }
        if window == nil {
            let made = NSWindow(contentViewController: NSHostingController(rootView: Controls(link: link)))
            made.title = "Live Tools"
            made.styleMask = [.titled, .closable, .miniaturizable]
            made.isReleasedWhenClosed = false
            made.delegate = self
            made.center()
            window = made
        }
        window?.makeKeyAndOrderFront(nil)
    }

    public var isPlayingOrgan: Bool { link.running && link.tool == .organ }

    public func stop() { link.stop() }
    public func windowWillClose(_ notification: Notification) { stop() }
}

private struct Controls: View {
    @ObservedObject var link: Link
    var body: some View {
        VStack(alignment: .leading, spacing: 15) {
            HStack {
                Text("Connection").font(.headline)
                Spacer()
                Picker("Connect over", selection: $link.usb) {
                    Text("USB").tag(true)
                    Text("Wi-Fi").tag(false)
                }.pickerStyle(.segmented).labelsHidden().frame(width: 150).disabled(link.running)
            }
            Group {
                if link.readers.isEmpty {
                    TextField("Saved reader name (optional)", text: $link.nickname)
                } else {
                    Picker("Reader", selection: $link.nickname) {
                        ForEach(link.readers, id: \.self) { name in Text(name).tag(name) }
                    }
                }
                Picker("Use as", selection: $link.tool) {
                    ForEach(Tool.allCases) { tool in Text(tool.rawValue).tag(tool) }
                }.pickerStyle(.segmented).labelsHidden()
                if link.tool == .window {
                    HStack {
                        Picker("Share", selection: $link.selected) {
                            Text("Choose a window").tag(CGWindowID?.none)
                            ForEach(link.windows) { source in Text(source.name).tag(Optional(source.id)) }
                        }
                        Button("Find Windows") { Task { await link.list() } }
                    }
                } else if link.tool == .organ {
                    Toggle("Play sound on this Mac", isOn: $link.sound)
                } else if link.tool == .extended {
                    Text("Shares everything on a second desktop. Requires macOS 14 or later.")
                }
            }.disabled(link.running)
            if link.tool == .keyboard && link.ready {
                TypingArea(link: link).frame(height: 90)
                    .accessibilityLabel("Type on Kobo")
                HStack {
                    Button("Paste text") {
                        if let text = NSPasteboard.general.string(forType: .string) {
                            if text.unicodeScalars.count > 120 || text.contains(where: { $0.isNewline }) {
                                link.status = "Paste one line of up to 120 characters."
                            } else { Keys.insert(text, into: link) }
                        }
                    }
                    Button("Switch apps") { link.type("key alt+tab") }
                    Button("Home") { link.type("key cmd+h") }
                }
            }
            Divider()
            Text(link.status).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            HStack {
                if link.ready && link.tool.display {
                    Button(link.frozen ? "Resume" : "Freeze and Go") { link.freeze() }
                }
                Spacer()
                if link.running {
                    Button("Disconnect") { link.stop() }
                } else {
                    Button("Start") { link.start() }.buttonStyle(.borderedProminent)
                        .disabled(link.tool == .window && link.selected == nil)
                }
            }
        }.padding(22).frame(width: 496)
    }
}

private struct TypingArea: NSViewRepresentable {
    let link: Link
    func makeNSView(context: Context) -> Keys {
        let view = Keys()
        view.link = link
        return view
    }
    func updateNSView(_ nsView: Keys, context: Context) {}
}

/// A first responder confined to this window. No keyboard event monitor.
private final class Keys: NSView {
    weak var link: Link?
    override var acceptsFirstResponder: Bool { true }
    override func mouseDown(with event: NSEvent) { window?.makeFirstResponder(self) }
    override func becomeFirstResponder() -> Bool { needsDisplay = true; return true }
    override func resignFirstResponder() -> Bool { needsDisplay = true; return true }
    override func draw(_ dirtyRect: NSRect) {
        NSColor.textBackgroundColor.setFill()
        let box = NSBezierPath(roundedRect: bounds.insetBy(dx: 2, dy: 2), xRadius: 9, yRadius: 9)
        box.fill()
        let active = window?.firstResponder === self
        (active ? NSColor.keyboardFocusIndicatorColor : NSColor.separatorColor).setStroke()
        box.lineWidth = 2
        box.stroke()
        let title = active ? "Typing on Kobo" : "Click here to type on Kobo"
        (title as NSString).draw(at: NSPoint(x: 18,y: 37), withAttributes: [.foregroundColor: NSColor.labelColor])
    }
    override func keyDown(with event: NSEvent) {
        guard let link else { return }
        if let key = Self.special[event.keyCode] {
            var mods = ""
            if event.modifierFlags.contains(.shift) { mods += "shift+" }
            if event.modifierFlags.contains(.control) { mods += "ctrl+" }
            if event.modifierFlags.contains(.option) { mods += "alt+" }
            link.type("key " + mods + key)
        } else if event.modifierFlags.contains(.control),
                  let letter = event.charactersIgnoringModifiers?.lowercased(), letter.count == 1,
                  letter.first?.isASCII == true, letter.first?.isLetter == true {
            link.type("key ctrl+" + letter)
        } else {
            interpretKeyEvents([event])
        }
    }
    private static let special: [UInt16: String] = [
        36:"enter",76:"enter",51:"backspace",117:"delete",48:"tab",53:"escape",
        123:"left",124:"right",125:"down",126:"up",115:"home",119:"end",116:"pageup",121:"pagedown"
    ]
    override func insertText(_ insertString: Any) {
        guard let link else { return }
        if let text = insertString as? String { Self.insert(text, into: link) }
        else if let text = insertString as? NSAttributedString { Self.insert(text.string, into: link) }
    }
    static func insert(_ text: String, into link: Link) {
        for scalar in text.unicodeScalars where !CharacterSet.controlCharacters.contains(scalar) {
            link.type("text " + String(scalar))
        }
    }
}
