import AppKit
import CobaltKit
import SwiftUI

/// An errand in the Reader place: what it will do, the wait, and how it
/// came out.
///
/// It takes the place over the way a plan and an install do, and for the
/// same reason. It is one thing with a beginning and an end, and the reader
/// behind it is not what the owner is looking at until it is over.
struct ErrandPane: View {
    @EnvironmentObject private var store: Companion
    var errand: Errand

    private var readers: [SavedReader] { store.send.info?.readers ?? [] }

    /// Nobody to check: the list of saved readers has been read and is
    /// empty.
    private var nobody: Bool { errand == .check && store.send.info != nil && readers.isEmpty }

    var body: some View {
        // Read through a timeline so the count of seconds moves while
        // nothing else in the record is changing.
        TimelineView(.periodic(from: .now, by: 1)) { _ in
            let scene = ErrandScene.scene(for: store.errand, computer: store.computer, now: store.clock)
            Flow(scene.heading) {
                if errand == .update {
                    EmptySymbol("laptopcomputer")
                } else {
                    ReaderDrawing(model: "", screen: .blank, cabled: false)
                }
            } content: {
                switch scene.phase {
                case .asking: asking(scene)
                case .running: running(scene)
                case .done: done(scene)
                case .failed: failed(scene)
                }
            } buttons: {
                buttons(scene)
            }
        }
        // Which readers are saved is the Send place's to know, and a check
        // is addressed the way a send is. Keyed to the errand, because the
        // pane is the same pane when one errand is opened over another.
        .task(id: errand) { if errand == .check { await store.loadSend() } }
    }

    @ViewBuilder
    private func asking(_ scene: ErrandScene) -> some View {
        if errand == .update, let update = store.computer?.update {
            FactGrid(facts: [("Installed", "\(update.installed), \(update.channel) channel")])
        }
        if errand == .check, readers.count > 1 {
            FactGrid(facts: []) {
                GridRow {
                    Text("Reader").foregroundStyle(.secondary)
                    SavedReaderPicker(readers: readers)
                }
            }
        } else if errand == .check, let only = readers.first {
            FactGrid(facts: [("Reader", only.name)])
        }
        if nobody {
            Notice("No reader is saved on this computer, so there is none to check. Installing Cobalt on one from here saves it.")
        } else {
            SaidView(blocks: scene.points.map { .item($0) })
        }
        if !store.errand.problem.isEmpty {
            Notice(store.errand.problem, kind: .caution)
        }
    }

    @ViewBuilder
    private func running(_ scene: ErrandScene) -> some View {
        ProgressView()
            .progressViewStyle(.linear)
            .accessibilityLabel(scene.heading)
        Elapsed(scene.elapsed)
        details(scene)
    }

    @ViewBuilder
    private func done(_ scene: ErrandScene) -> some View {
        if scene.newer != nil {
            // The window that ran the update is the release it replaced.
            // Nothing is wrong with it; it is only not the new one.
            Notice("This window is still Cobalt \(store.computer?.kobo ?? "").")
        }
        details(scene)
    }

    @ViewBuilder
    private func failed(_ scene: ErrandScene) -> some View {
        Notice(scene.reason, kind: .caution)
        if !store.errand.problem.isEmpty {
            // Trying again was itself refused, and that is the newer news.
            Notice(store.errand.problem, kind: .caution)
        }
        details(scene)
    }

    @ViewBuilder
    private func details(_ scene: ErrandScene) -> some View {
        if !scene.said.isEmpty {
            Folded(title: "Details") { SaidView(blocks: scene.said) }
        }
    }

    @ViewBuilder
    private func buttons(_ scene: ErrandScene) -> some View {
        switch scene.phase {
        case .asking:
            if store.errand.starting {
                ProgressView().controlSize(.small)
            }
            Button("Cancel", role: .cancel) { store.closeErrand() }
                .keyboardShortcut(.cancelAction)
            Button(scene.verb) { Task { await store.startErrand() } }
                .buttonStyle(.borderedProminent)
                .keyboardShortcut(.defaultAction)
                .disabled(store.errand.starting || nobody)
        case .running:
            EmptyView()
        case .done:
            if let newer = scene.newer {
                Button("Not Now") { store.closeErrand() }
                    .keyboardShortcut(.cancelAction)
                if newer.app != nil {
                    Button("Open Cobalt \(newer.installed)") { Relaunch.open(newer) }
                        .buttonStyle(.borderedProminent)
                        .keyboardShortcut(.defaultAction)
                }
            } else {
                Button("Done") { store.closeErrand() }
                    .buttonStyle(.borderedProminent)
                    .keyboardShortcut(.defaultAction)
            }
        case .failed:
            Button("Back") { store.closeErrand() }
                .keyboardShortcut(.cancelAction)
            Button("Try Again") { Task { await store.startErrand() } }
                .buttonStyle(.borderedProminent)
                .keyboardShortcut(.defaultAction)
                .disabled(store.errand.starting)
        }
    }
}

