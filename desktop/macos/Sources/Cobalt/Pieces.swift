import AppKit
import CobaltKit
import SwiftUI

/// The few measurements the places share, so that a heading in one starts
/// where a heading in the next does.
enum Metrics {
    /// What a grouped form keeps clear on either side of itself. Anything
    /// set in a place beside a form is held to the same edge.
    static let margin: CGFloat = 20
    /// The widest a place of forms and lists runs. Wider than this, the name
    /// of a row and what is true of it drift too far apart to be read as one
    /// line, so the column stops growing and sits in the middle.
    static let column: CGFloat = 660
    /// The widest a paragraph runs before its lines are too long to follow
    /// back to the start of the next.
    static let reading: CGFloat = 600
}

/// What the window keeps for itself: things that are about the window and
/// not about any reader, so they have no place in the record the server
/// fills in.
@MainActor
final class Desk: ObservableObject {
    let tools = ToolSession()
    let availability = MacAvailability()
    let mirroring = Mirroring()
    /// The owner has asked to add another reader and is being shown how.
    @Published var arrival: ReaderArrival?
    var addingReader: Bool { arrival != nil }

    func startAdding(_ store: Companion) {
        arrival = ReaderArrival(store.state?.readers ?? [])
        store.place = .reader
    }

    @Published var installedApp: InstalledCommand.InstalledApp?
    @Published var showCommands = false
    @Published var settingsTab = ReaderSettingsTab.display
    /// The saved Kobo whose settings are open over the window, by name.
    @Published var readerSettings: String?
    /// Raised to send the keyboard to the web address field, from the menu.
    @Published var addressFocus = 0
    /// Something is being held over the window and has not been let go.
    @Published var dropping = false
    /// How much of the store the Apps place is showing.
    @Published var scope: StoreScope = .all
    /// True while the window is being drawn to a file. A window that is not
    /// on screen is never the key window, and the system draws a button in
    /// a window that is not key as if it were switched off.
    var rendering = false
}

/// A place's content: one column in the middle of the pane, scrolling when
/// it is longer than the window.
///
/// The column scrolls as a whole and the forms inside it do not scroll by
/// themselves, so the scroll bar is the pane's and stands at the pane's
/// edge whatever the column's width.
struct Page<Content: View>: View {
    var width: CGFloat = Metrics.column
    @ViewBuilder var content: Content

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                content
            }
            .frame(maxWidth: width, alignment: .topLeading)
            .frame(maxWidth: .infinity)
            .padding(.bottom, 8)
        }
    }
}

/// The system's grouped form, as one part of a page.
///
/// Rows, their separators, the ground they sit on and the type they are set
/// in are all the system's, so a row here is a row in System Settings on
/// whichever release of macOS the window is opened on. A form is a scroll
/// view of its own when left to itself. Here it is made as tall as what is
/// in it and the page does the scrolling.
struct Sections<Content: View>: View {
    @ViewBuilder var content: Content

    var body: some View {
        Form {
            content
        }
        .formStyle(.grouped)
        .scrollDisabled(true)
        .fixedSize(horizontal: false, vertical: true)
    }
}

/// A sentence with any web address in it made a link that opens in the
/// owner's browser.
struct Prose: View {
    var text: String

    init(_ text: String) {
        self.text = text
    }

    var body: some View {
        Text(Self.attributed(text.cobaltText))
            .fixedSize(horizontal: false, vertical: true)
            .textSelection(.enabled)
    }

    static func attributed(_ text: String) -> AttributedString {
        var whole = AttributedString()
        for part in Said.linked(text) {
            var piece = AttributedString(part.text)
            if let link = part.link { piece.link = link }
            whole.append(piece)
        }
        return whole
    }
}

/// Something to know or something that went wrong, with at most a button or
/// two to do something about it.
///
/// What kind it is is said by a symbol in front, the way the system says it
/// in its own settings: a caution has a warning sign, a thing that finished
/// has a tick. The symbol is never the only thing that says so. A caution's
/// sentence is a caution without it, which is what somebody who cannot tell
/// the colours apart reads.
struct Notice<Actions: View>: View {
    enum Kind { case plain, caution, done }

