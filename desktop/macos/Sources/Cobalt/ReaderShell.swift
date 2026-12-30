import AppKit
import CobaltKit
import SwiftUI

/// The reader drawn the way the project's site draws one: a flat dark body,
/// deeper below the screen than at its sides as a Clara is, around a screen
/// in the panel's own grey.
///
/// It heads the Reader page, where it is large enough to be a picture of the
/// reader and not a symbol for one. With Cobalt on the reader its screen is
/// Cobalt's launcher, the capture the site publishes; without, a page of a
/// book. A reader that is not there keeps the same outline, drawn in dashes
/// and filled with nothing, so plugging one in fills in the shape that was
/// waiting for it. The small line drawing stays where the reader is not the
/// subject: the steps of an install, an errand, the drop on Send.
///
/// The proportions are the site's stylesheet's, as shares of the width, so
/// the two draw the same reader at any size. There is no maker's mark,
/// because the drawing stands for every supported reader.
struct ReaderShell: View {
    enum Screen: Equatable {
        case blank
        /// The stock reader, showing a page.
        case page
        /// Cobalt’s default sleep picture on an offline reader.
        case asleep
        /// Cobalt's launcher.
        case launcher
        /// The question the reader asks when it is plugged in.
        case connect
    }

    var screen: Screen
    var present = true
    var width: CGFloat = ReaderShell.usual

    /// The width at the head of the Reader page: a picture of the reader
    /// with the facts about it still on the first screen of the window at
    /// the size it opens at.
    static let usual: CGFloat = 156

    /// The width of a reader that is not there: the same outline as one that
    /// is, drawn small enough to be a sign and not an empty frame.
    static let absent: CGFloat = 96

    @Environment(\.colorScheme) private var scheme

    // From .reader-body and .reader-screen in docs/site.css.
    private static let side: CGFloat = 0.086
    private static let below: CGFloat = 0.17
    private static let corner: CGFloat = 0.07
    private static let panelAspect: CGFloat = 1448.0 / 1072.0

    private var inset: CGFloat { width * Self.side }
    private var panelWidth: CGFloat { width - 2 * inset }
    private var panelHeight: CGFloat { panelWidth * Self.panelAspect }
    private var height: CGFloat { inset + panelHeight + width * Self.below }

    var body: some View {
        let body = RoundedRectangle(cornerRadius: width * Self.corner, style: .continuous)
        ZStack(alignment: .top) {
            if present {
                body.fill(Self.bezel(scheme))
                if scheme == .dark {
                    // #222 on a dark window is nearly the window. A hairline
                    // gives the body its edge back, as the system edges a
                    // dark window against another.
                    body.strokeBorder(Color.white.opacity(0.16), lineWidth: 1)
                }
                panel
                    .frame(width: panelWidth, height: panelHeight)
                    .overlay(Rectangle().stroke(Color.black, lineWidth: 1))
                    .padding(.top, inset)
            } else {
                body.strokeBorder(style: StrokeStyle(lineWidth: 1.25, dash: [4, 4]))
                Rectangle()
                    .strokeBorder(style: StrokeStyle(lineWidth: 1, dash: [3, 3]))
                    .frame(width: panelWidth, height: panelHeight)
                    .padding(.top, inset)
            }
        }
        .frame(width: width, height: height)
        .foregroundStyle(.primary.opacity(present ? 1 : 0.4))
        .accessibilityHidden(true)
    }

    /// The panel and what is on it. Ink on the panel is the panel's own near
    /// black, and the panel is the same grey in either appearance, a shade
    /// lower in the dark so it does not glare: it is a picture of a screen
    /// that does not change with the window.
    @ViewBuilder
    private var panel: some View {
        let grey = Self.panel(scheme)
        ZStack(alignment: .topLeading) {
            Color(white: grey)
            switch screen {
            case .blank:
                EmptyView()
            case .launcher:
                if let picture = Launcher.picture(on: grey) {
                    Image(nsImage: picture)
                        .resizable()
                        .interpolation(.high)
                        .antialiased(true)
                }
            case .asleep:
                if let picture = Self.wallpaper {
                    Image(nsImage: picture)
                        .resizable()
                        .scaledToFill()
                        .frame(width: panelWidth, height: panelHeight)
                        .saturation(0)
                } else {
                    pageOfText
                }
            case .page:
                pageOfText
            case .connect:
                question
            }
        }
        .clipped()
    }

