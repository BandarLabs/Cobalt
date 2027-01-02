import AppKit
import ApplicationServices

/// Opens links pressed on the reader, and goes back from them.
///
/// A link is opened the way one in a message is, in a tab of its own, so that
/// the page it was in stays where it was left and going back is going back to
/// that tab. Nothing opened here is ever closed here: by the time the reader
/// goes back, the owner may be using it.
///
/// Nor is anything brought to the front that can be read where it stands. The
/// reader may be in another room, and somebody else typing here.
final class Following {
    /// The tab a link was in.
    private struct Left {
        var key: String
        var address: String
        var program: pid_t
        /// The browser it was in, which may not be running any more.
        var browser: URL?
        var window: AXUIElement?
        var number: UInt32?
        var tab: AXUIElement?
    }

    private var left: [Left] = []
    private static let most = 12

    /// Whether `address` is one to hand to a browser. The words of a page are
    /// written by whoever wrote it, and an address can also open a program or
    /// a file.
    static func isOpenable(_ address: String) -> URL? {
        guard let url = URL(string: address), let scheme = url.scheme?.lowercased(),
            ["http", "https"].contains(scheme), url.host?.isEmpty == false
        else { return nil }
        return url
    }

    /// Opens `url` in the browser the page is in, or the owner's own when it
    /// is not in one. `failed` is called when it could not be.
    func visit(
        _ url: URL, from page: Engine.Page, in window: AXUIElement?, numbered number: UInt32?,
        failed: @escaping () -> Void
    ) {
        let program = NSRunningApplication(processIdentifier: page.pid)
        let isBrowser = Private.browsers.contains(program?.bundleIdentifier ?? "")
        left.removeAll { $0.key == page.key }
        left.append(
            Left(
                key: page.key, address: page.address, program: page.pid,
                browser: isBrowser ? program?.bundleURL : nil, window: window,
                number: number, tab: window.flatMap(Self.openTab)))
        if left.count > Self.most { left.removeFirst() }
        Self.open(url, in: left.last?.browser, quietly: number != nil, failed: failed)
    }

    private static func open(
        _ url: URL, in browser: URL?, quietly: Bool, failed: @escaping () -> Void
    ) {
        if quietly { keepInFront(for: settling) }
        let settings = NSWorkspace.OpenConfiguration()
        settings.activates = !quietly
        let done: @Sendable (NSRunningApplication?, (any Error)?) -> Void = { _, error in
            if error != nil { failed() }
        }
        if let browser {
            NSWorkspace.shared.open(
                [url], withApplicationAt: browser, configuration: settings,
                completionHandler: done)
        } else {
            NSWorkspace.shared.open(url, configuration: settings, completionHandler: done)
        }
    }

    /// How long a browser is watched for bringing itself to the front.
    static let settling = 2.0

    /// Puts the program in front back there if another takes its place in the
    /// next `seconds`.
    ///
    /// A browser asked to open a page quietly may still come forward to show
    /// it, over whatever is being typed into. A click or a key that changes
    /// programs is somebody doing it, and is let be.
    private static func keepInFront(for seconds: Double) {
        guard let front = NSWorkspace.shared.frontmostApplication else { return }
        let ends = Date().addingTimeInterval(seconds)
        DispatchQueue.global(qos: .userInteractive).async {
            while Date() < ends {
                let now = NSWorkspace.shared.frontmostApplication
                if let now, now.processIdentifier != front.processIdentifier {
                    guard !isByHand else { return }
                    AXUIElementSetAttributeValue(
                        AXUIElementCreateApplication(front.processIdentifier),
                        kAXFrontmostAttribute as CFString, kCFBooleanTrue)
                }
                usleep(15_000)
            }
        }
    }

    /// Whether a button or a key has gone down in the last moment.
    private static var isByHand: Bool {
        [CGEventType.leftMouseDown, .leftMouseUp, .flagsChanged].contains {
            CGEventSource.secondsSinceLastEventType(.combinedSessionState, eventType: $0) < 0.4
        }
    }

    /// How a page was gone back to.
    enum Way {
        /// It is open again in the window with this number.
        case tab(UInt32?)
        /// It had been closed, and is being opened again.
        case again
        case gone
    }

    /// Goes back to the page with this key. `standing` are the windows on the
    /// screen. `failed` is called when it had to be opened again and could not
    /// be.
    func goBack(
        to key: String, among standing: [UInt32], failed: @escaping () -> Void
    ) -> Way {
        guard let at = left.lastIndex(where: { $0.key == key }) else { return .gone }
        let page = left[at]
        left.removeSubrange(at...)
        let stands = standing.contains { $0 == page.number }
        let program = NSRunningApplication(processIdentifier: page.program)
        if let program, !program.isTerminated, let window = page.window,
            Eyes.text(window, "AXRole") == "AXWindow"
        {
            // A window with one page in it has no tabs to press.
            let pressed =
                page.tab.map {
                    AXUIElementPerformAction($0, kAXPressAction as CFString) == .success
                } ?? (Self.openTab(in: window) == nil)
            if pressed {
                if !stands {
                    AXUIElementPerformAction(window, kAXRaiseAction as CFString)
                    program.activate()
                }
                return .tab(page.number)
            }
        }
        // The tab has been closed since, and the page is opened again.
        guard let url = Self.isOpenable(page.address) else { return .gone }
        Self.open(url, in: page.browser, quietly: stands, failed: failed)
        return .again
    }

    /// The tab that is open in a browser's window.
    private static func openTab(in window: AXUIElement) -> AXUIElement? {
        var waiting = [window]
        var looked = 0
        while !waiting.isEmpty, looked < 900 {
            let element = waiting.removeFirst()
            looked += 1
            switch Eyes.text(element, "AXRole") {
            // What is in the page is not part of the browser.
            case "AXWebArea", "AXMenuBar", "AXStaticText", "AXImage": continue
            case "AXRadioButton", "AXTab":
                if Eyes.text(element, "AXSubrole") == "AXTabButton"
                    || Eyes.text(element, "AXRole") == "AXTab",
                    (Eyes.value(element, "AXValue") as? NSNumber)?.intValue == 1
                {
                    return element
                }
                continue
            default: waiting += Eyes.elements(element, "AXChildren")
            }
        }
        return nil
    }
}