    var kind: Kind
    var text: String
    var detail: String
    @ViewBuilder var actions: Actions

    init(_ text: String, detail: String = "", kind: Kind = .plain, @ViewBuilder actions: () -> Actions) {
        self.kind = kind
        self.text = text
        self.detail = detail
        self.actions = actions()
    }

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Image(systemName: symbol)
                .symbolRenderingMode(.monochrome)
                .foregroundStyle(tint)
                .frame(width: 16)
                .accessibilityLabel(spoken)
            VStack(alignment: .leading, spacing: 4) {
                Prose(text)
                    .fontWeight(detail.isEmpty ? .regular : .medium)
                if !detail.isEmpty {
                    Prose(detail)
                        .foregroundStyle(.secondary)
                }
                if Actions.self != EmptyView.self {
                    HStack(spacing: 8) { actions }
                        .controlSize(.small)
                        .padding(.top, 3)
                }
            }
            Spacer(minLength: 0)
        }
        .accessibilityElement(children: .contain)
    }

    private var symbol: String {
        switch kind {
        case .plain: return "info.circle.fill"
        case .caution: return "exclamationmark.triangle.fill"
        case .done: return "checkmark.circle.fill"
        }
    }

    private var tint: Color {
        switch kind {
        case .plain: return .secondary
        case .caution: return .orange
        case .done: return .green
        }
    }

    private var spoken: String {
        switch kind {
        case .plain: return "Note"
        case .caution: return "Caution"
        case .done: return "Done"
        }
    }
}

extension Notice where Actions == EmptyView {
    init(_ text: String, detail: String = "", kind: Kind = .plain) {
        self.init(text, detail: detail, kind: kind) { EmptyView() }
    }
}

/// What a command said, as headings, paragraphs, steps, facts and the odd
/// command line. The words are the command's.
struct SaidView: View {
    var blocks: [Block]

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            ForEach(Array(blocks.enumerated()), id: \.offset) { index, block in
                row(block)
                    .padding(.top, index > 0 && Self.endsAList(blocks[index - 1], before: block) ? 6 : 0)
            }
        }
    }

    /// Whether one block closes a list that the next does not carry on, so
    /// the eye is given the gap a new paragraph would have had on paper.
    private static func endsAList(_ previous: Block, before next: Block) -> Bool {
        func listed(_ block: Block) -> Bool {
            switch block {
            case .step, .item, .fact, .code: return true
            default: return false
            }
        }
        return listed(previous) && !listed(next)
    }

    @ViewBuilder
    private func row(_ block: Block) -> some View {
        switch block {
        case .heading(let text):
            Text(text.cobaltText)
                .font(.headline)
                .padding(.top, 4)
                .accessibilityAddTraits(.isHeader)
        case .paragraph(let text):
            Prose(text)
        case .step(let number, let text):
            Marked("\(number).") { Prose(text) }
        case .item(let text):
            Marked("•", spoken: false) { Prose(text) }
        case .fact(let name, let value):
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text(name.cobaltText)
                    .foregroundStyle(.secondary)
                    .frame(width: 76, alignment: .leading)
                Text(value)
                    .fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
            }
            .accessibilityElement(children: .combine)
        case .error(let text):
            Prose(Said.sentence(text))
                .fontWeight(.medium)
        case .code(let text):
            CodeLine(text)
        }
    }
}

/// One entry in a list: its number or its bullet in a narrow column of its
/// own, so a second line of the entry starts under the first and not under
/// the mark.
struct Marked<Content: View>: View {
    var mark: String
    var spoken: Bool
    @ViewBuilder var content: Content

    init(_ mark: String, spoken: Bool = true, @ViewBuilder content: () -> Content) {
        self.mark = mark
        self.spoken = spoken
        self.content = content()
    }

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            Text(mark)
                .monospacedDigit()
                .foregroundStyle(.secondary)
                .frame(width: 18, alignment: .trailing)
                .accessibilityHidden(!spoken)
            content
        }
    }
}