    private static let wallpaper: NSImage? = {
        var root = URL(fileURLWithPath: #filePath)
        for _ in 0..<5 { root.deleteLastPathComponent() }
        let url = Bundle.main.url(forResource: "great-wave", withExtension: "jpg")
            ?? root.appendingPathComponent("assets/wallpapers/great-wave.jpg")
        return NSImage(contentsOf: url)
    }()

    /// A page of a book: lines of text down to the foot of the screen, in
    /// paragraphs whose last lines are short.
    private var pageOfText: some View {
        let unit = panelWidth / 46
        let margin = unit * 6
        let thickness = max(unit * 0.55, 1)
        let pitch = unit * 3.2
        let lengths: [CGFloat] = [1, 1, 0.94, 1, 0.52, 1, 0.97, 1, 1, 0.38, 1, 0.95, 1, 0.7]
        let count = max(Int((panelHeight - 2 * margin + pitch - thickness) / pitch), 1)
        return VStack(alignment: .leading, spacing: pitch - thickness) {
            ForEach(0..<count, id: \.self) { line in
                Capsule()
                    .frame(width: (panelWidth - 2 * margin) * lengths[line % lengths.count], height: thickness)
            }
        }
        .foregroundStyle(Color(white: 0.45))
        .padding(margin)
    }

    /// The question a reader asks when a cable is plugged in: two lines of
    /// words over its two buttons, the one that connects filled in.
    private var question: some View {
        let unit = panelWidth / 46
        return VStack(spacing: unit * 4) {
            Image(systemName: "cable.connector").font(.system(size: unit * 10))
            Text("Computer detected".cobaltText).font(.system(size: unit * 3.8, weight: .bold))
            HStack(spacing: unit * 2) {
                Text("Cancel".cobaltText)
                    .frame(width: unit * 17, height: unit * 8)
                    .overlay(RoundedRectangle(cornerRadius: unit).strokeBorder(lineWidth: 0.8))
                Text("Connect".cobaltText)
                    .foregroundStyle(.white)
                    .frame(width: unit * 19, height: unit * 8)
                    .background(.black, in: RoundedRectangle(cornerRadius: unit))
            }
            .font(.system(size: unit * 3.6, weight: .medium))
        }
        .foregroundStyle(.black)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    /// The site's --bezel, and in the dark a step lighter than the window
    /// it sits on.
    private static func bezel(_ scheme: ColorScheme) -> Color {
        scheme == .dark ? Color(white: 0.2) : Color(white: 0x22 / 255)
    }

    /// The site's --panel, #eeeeee.
    private static func panel(_ scheme: ColorScheme) -> CGFloat {
        scheme == .dark ? 0.86 : 0xEE / 255
    }
}

/// What a plugged-in reader's screen is drawn showing.
func shellScreen(of reader: Reader) -> ReaderShell.Screen {
    reader.cobalt != nil ? .launcher : .page
}

/// Cobalt's launcher as the panel shows it.
///
/// The capture is white where the panel is bare, and the site lays it on
/// the panel's grey multiplied, so white is the panel and ink stays ink.
/// That is done here once, into a picture, rather than by a blend in the
/// view, which a drawing of the window to a file does not carry. The row
/// along the top where the reader shows its clock and battery is left bare:
/// the capture's were the ones of the moment it was taken, and a battery
/// level drawn there would read as this reader's.
@MainActor
enum Launcher {
    /// The capture's own height, and how much of its top the clock and the
    /// battery take.
    private static let captureHeight: CGFloat = 1448
    private static let statusRow: CGFloat = 62

    private static var made: [CGFloat: NSImage] = [:]
    private static var missing = false

    static func picture(on grey: CGFloat) -> NSImage? {
        if let picture = made[grey] { return picture }
        guard !missing, let url = LauncherPicture.url(), let capture = NSImage(contentsOf: url),
              let source = capture.cgImage(forProposedRect: nil, context: nil, hints: nil) else {
            missing = true
            return nil
        }
        // Half the capture's size is more than the drawing is ever shown at
        // on a Retina screen, and a quarter of the memory.
        let width = source.width / 2
        let height = source.height / 2
        guard let context = CGContext(
            data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
            space: CGColorSpaceCreateDeviceGray(), bitmapInfo: CGImageAlphaInfo.none.rawValue
        ) else { return nil }
        let whole = CGRect(x: 0, y: 0, width: width, height: height)
        context.setFillColor(gray: grey, alpha: 1)
        context.fill(whole)
        context.interpolationQuality = .high
        context.setBlendMode(.multiply)
        context.draw(source, in: whole)
        context.setBlendMode(.normal)
        let row = CGFloat(height) * statusRow / captureHeight
        context.fill(CGRect(x: 0, y: CGFloat(height) - row, width: CGFloat(width), height: row))
        guard let drawn = context.makeImage() else { return nil }
        let picture = NSImage(cgImage: drawn, size: NSSize(width: width, height: height))
        made[grey] = picture
        return picture
    }
}