/// Names and their values in two columns, with room for a row that is a
/// control and not a value.
struct FactGrid<Rows: View>: View {
    var facts: [(String, String)]
    @ViewBuilder var rows: Rows

    var body: some View {
        Grid(alignment: .leadingFirstTextBaseline, horizontalSpacing: 12, verticalSpacing: 6) {
            ForEach(facts, id: \.0) { fact in
                GridRow {
                    Text(fact.0)
                        .foregroundStyle(.secondary)
                        .gridColumnAlignment(.leading)
                    Text(fact.1)
                        .monospacedDigit()
                        .fixedSize(horizontal: false, vertical: true)
                        .textSelection(.enabled)
                }
                .accessibilityElement(children: .combine)
            }
            rows
        }
    }
}

extension FactGrid where Rows == EmptyView {
    init(facts: [(String, String)]) {
        self.init(facts: facts) { EmptyView() }
    }
}

/// Which saved reader something goes to, when there is more than one. It is
/// the choice the Send place keeps, so a reader chosen there is the one
/// chosen here.
struct SavedReaderPicker: View {
    @EnvironmentObject private var store: Companion
    var readers: [SavedReader]

    var body: some View {
        Picker("Reader", selection: Binding(get: { store.send.reader }, set: { store.sendTo(reader: $0) })) {
            ForEach(readers) { reader in
                Text(reader.name).tag(reader.name)
            }
        }
        .labelsHidden()
        .fixedSize()
    }
}

/// Opening the release an update installed, in place of the window that
/// ran the update.
@MainActor
enum Relaunch {
    /// Said to the new copy when it replaces a window the owner could not
    /// see, so that it opens behind their work and does not take the
    /// keyboard from whatever they are doing.
    static let outOfSight = "--out-of-sight"
    /// Said with it when the app was hidden, so the new copy is too.
    static let hidden = "--hidden"

    /// Opens the newly selected app as a second copy and quits this one
    /// once it has started. In that order, so that an app which fails to
    /// open leaves the owner with the window they had and not with nothing.
    ///
    /// The copy opened is the one this window came from, where an update
    /// has replaced it, and otherwise the one beside the installed command.
    static func open(_ update: HostUpdate) {
        let bundle = Bundle.main.bundleURL
        let target = SelfUpdate.relaunchTarget(
            installed: update,
            appVersion: Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String,
            bundle: bundle,
            onDisk: SelfUpdate.versionOnDisk(of: bundle)
        ) ?? update.app.map { URL(fileURLWithPath: $0, isDirectory: true) }
        guard let target else { return }
        let configuration = NSWorkspace.OpenConfiguration()
        configuration.createsNewApplicationInstance = true
        NSWorkspace.shared.openApplication(at: target, configuration: configuration, completionHandler: whenOpened { worked in
            if worked { NSApp.terminate(nil) }
        })
    }

    /// Opens `app` in place of a window the owner cannot see, without
    /// bringing it forward, and quits this one once it has started.
    /// `opened` is told whether it did.
    static func quietly(_ app: URL, hidden: Bool, opened: @escaping @MainActor @Sendable (Bool) -> Void) {
        let configuration = NSWorkspace.OpenConfiguration()
        configuration.createsNewApplicationInstance = true
        configuration.activates = false
        configuration.arguments = hidden ? [outOfSight, Self.hidden] : [outOfSight]
        NSWorkspace.shared.openApplication(at: app, configuration: configuration, completionHandler: whenOpened { worked in
            opened(worked)
            if worked { NSApp.terminate(nil) }
        })
    }

    /// The handler Launch Services calls once a copy has started, which
    /// hands the answer to the main actor.
    ///
    /// Made here, outside the main actor, because Launch Services calls it
    /// on a queue of its own. Written inline in this main-actor enum the
    /// closure was taken to belong to the main actor, and the runtime's
    /// check of that on Launch Services' queue stopped the app: every quiet
    /// swap to an update that had just been installed ended in a crash
    /// report instead of this copy quitting.
    nonisolated static func whenOpened(
        _ then: @escaping @MainActor @Sendable (Bool) -> Void
    ) -> @Sendable (NSRunningApplication?, (any Error)?) -> Void {
        { _, error in
            let worked = error == nil
            Task { @MainActor in then(worked) }
        }
    }
}
