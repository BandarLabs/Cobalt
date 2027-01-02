import AppKit

/// A window as large as the screen with nothing in it but a page.
final class WideWindow: NSWindow {
    private var before: NSApplication.PresentationOptions = []

    init(_ screen: NSScreen) {
        super.init(contentRect: screen.frame, styleMask: [.borderless], backing: .buffered, defer: false)
        (backgroundColor, isReleasedWhenClosed, animationBehavior) = (.black, false, .none)
        // Over the menu bar, also where that goes around the camera.
        level = .mainMenu + 1
        collectionBehavior = [.fullScreenAuxiliary, .managed]
        contentView = NSView(frame: NSRect(origin: .zero, size: screen.frame.size))
        before = NSApp.presentationOptions
        NSApp.presentationOptions = [.autoHideDock, .autoHideMenuBar]
    }
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { true }
    override func orderOut(_ sender: Any?) {
        NSApp.presentationOptions = before
        super.orderOut(sender)
    }
}
