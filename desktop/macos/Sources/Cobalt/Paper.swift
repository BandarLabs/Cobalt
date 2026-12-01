import AppKit
import CoreText
import SwiftUI

/// The few colours and faces that are Cobalt's own.
///
/// The window is laid out by the system and keeps the system's fields,
/// switches, menus and sheets. What is Cobalt's is taken from the reader it
/// is for. The page is paper. What is read is set in Literata, the face the
/// reader sets its books in, so a title here is the title the owner will see
/// on the reader an hour later. What is pressed is drawn in ink, a solid
/// button or a hairline one, the two a screen with sixteen greys has. And
/// there is one blue, kept for what is a link or is under way.
enum Paper {
    /// The ground everything in the detail pane sits on: warm paper by day
    /// and true dark by night, the same pair the browser page uses, so the
    /// two front ends are recognisably one thing.
    static let ground = Color(nsColor: dynamic(light: 0xF6F4ED, dark: 0x171613))

    /// Ink: what a line is drawn in and a solid button is filled with.
    /// Near black on paper and paper on black, never the pure ends, which
    /// on a backlit screen ring where on a reader they rest.
    static let ink = Color(nsColor: dynamic(light: 0x1B1A17, dark: 0xE9E6DC))

    /// A sheet laid on the ground: a shade lighter than the paper under
    /// it, as a page is against a desk.
    static let sheet = Color(nsColor: dynamic(light: 0xFCFBF7, dark: 0x1F1E1A))

    /// A panel a shade off the ground, for a note or a command's words.
    static let inset = Color(nsColor: NSColor(name: nil) { appearance in
        isDark(appearance) ? NSColor.white.withAlphaComponent(0.06) : NSColor.black.withAlphaComponent(0.045)
    })

    static let rule = Color(nsColor: NSColor(name: nil) { appearance in
        isDark(appearance) ? NSColor.white.withAlphaComponent(0.14) : NSColor.black.withAlphaComponent(0.12)
    })

    /// The project's blue, darkened until it carries white text on paper
    /// and held back at night so a button does not glare.
    static let accent = Color(nsColor: dynamic(light: 0x2B5597, dark: 0x4A78C2))

    /// The same blue as it reads when it is text and not a fill.
    static let link = Color(nsColor: dynamic(light: 0x2B5597, dark: 0x8FB3EA))

    /// The book face, for the reader's name and for anything that is read
    /// rather than pressed: Literata when the app carries it, and the
    /// system's own book face when it was started without its bundle.
    ///
    /// Literata has two weights here, the two the reader has. Anything asked
    /// for heavier than regular is the semibold, so a call that says medium
    /// and one that says bold agree on the page as they do on the reader.
    static func serif(_ size: CGFloat, _ weight: Font.Weight = .regular) -> Font {
        guard Faces.literata else { return .system(size: size, weight: weight, design: .serif) }
        return .custom(weight == .regular ? "Literata-Regular" : "Literata-SemiBold", fixedSize: size)
    }

    /// The same face leaning, for the one or two places a title is quoted.
    static func italic(_ size: CGFloat) -> Font {
        guard Faces.literata else { return .system(size: size, design: .serif).italic() }
        return .custom("Literata-Italic", fixedSize: size)
    }

    /// The widest a column of reading runs before the lines get too long
    /// to follow back.
    static let column: CGFloat = 620

    private static func isDark(_ appearance: NSAppearance) -> Bool {
        appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
    }

    private static func dynamic(light: Int, dark: Int) -> NSColor {
        NSColor(name: nil) { appearance in
            let hex = isDark(appearance) ? dark : light
            return NSColor(
                srgbRed: CGFloat((hex >> 16) & 0xFF) / 255,
                green: CGFloat((hex >> 8) & 0xFF) / 255,
                blue: CGFloat(hex & 0xFF) / 255,
                alpha: 1
            )
        }
    }
}

