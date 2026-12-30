import AppKit
import DisplayBridge
import ScreenCaptureKit
import ImageIO
import UniformTypeIdentifiers

enum SharingError: String, LocalizedError {
    case permission = "Allow Screen Recording for Cobalt in System Settings, then reopen Cobalt."
    case unavailable = "This Mac could not create an extended display. Try sharing a window instead."
    case gone = "That window is no longer available."
    case frame = "Could not prepare the picture for the reader."
    case audio = "The Mac’s instrument sound bank is unavailable. Use a USB MIDI application."
    var errorDescription: String? { rawValue }
}

struct Source: Identifiable, Hashable {
    let id: CGWindowID
    let name: String
}

struct Panel {
    let width: Int
    let height: Int

    init?(_ line: String) {
        let words = line.split(separator: " ")
        guard words.count == 3, words[0] == "LIVE", let w = Int(words[1]), let h = Int(words[2]),
              (320...4096).contains(w), (320...4096).contains(h) else { return nil }
        width = w
        height = h
    }

    func png(_ image: CGImage) throws -> Data {
        let mono = CGColorSpaceCreateDeviceGray()
        guard let canvas = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8,
                                     bytesPerRow: width, space: mono, bitmapInfo: CGImageAlphaInfo.none.rawValue)
        else { throw SharingError.frame }
        let area = CGRect(x: 0, y: 0, width: width, height: height)
        canvas.setFillColor(gray: 1, alpha: 1)
        canvas.fill(area)
        let scale = min(area.width / CGFloat(image.width), area.height / CGFloat(image.height))
        let w = CGFloat(image.width) * scale, h = CGFloat(image.height) * scale
        canvas.interpolationQuality = .high
        canvas.draw(image, in: CGRect(x: (area.width-w)/2, y: (area.height-h)/2, width: w, height: h))
        let bytes = NSMutableData()
        guard let picture = canvas.makeImage(),
              let encoder = CGImageDestinationCreateWithData(bytes, UTType.png.identifier as CFString, 1, nil)
        else { throw SharingError.frame }
        CGImageDestinationAddImage(encoder, picture, nil)
        guard CGImageDestinationFinalize(encoder), bytes.length <= 4 * 1024 * 1024 else { throw SharingError.frame }
        return bytes as Data
    }
}

@available(macOS 14, *)
@MainActor
final class Share {
    private var desktop: CobaltDesktop?
    private var filter: SCContentFilter?
    private var last: Data?

    static func sources() async throws -> [Source] {
        guard CGPreflightScreenCaptureAccess() || CGRequestScreenCaptureAccess() else { throw SharingError.permission }
        let content = try await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: true)
        return content.windows.compactMap { window in
            guard let app = window.owningApplication, window.windowLayer == 0,
                  app.processID != ProcessInfo.processInfo.processIdentifier,
                  let title = window.title, !title.isEmpty else { return nil }
            return Source(id: window.windowID, name: "\(app.applicationName) — \(title)")
        }
    }

    func start(panel: Panel, window: CGWindowID?) async throws {
        guard CGPreflightScreenCaptureAccess() || CGRequestScreenCaptureAccess() else { throw SharingError.permission }
        if let window {
            let content = try await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: true)
            guard let source = content.windows.first(where: { $0.windowID == window }) else { throw SharingError.gone }
            filter = SCContentFilter(desktopIndependentWindow: source)
            return
        }
        guard let screen = CobaltDesktop(width: UInt32(panel.width), height: UInt32(panel.height)) else {
            throw SharingError.unavailable
        }
        desktop = screen
        for _ in 0..<20 {
            try await Task.sleep(for: .milliseconds(250))
            let content = try await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: true)
            if let display = content.displays.first(where: { $0.displayID == screen.displayID }),
               CGDisplayIsActive(screen.displayID) != 0, CGDisplayIsInMirrorSet(screen.displayID) == 0 {
                filter = SCContentFilter(display: display, excludingWindows: [])
                return
            }
        }
        throw SharingError.unavailable
    }

    func capture(panel: Panel) async throws -> Data? {
        guard let filter else { throw SharingError.gone }
        let config = SCStreamConfiguration()
        config.width = panel.width
        config.height = panel.height
        config.showsCursor = true
        config.preservesAspectRatio = true
        let image = try await SCScreenshotManager.captureImage(contentFilter: filter, configuration: config)
        let bytes = try await Task.detached(priority: .userInitiated) { try panel.png(image) }.value
        if bytes == last { return nil }
        last = bytes
        return bytes
    }
}