/// A command or a path on a line of its own, in the face a terminal would
/// show it in and on a ground that sets it apart from the sentence above.
struct CodeLine: View {
    var text: String

    init(_ text: String) {
        self.text = text
    }

    var body: some View {
        Text(text)
            .font(.system(.callout, design: .monospaced))
            .textSelection(.enabled)
            .fixedSize(horizontal: false, vertical: true)
            .padding(.horizontal, 7)
            .padding(.vertical, 3)
            .background(.quaternary.opacity(0.6), in: RoundedRectangle(cornerRadius: 5, style: .continuous))
    }
}

/// Something worth keeping that nobody needs to read unless they want to:
/// the full report under the steps, or everything a failed command said.
struct Folded<Content: View>: View {
    var title: String
    @State private var open = false
    @ViewBuilder var content: Content

    var body: some View {
        DisclosureGroup(isExpanded: $open) {
            content
                .padding(.top, 6)
                .padding(.leading, 2)
                .frame(maxWidth: .infinity, alignment: .leading)
        } label: {
            Text(title.cobaltText)
                .foregroundStyle(.secondary)
        }
    }
}

/// Whatever is in it, in the middle of the pane.
///
/// A scroll view only so that a window made very short cuts nothing off. At
/// any ordinary size what is in it is shorter than the pane and sits in its
/// middle.
struct Centred<Content: View>: View {
    @ViewBuilder var content: Content

    var body: some View {
        GeometryReader { pane in
            ScrollView {
                VStack(spacing: 18) {
                    content
                }
                .padding(.vertical, 24)
                .frame(maxWidth: .infinity, minHeight: pane.size.height)
            }
        }
    }
}

/// A state with nothing in it but what is true and the one thing to do,
/// set in the middle of the pane the way the system sets an empty folder
/// or a search with no results.
struct EmptyState<Art: View, Actions: View>: View {
    var title: String
    var message: String
    @ViewBuilder var art: Art
    @ViewBuilder var actions: Actions

    init(_ title: String, message: String = "", @ViewBuilder art: () -> Art, @ViewBuilder actions: () -> Actions) {
        self.title = title
        self.message = message
        self.art = art()
        self.actions = actions()
    }

    var body: some View {
        Centred {
            Masthead(title, message: message) { art } actions: { actions }
        }
    }
}

extension EmptyState where Actions == EmptyView {
    init(_ title: String, message: String = "", @ViewBuilder art: () -> Art) {
        self.init(title, message: message, art: art) { EmptyView() }
    }
}

/// A picture over a title, a sentence and what can be done: the head of a
/// place, centred, whether or not anything follows it.
struct Masthead<Art: View, Actions: View>: View {
    var title: String
    var message: String
    @ViewBuilder var art: Art
    @ViewBuilder var actions: Actions

    init(_ title: String, message: String = "", @ViewBuilder art: () -> Art, @ViewBuilder actions: () -> Actions) {
        self.title = title
        self.message = message
        self.art = art()
        self.actions = actions()
    }

    var body: some View {
        VStack(spacing: 12) {
            art
            VStack(spacing: 5) {
                Text(title.cobaltText)
                    .font(Faces.reader(22))
                    .multilineTextAlignment(.center)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityAddTraits(.isHeader)
                if !message.isEmpty {
                    Prose(message)
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.center)
                }
            }
            if Actions.self != EmptyView.self {
                HStack(spacing: 8) { actions }
                    .padding(.top, 4)
            }
        }
        .frame(maxWidth: 440)
        .padding(.horizontal, Metrics.margin)
        .frame(maxWidth: .infinity)
    }
}

extension Masthead where Actions == EmptyView {
    init(_ title: String, message: String = "", @ViewBuilder art: () -> Art) {
        self.init(title, message: message, art: art) { EmptyView() }
    }
}