/// The reader's faces, made known to this process.
///
/// The bundle carries the same three files the reader does, copied from the
/// one place the project keeps them, and names their folder in its list so
/// the system loads them before the first view is drawn. A build run from
/// the package has no bundle. It finds the files where the package sits in
/// the repository, which is what lets every state be drawn to a file, and
/// tested, in the face it ships in.
enum Faces {
    /// Whether Literata can be asked for by name. Read once: a face does
    /// not come or go while the app runs.
    static let literata: Bool = {
        register()
        return NSFont(name: "Literata-Regular", size: 12) != nil && NSFont(name: "Literata-SemiBold", size: 12) != nil
    }()

    private static func register() {
        let bundled = Bundle.main.resourceURL?.appendingPathComponent("Fonts", isDirectory: true)
        // desktop/macos/Sources/Cobalt/Paper.swift, four folders below the
        // repository this file was compiled in.
        let source = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().deletingLastPathComponent()
            .appendingPathComponent("crates/kobo-text/fonts", isDirectory: true)
        for folder in [bundled, source].compactMap({ $0 }) {
            let files = ["Literata-Regular.ttf", "Literata-SemiBold.ttf", "Literata-Italic.ttf"].map { folder.appendingPathComponent($0) }
            guard files.allSatisfy({ FileManager.default.fileExists(atPath: $0.path) }) else { continue }
            // A face the system already loaded from the bundle's list is
            // refused here as a duplicate, which is the answer wanted.
            for file in files { CTFontManagerRegisterFontsForURL(file as CFURL, .process, nil) }
            return
        }
    }
}

/// A button drawn in ink: solid for the one thing a place is for, a
/// hairline for everything else.
///
/// The measurements are the system's, so a row of these sits where a row of
/// the system's own would and a field beside one lines up with it. Only the
/// drawing differs. A solid button inverts, ink for its ground and paper
/// for its words, which is how the reader marks the thing that is chosen.
struct InkButtonStyle: ButtonStyle {
    var solid = false

    func makeBody(configuration: Configuration) -> some View {
        Face(configuration: configuration, solid: solid)
    }

    private struct Face: View {
        let configuration: Configuration
        let solid: Bool
        @Environment(\.isEnabled) private var enabled
        @Environment(\.controlSize) private var size
        @State private var hovered = false

        var body: some View {
            let small = size == .small || size == .mini
            let shape = RoundedRectangle(cornerRadius: 5, style: .continuous)
            configuration.label
                .font(.system(size: small ? 11.5 : 13, weight: solid ? .semibold : .medium))
                .lineLimit(1)
                .padding(.horizontal, small ? 9 : 13)
                .frame(minHeight: small ? 21 : 26)
                .foregroundStyle(solid ? Paper.ground : Paper.ink)
                .background {
                    if solid {
                        shape.fill(Paper.ink.opacity(configuration.isPressed ? 0.72 : hovered ? 0.86 : 1))
                    } else {
                        shape.fill(Paper.ink.opacity(configuration.isPressed ? 0.12 : hovered ? 0.06 : 0))
                    }
                }
                .overlay {
                    if !solid { shape.strokeBorder(Paper.ink.opacity(0.42), lineWidth: 1) }
                }
                .opacity(enabled ? 1 : 0.38)
                .contentShape(shape)
                .onHover { hovered = $0 && enabled }
        }
    }
}

/// What the window keeps for itself: things that are about the window and
/// not about any reader, so they have no place in the record the server
/// fills in.
@MainActor
final class Desk: ObservableObject {
    /// The owner has asked to add another reader and is being shown how.
    @Published var addingReader = false
    /// Raised to send the keyboard to the web address field, from the menu.
    @Published var addressFocus = 0
    /// Something is being held over the window and has not been let go.
    @Published var dropping = false
    /// True while the window is being drawn to a file. A window that is not
    /// on screen is never the key window, and the system draws a button in
    /// a window that is not key as if it were switched off.
    var rendering = false
}
