import AppKit
import CobaltKit
import CoreText
import SwiftUI

/// The reader, drawn as plainly as it can be and still be that reader.
///
/// Not an illustration of a product: a few lines that say which of two
/// shapes it is, whether a cable is in it, and what is on its screen as far
/// as this computer knows. A reader that is not there is drawn in dashes.
/// It is drawn in the label's own colour, so it is as dark as the text
/// beside it in either appearance and gains contrast when the text does.
struct ReaderDrawing: View {
    enum Screen: Equatable {
        case blank
        /// The stock reader, showing a page.
        case page
        case cobalt(String)
        /// The question the reader asks when it is plugged in.
        case connect
    }

    var model: String
    var screen: Screen
    var present = true
    /// Whether the cable is drawn. A reader that things are sent to over
    /// Wi-Fi is drawn without one, so the picture does not say to plug it in.
    var cabled = true
    var scale: CGFloat = 1

    /// The readers with page-turn buttons have a wide grip down one side
    /// and are nearly square. The rest are a plain slab.
    private var hasGrip: Bool {
        ["Libra", "Sage", "Forma", "Aura One"].contains { model.contains($0) }
    }

    var body: some View {
        let width: CGFloat = (hasGrip ? 68 : 58) * scale
        let height: CGFloat = 80 * scale
        let cable: CGFloat = 12 * scale
        VStack(spacing: 0) {
            ZStack(alignment: .topLeading) {
                RoundedRectangle(cornerRadius: 6 * scale, style: .continuous)
                    .strokeBorder(style: StrokeStyle(lineWidth: 1.25, dash: present ? [] : [3, 3]))
                RoundedRectangle(cornerRadius: 1.5 * scale)
                    .strokeBorder(style: StrokeStyle(lineWidth: 0.75, dash: present ? [] : [2, 2]))
                    .frame(width: 46 * scale, height: 62 * scale)
                    .overlay { face }
                    .offset(x: 6 * scale, y: 7 * scale)
                if hasGrip {
                    VStack(spacing: 5 * scale) {
                        Capsule().frame(width: 2 * scale, height: 11 * scale)
                        Capsule().frame(width: 2 * scale, height: 11 * scale)
                    }
                    .opacity(present ? 0.8 : 0.35)
                    .offset(x: 58 * scale, y: 25 * scale)
                }
            }
            .frame(width: width, height: height)
            // The cable is only there when the reader is.
            if cabled {
                Rectangle()
                    .frame(width: 1.25, height: cable)
                    .opacity(present ? 1 : 0)
            }
        }
        .foregroundStyle(.primary.opacity(present ? 0.8 : 0.4))
        .accessibilityHidden(true)
    }

    @ViewBuilder
    private var face: some View {
        switch screen {
        case .blank:
            EmptyView()
        case .page:
            VStack(alignment: .leading, spacing: 3.5 * scale) {
                ForEach(0..<7, id: \.self) { line in
                    Capsule()
                        .frame(width: (line == 6 ? 18 : line == 2 ? 30 : 34) * scale, height: 1)
                }
            }
            .opacity(0.45)
        case .cobalt(let version):
            VStack(spacing: 1 * scale) {
                Text("Cobalt")
                    .font(Faces.reader(max(9.5 * scale, 7.5)))
                // Drawn small, the version would be a smudge, and the row
                // it sits in says it in words.
                if scale >= 0.9 {
                    Text(version)
                        .font(.system(size: 7 * scale))
                        .monospacedDigit()
                        .opacity(0.7)
                }
            }
        case .connect:
            VStack(spacing: 4 * scale) {
                Capsule().frame(width: 26 * scale, height: 1).opacity(0.45)
                Capsule().frame(width: 20 * scale, height: 1).opacity(0.45)
                HStack(spacing: 3 * scale) {
                    RoundedRectangle(cornerRadius: 1.5 * scale)
                        .strokeBorder(lineWidth: 0.75)
                        .frame(width: 15 * scale, height: 8 * scale)
                        .opacity(0.5)
                    RoundedRectangle(cornerRadius: 1.5 * scale)
                        .frame(width: 15 * scale, height: 8 * scale)
                }
                .padding(.top, 2 * scale)
            }
        }
    }
}

/// What a plugged-in reader's screen is drawn showing.
func screen(of reader: Reader) -> ReaderDrawing.Screen {
    if let cobalt = reader.cobalt { return .cobalt(cobalt.cobaltVersion) }
    return .page
}

/// The reader's own face, for the one word the drawing sets on its screen.
///
/// Everything the window says is in the system's face. The word on the drawn
/// screen is not something the window says: it is a picture of what the
/// reader shows, and the reader shows it in Literata. The bundle carries
/// that file, copied from the one place the project keeps it, and names its
/// folder in its list so the system loads it before the first view is drawn.
/// A build run from the package has no bundle and finds the file where the
/// package sits in the repository, which is what lets every state be drawn
/// to a file in the face it ships in.
enum Faces {
    private static let name = "Literata-SemiBold"

    /// Whether the face can be asked for by name. Read once: a face does
    /// not come or go while the app runs.
    static let literata: Bool = {
        register()
        return NSFont(name: name, size: 12) != nil
    }()

    /// The reader's face at a size, or the system's own book face when the
    /// app was started without its bundle and outside the repository.
    static func reader(_ size: CGFloat) -> Font {
        literata ? .custom(name, fixedSize: size) : .system(size: size, weight: .medium, design: .serif)
    }

    private static func register() {
        let bundled = Bundle.main.resourceURL?.appendingPathComponent("Fonts", isDirectory: true)
        // desktop/macos/Sources/Cobalt/ReaderDrawing.swift, four folders
        // below the repository this file was compiled in.
        let source = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().deletingLastPathComponent()
            .appendingPathComponent("crates/kobo-text/fonts", isDirectory: true)
        for folder in [bundled, source].compactMap({ $0 }) {
            let file = folder.appendingPathComponent("\(name).ttf")
            guard FileManager.default.fileExists(atPath: file.path) else { continue }
            // A face the system already loaded from the bundle's list is
            // refused here as a duplicate, which is the answer wanted.
            CTFontManagerRegisterFontsForURL(file as CFURL, .process, nil)
            return
        }
    }
}
