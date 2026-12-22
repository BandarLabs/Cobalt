import AppKit
import CobaltKit
import ImageIO
import SwiftUI

/// A picture of an app on a reader's screen.
///
/// Small, it stands where an app's icon would: the apps have no icons, and
/// the first thing one draws on a reader says what it is better than a
/// badge made up for it would. Large, it is one of the screens on the app's
/// page. Either way the frame is the reader's proportions and always there,
/// so a picture that has not arrived, could not be had or does not exist
/// leaves the same shape behind and nothing around it moves when the
/// picture comes.
struct Picture: View {
    @EnvironmentObject private var store: Companion
    @Environment(\.displayScale) private var density
    var shot: Shot?
    var title: String
    var width: CGFloat
    var radius: CGFloat = 5

    /// The frame is a reader's screen whatever the picture's own shape. A
    /// picture of another shape sits inside it on white, the way it would
    /// on the reader, so a row of frames stays a row.
    private static let proportions: CGFloat = 1072.0 / 1448.0

    static func height(for width: CGFloat) -> CGFloat {
        (width / proportions).rounded()
    }

    static func width(for height: CGFloat) -> CGFloat {
        (height * proportions).rounded()
    }

    /// Whether the picture has yet to be asked for. It becomes true again
    /// when a failed picture is forgotten, which is what asks for it anew.
    private var unasked: Bool {
        guard let shot else { return false }
        return store.store.shots[shot.name] == nil
    }

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
        ZStack {
            if let image {
                Color.white
                Image(nsImage: image)
                    .resizable()
                    .interpolation(.high)
                    .aspectRatio(contentMode: .fit)
            } else {
                // The same white a picture has, so a frame with nothing in
                // it yet is still one of the row of screens it stands in.
                Color.white
                stand
            }
        }
        // Whole points both ways, so the frame never lands on half a pixel.
        .frame(width: width, height: Self.height(for: width))
        .clipShape(shape)
        .overlay(shape.strokeBorder(Color(nsColor: .separatorColor), lineWidth: 1))
        .task(id: "\(shot?.name ?? "")|\(unasked)") {
            if let shot { store.wantShot(shot.name) }
        }
        .accessibilityElement()
        .accessibilityLabel(shot?.caption.isEmpty == false ? shot?.caption.storeCaption ?? title : InterfaceLanguage.format("{0}, no picture", "\(title)"))
        .accessibilityAddTraits(.isImage)
    }

    /// What stands in for a picture there is none of: the app's initial
    /// where an icon would be, and its name where a screen would be.
    @ViewBuilder
    private var stand: some View {
        if width < 140 {
            Text(title.prefix(1).uppercased())
                .font(.system(size: width * 0.42, weight: .semibold))
                .foregroundStyle(Color.black.opacity(0.3))
        } else {
            Text(title)
                .font(.title3)
                .foregroundStyle(Color.black.opacity(0.35))
                .multilineTextAlignment(.center)
                .padding(12)
        }
    }

    private var image: NSImage? {
        guard let shot, case .loaded(let data) = store.store.shots[shot.name] else { return nil }
        // Twice the points is every pixel a dense display has for it, and a
        // picture made no larger than that is all a small frame can show.
        let pixels = Int(Self.height(for: width) * max(density, 2))
        return Pictures.image(named: shot.name, from: data, fitting: pixels)
    }
}

/// Pictures decoded once and kept for the session.
///
/// A reader's screen is a million and a half pixels and the store draws a
/// score of them at the size of an icon. Each is decoded at the size it is
/// drawn, so scrolling the store does not scale twenty full screens down on
/// every frame.
@MainActor
enum Pictures {
    private static var decoded: [String: NSImage] = [:]

    /// The picture, made no taller than the pixels it is to be drawn in.
    /// Asked for at more than a screen's own height it is the whole screen.
    static func image(named name: String, from data: Data, fitting pixels: Int) -> NSImage? {
        // A few sizes cover every frame the window draws, and rounding up to
        // one of them keeps a picture from being decoded again for a frame
        // one point taller.
        let step = pixels <= 320 ? 320 : pixels <= 960 ? 960 : 0
        let key = "\(name)@\(step)"
        if let image = decoded[key] { return image }
        // Bytes that are not a picture are treated as no picture, which the
        // frame already has a look for.
        guard let source = CGImageSourceCreateWithData(data as CFData, nil) else { return nil }
        let made: CGImage?
        if step == 0 {
            made = CGImageSourceCreateImageAtIndex(source, 0, nil)
        } else {
            made = CGImageSourceCreateThumbnailAtIndex(source, 0, [
                kCGImageSourceCreateThumbnailFromImageAlways: true,
                kCGImageSourceThumbnailMaxPixelSize: step,
                kCGImageSourceCreateThumbnailWithTransform: true,
            ] as CFDictionary)
        }
        guard let made, made.width > 0 else { return nil }
        let image = NSImage(cgImage: made, size: NSSize(width: made.width, height: made.height))
        decoded[key] = image
        return image
    }
}
