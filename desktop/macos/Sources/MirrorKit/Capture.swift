import CoreGraphics
import Foundation
import ImageIO
import ScreenCaptureKit
import UniformTypeIdentifiers

/// Pictures of the screen.
public enum Capture {
    public static var allowed: Bool { CGPreflightScreenCaptureAccess() }

    public static func ask() { CGRequestScreenCaptureAccess() }

    /// Part of a screen with only `windows` on it, on white, in greys and
    /// `width` across.
    ///
    /// The windows that may be shown are named, and not the ones that may
    /// not. A message that drops down over the corner of the screen, or a
    /// window opened a moment ago, is in nobody's list and so in no picture.
    @available(macOS 14.0, *)
    static func desktop(
        _ screen: CGRect, showing windows: Set<UInt32>, in area: CGRect, width: Int
    ) async throws -> CGImage {
        let content = try await SCShareableContent.excludingDesktopWindows(
            true, onScreenWindowsOnly: true)
        guard
            let display = content.displays.first(where: { $0.frame.origin == screen.origin })
                ?? content.displays.first
        else { throw Missing.screen }
        let filter = SCContentFilter(
            display: display, including: content.windows.filter { windows.contains($0.windowID) })
        let settings = SCStreamConfiguration()
        // Said even for a whole screen. Left out, and with only some windows
        // to show, those are stretched until they fill the picture, and
        // nothing in it is where it is on the screen.
        settings.sourceRect = area.offsetBy(dx: -display.frame.minX, dy: -display.frame.minY)
        let scale = 2.0
        settings.width = Int(area.width * scale)
        settings.height = Int(area.height * scale)
        settings.showsCursor = false
        let image = try await SCScreenshotManager.captureImage(
            contentFilter: filter, configuration: settings)
        guard let small = grey(image, width: width) else { throw Missing.screen }
        return small
    }

    /// One window, whether or not another is over it.
    @available(macOS 14.0, *)
    static func window(_ id: CGWindowID) async throws -> CGImage {
        let content = try await SCShareableContent.excludingDesktopWindows(
            false, onScreenWindowsOnly: false)
        guard let window = content.windows.first(where: { $0.windowID == id }) else {
            throw Missing.window
        }
        let filter = SCContentFilter(desktopIndependentWindow: window)
        let settings = SCStreamConfiguration()
        let scale = Double(filter.pointPixelScale)
        settings.width = Int(window.frame.width * scale)
        settings.height = Int(window.frame.height * scale)
        settings.showsCursor = false
        settings.ignoreShadowsSingleWindow = true
        return try await SCScreenshotManager.captureImage(
            contentFilter: filter, configuration: settings)
    }

    enum Missing: Error { case screen, window }

    /// The picture in greys, `width` wide at most.
    static func grey(_ image: CGImage, width: Int) -> CGImage? {
        let width = min(width, image.width)
        let height = max(1, image.height * width / image.width)
        guard
            let context = CGContext(
                data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width,
                space: CGColorSpaceCreateDeviceGray(),
                bitmapInfo: CGImageAlphaInfo.none.rawValue)
        else { return nil }
        context.interpolationQuality = .high
        context.setFillColor(gray: 1, alpha: 1)
        context.fill(CGRect(x: 0, y: 0, width: width, height: height))
        context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
        return context.makeImage()
    }

    /// A picture in greys with its dark windows drawn light. `windows` are
    /// where they are in it, front to back.
    static func lightened(_ image: CGImage, windows: [CGRect]) -> CGImage? {
        guard let data = image.dataProvider?.data as Data?,
            image.bitsPerPixel == 8, data.count >= image.bytesPerRow * image.height
        else { return nil }
        var greys = Lighten.Greys(
            bytes: (0..<image.height).flatMap { row in
                data[(data.startIndex + row * image.bytesPerRow)...].prefix(image.width)
            }, width: image.width, height: image.height)
        Lighten.windows(of: &greys, windows)
        guard let provider = CGDataProvider(data: Data(greys.bytes) as CFData) else { return nil }
        return CGImage(
            width: greys.width, height: greys.height, bitsPerComponent: 8, bitsPerPixel: 8,
            bytesPerRow: greys.width, space: CGColorSpaceCreateDeviceGray(),
            bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.none.rawValue),
            provider: provider, decode: nil, shouldInterpolate: false, intent: .defaultIntent)
    }

    /// A few hundred greys standing for the picture, for telling whether it
    /// has changed enough to be worth drawing again.
    static func gist(_ image: CGImage) -> [UInt8] {
        guard let small = grey(image, width: 96), let data = small.dataProvider?.data as Data?
        else { return [] }
        return [UInt8](data)
    }

    /// How much of two gists differs, from nothing to one.
    static func difference(_ one: [UInt8], _ other: [UInt8]) -> Double {
        guard one.count == other.count, !one.isEmpty else { return 1 }
        let moved = zip(one, other).filter { abs(Int($0) - Int($1)) > 24 }.count
        return Double(moved) / Double(one.count)
    }

    static func write(_ image: CGImage, to url: URL) -> Bool {
        guard
            let file = CGImageDestinationCreateWithURL(
                url as CFURL, UTType.png.identifier as CFString, 1, nil)
        else { return false }
        CGImageDestinationAddImage(file, image, nil)
        return CGImageDestinationFinalize(file)
    }
}