/// The symbol an empty state is drawn with when it is not about a reader:
/// large, and in the grey the system draws its own in.
struct EmptySymbol: View {
    var name: String

    init(_ name: String) {
        self.name = name
    }

    var body: some View {
        Image(systemName: name)
            .font(.system(size: 40, weight: .light))
            .foregroundStyle(.secondary)
            .accessibilityHidden(true)
    }
}

/// One thing with a beginning and an end, which has the pane to itself
/// while it lasts: a plan to agree to, a job to wait for, how it came out.
///
/// It is set as the steps of an assistant are. A title says where things
/// stand, what there is to read comes under it, and the buttons that move
/// on sit at the trailing edge beneath, the one that carries on last.
///
struct Flow<Art: View, Content: View, Buttons: View>: View {
    var title: String
    var subtitle: String
    @ViewBuilder var art: Art
    @ViewBuilder var content: Content
    @ViewBuilder var buttons: Buttons

    init(_ title: String, subtitle: String = "", @ViewBuilder art: () -> Art, @ViewBuilder content: () -> Content, @ViewBuilder buttons: () -> Buttons) {
        self.title = title
        self.subtitle = subtitle
        self.art = art()
        self.content = content()
        self.buttons = buttons()
    }

    var body: some View {
        Page(width: 560) {
            HStack(spacing: 20) {
                art
                VStack(alignment: .leading, spacing: 5) {
                    Text(title.cobaltText)
                        .font(Faces.reader(23))
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityAddTraits(.isHeader)
                    if !subtitle.isEmpty {
                        Prose(subtitle).foregroundStyle(.secondary)
                    }
                }
            }
            .padding(.horizontal, Metrics.margin)
            .padding(.top, 28)
            VStack(alignment: .leading, spacing: 16) {
                content
                HStack(spacing: 8) {
                    Spacer(minLength: 0)
                    buttons
                }
                .padding(.top, 4)
            }
            .padding(.horizontal, Metrics.margin)
            .padding(.top, 22)
            .padding(.bottom, 20)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

/// How long something has been going, under its bar.
struct Elapsed: View {
    var text: String

    init(_ text: String) {
        self.text = text
    }

    var body: some View {
        Text(text)
            .font(.callout)
            .monospacedDigit()
            .foregroundStyle(.secondary)
            .accessibilityLabel(InterfaceLanguage.format("Running for {0}", "\(text)"))
    }
}

/// A heading over part of a page that is not a form, in the weight the
/// system gives the heading of a form's section, with room at its far end
/// for the one thing that acts on everything under it.
struct Heading<Trailing: View>: View {
    var text: String
    var font: Font
    @ViewBuilder var trailing: Trailing

    init(_ text: String, font: Font = .headline, @ViewBuilder trailing: () -> Trailing) {
        self.text = text
        self.font = font
        self.trailing = trailing()
    }

    var body: some View {
        HStack(alignment: .firstTextBaseline) {
            Text(text.cobaltText)
                .font(font)
                .accessibilityAddTraits(.isHeader)
            Spacer(minLength: 8)
            trailing
        }
    }
}

extension Heading where Trailing == EmptyView {
    init(_ text: String, font: Font = .headline) {
        self.init(text, font: font) { EmptyView() }
    }
}

extension View {
    /// Takes the title out of the toolbar, on the systems that can, and
    /// leaves it as the window's name. An app's page says the app's name
    /// in large type at its head, and the same name in the toolbar an inch
    /// above it said it twice.
    @ViewBuilder
    func untitledToolbar() -> some View {
        if #available(macOS 15.0, *) {
            toolbar(removing: .title)
        } else {
            self
        }
    }

    /// The rounded-end shape the store's Get and Update buttons have, on
    /// the systems that can draw it. The one before draws them as ordinary
    /// buttons, which is what a button there looks like.
    @ViewBuilder
    func pill() -> some View {
        if #available(macOS 14.0, *) {
            buttonBorderShape(.capsule)
        } else {
            self
        }
    }
}
