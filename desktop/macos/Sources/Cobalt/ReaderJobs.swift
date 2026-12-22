import AppKit
import CobaltKit
import SwiftUI

/// Keep the Kobo in the same place from USB detection through pairing.
private struct SetupFlow<Content: View, Buttons: View>: View {
    var title: String
    var subtitle: String
    var screen: ReaderShell.Screen
    var hasActions = true
    @ViewBuilder var content: Content
    @ViewBuilder var buttons: Buttons

    var body: some View {
        Page {
            ReaderHeader(screen: screen) {
                Text(title.cobaltText).font(Faces.reader(26)).fixedSize(horizontal: false, vertical: true).accessibilityAddTraits(.isHeader)
                if !subtitle.isEmpty { Text(subtitle).font(.headline).foregroundStyle(.secondary) }
            }
            VStack(alignment: .leading, spacing: 16) { content }
                .padding(24)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            if hasActions {
                HStack(spacing: 8) {
                    Spacer(minLength: 0)
                    buttons
                }
                .controlSize(.large)
                .padding(.horizontal, 24)
                .frame(maxWidth: Metrics.column)
                .padding(.vertical, 14)
                .frame(maxWidth: .infinity)
                .background(.bar)
            }
        }
    }
}

/// The dry run, shown before anything is written, with the one button that
/// writes it.
struct PlanPane: View {
    @EnvironmentObject private var store: Companion
    var reader: Reader
    var plan: Plan
    @State private var starting = false

    private var release: String { plan.release ?? store.computer?.release ?? "" }
    private var firstInstall: Bool { !plan.undo && reader.cobalt == nil && reader.cobaltProblem == nil }
    private var caution: String? {
        guard !plan.undo, let note = plan.untested ?? reader.untested, !note.isEmpty else { return nil }
        return Said.sentence(note)
    }

    private var linking: Bool { !plan.undo && store.needsLinking(reader) }

    private var title: String {
        if plan.undo { return "Remove Cobalt?" }
        if linking { return "Pair this Mac?" }
        if reader.standing == .current { return "Reinstall Cobalt?" }
        return reader.cobalt == nil ? "Install Cobalt on your Kobo?" : "Update Cobalt?"
    }

    /// The button says what will happen in the words the reader's standing
    /// was described in, so installing the same release again is not called
    /// an update.
    private var verb: String {
        if plan.undo { return "Remove Cobalt" }
        if linking { return "Pair This Mac" }
        guard reader.cobalt != nil else { return InterfaceLanguage.format("Install Cobalt {0}", "\(release)") }
        return reader.standing == .current ? "Install Again" : InterfaceLanguage.format("Update to {0}", "\(release)")
    }

    var body: some View {
        SetupFlow(title: title, subtitle: firstInstall ? "\(reader.model) · USB" : reader.model,
                  screen: firstInstall ? .launcher : shellScreen(of: reader)) {
            if let caution {
                let parts = caution.split(separator: ".", maxSplits: 1)
                if parts.count == 2 {
                    Notice(String(parts[0]), detail: parts[1].trimmingCharacters(in: .whitespaces), kind: .caution)
                } else {
                    Notice(caution, kind: .caution)
                }
            }
            if firstInstall {
                VStack(alignment: .leading, spacing: 14) {
                    installFact("book", "Keep your library", "Your books and Kobo software stay in place. Cobalt opens from the Kobo menu.")
                    installFact("lock", "Pair this Mac", "Your Kobo will trust this Mac for Wi-Fi access. If macOS asks for local network access, choose Allow.")
                    installFact("cable.connector", "Keep the cable connected", "Wait for the eject prompt before unplugging your Kobo.")
                }
                Divider()
            } else {
                SaidView(blocks: FirstRun.plan(undo: plan.undo).map { .item($0) })
                if !plan.undo { Notice(FirstRun.localNetworkAhead) }
            }
            Folded(title: plan.undo ? "Removal details" : "Installation details") {
                PlanSteps(lines: plan.lines)
            }
            if !store.reader.error.isEmpty {
                Notice(store.reader.error, kind: .caution)
            }
        } buttons: {
            if starting {
                ProgressView().controlSize(.small)
            }
            Button("Cancel".cobaltText, role: .cancel) { store.closePlan() }
                .keyboardShortcut(.cancelAction)
                .disabled(starting)
            Button(verb.cobaltText, role: plan.undo ? .destructive : nil) {
                starting = true
                Task {
                    await store.agreeToPlan()
                    starting = false
                }
            }
            .buttonStyle(.borderedProminent)
            .keyboardShortcut(caution == nil && !plan.undo ? .defaultAction : nil)
            .disabled(starting || reader.writable == false || store.reader.ejecting || (!plan.undo && !reader.supported))
        }
    }

    private func installFact(_ symbol: String, _ title: String, _ text: String) -> some View {
        HStack(alignment: .top, spacing: 12) {
            Image(systemName: symbol).font(.title3).frame(width: 24).foregroundStyle(.secondary)
            VStack(alignment: .leading, spacing: 3) {
                Text(title.cobaltText).font(.headline)
                Text(text.cobaltText).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
        }
        .accessibilityElement(children: .combine)
    }
}

/// A dry run's own lines, numbered, as the plan steps they are.
private struct PlanSteps: View {
    var lines: [String]

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            ForEach(Array(lines.enumerated()), id: \.offset) { index, line in
                Marked("\(index + 1).") {
                    Text(Said.planStep(line))
                        .fixedSize(horizontal: false, vertical: true)
                        .textSelection(.enabled)
                }
            }
        }
        .font(.callout)
    }
}

/// What repair found and what it would change, with the one button that
/// changes it. Laid out as the install plan is, so it reads the same.
struct RepairPane: View {
    @EnvironmentObject private var store: Companion
    var reader: Reader
    var plan: RepairPlan
    @State private var starting = false

    var body: some View {
        Flow("Repair Cobalt", subtitle: reader.model) {
            ReaderDrawing(model: reader.model, screen: screen(of: reader))
        } content: {
            SaidView(blocks: plan.said.map { .item($0) })
            Folded(title: "Exactly what changes") {
                PlanSteps(lines: plan.lines)
            }
            if !store.reader.error.isEmpty {
                Notice(store.reader.error, kind: .caution)
            }
        } buttons: {
            if starting {
                ProgressView().controlSize(.small)
            }
            Button("Cancel".cobaltText, role: .cancel) { store.closeRepairPlan() }
                .keyboardShortcut(.cancelAction)
            Button("Repair".cobaltText) {
                starting = true
                Task {
                    await store.agreeToRepair()
                    starting = false
                }
            }
            .buttonStyle(.borderedProminent)
            .keyboardShortcut(.defaultAction)
            .disabled(starting || plan.lines.isEmpty)
        }
    }
}

/// A reader job: going, done, or failed with its reason.
///
/// What it said is led by the steps for the owner once it has got to them,
/// with the report of what it did folded away beneath, so that somebody
/// waiting to be told what to do with the reader is told first.
struct JobPane: View {
    @EnvironmentObject private var store: Companion
    var job: FollowedJob

    var body: some View {
        // The clock is read through TimelineView so the count of seconds
        // moves while nothing else in the record is changing.
        TimelineView(.periodic(from: .now, by: 1)) { _ in
            let scene = JobScene.scene(for: job, state: store.state, now: store.clock, language: InterfaceLanguage.presentation)
            if let setup = job.setup, setup.stage != .failed, setup.stage != .unknown, !job.failed || setup.stage != .writing {
                SetupPane(job: job, scene: scene, setup: setup)
            } else {
                Flow(scene.heading) {
                    ReaderArt(volume: job.volume)
                } content: {
                    switch scene.phase {
                    case .running: running(scene)
                    case .done: done(scene)
                    case .failed: failed(scene)
                    }
                } buttons: {
                    switch scene.phase {
                    case .running:
                        EmptyView()
                    case .done:
                        if let folder = scene.backedUp {
                            Button("Show in Finder".cobaltText) {
                                NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: folder)])
                            }
                        }
                        Button("Done".cobaltText) { Task { await store.dismissReaderJob() } }
                            .buttonStyle(.borderedProminent)
                            .keyboardShortcut(.defaultAction)
                    case .failed:
                        Button("Back".cobaltText) { Task { await store.dismissReaderJob() } }
                            .keyboardShortcut(.cancelAction)
                        if job.again != nil {
                            Button("Try Again".cobaltText) { Task { await store.tryReaderJobAgain() } }
                                .buttonStyle(.borderedProminent)
                                .keyboardShortcut(.defaultAction)
                        }
                    }
                }
            }
        }
    }

    @ViewBuilder
    private func running(_ scene: JobScene) -> some View {
        if let fraction = scene.fraction {
            // A backup says how much it has copied, so its bar can.
            ProgressView(value: fraction)
                .progressViewStyle(.linear)
                .accessibilityLabel(scene.heading)
                .accessibilityValue("\(Int((fraction * 100).rounded())) percent")
        } else if scene.stages.isEmpty {
            ProgressView()
                .progressViewStyle(.linear)
                .accessibilityLabel(scene.heading)
        } else {
            // Which of four things is happening, not a log of them, under
            // a bar that says how many of them are behind.
            ProgressView(value: Double(scene.stages.filter { $0.state == .done }.count), total: Double(scene.stages.count))
                .progressViewStyle(.linear)
                .accessibilityLabel(scene.heading)
            StageList(stages: scene.stages)
        }
        Elapsed(scene.elapsed)
        if !scene.waiting.isEmpty {
            Prose(scene.waiting)
        }
        if !scene.pulled.isEmpty {
            Notice(scene.pulled, kind: .caution)
        }
        if !scene.quiet.isEmpty {
            Notice(scene.quiet)
        }
        if scene.turned, !scene.stages.isEmpty {
            OnTheReader(corner: corner)
        }
        if !scene.said.isEmpty {
            Folded(title: "Details") { SaidView(blocks: scene.said) }
        }
    }

    private var corner: String? {
        store.state?.readers.first { $0.volume == job.volume }?.menuCorner ?? store.lastMenuCorner
    }

    @ViewBuilder
    private func done(_ scene: JobScene) -> some View {
        if let reader = scene.connected {
            // A reader still mounted after a finished job has not seen what
            // was written to it, and pulling the cable now can lose the end
            // of it.
            Notice("Eject your Kobo before unplugging it.".cobaltText) {
                if store.computer?.ejects == true {
                    Button("Eject Now".cobaltText) { Task { await store.eject(volume: reader.volume) } }
                        .disabled(store.reader.ejecting)
                }
            }
        }
        if !store.reader.notice.isEmpty {
            Notice(store.reader.notice, kind: .done)
        }
        if !store.reader.error.isEmpty {
            Notice(store.reader.error, kind: .caution)
        }
        if !scene.stages.isEmpty {
            OnTheReader(corner: corner)
        }
        if !scene.said.isEmpty {
            Folded(title: "Details") { SaidView(blocks: scene.said) }
        }
    }

    @ViewBuilder
    private func failed(_ scene: JobScene) -> some View {
        Notice(scene.reason, detail: scene.aftermath, kind: .caution)
        Folded(title: "Details") { SaidView(blocks: scene.next) }
    }
}

/// The reader a job is working on, as it is now: plugged in and showing
/// what it shows, or unplugged and on its own.
struct ReaderArt: View {
    @EnvironmentObject private var store: Companion
    var volume: String?

    var body: some View {
        if let reader = store.state?.readers.first(where: { $0.volume == volume }) {
            ReaderDrawing(model: reader.model, screen: screen(of: reader))
        } else {
            ReaderDrawing(model: "", screen: .blank, cabled: false)
        }
    }
}

/// What to do with the reader after an install, in the owner's words. A
/// kobo command too old to report its stages still prints its own account
/// of these steps; that stays behind the disclosure with the rest of what
/// it said.
private struct OnTheReader: View {
    var corner: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Heading("On the reader")
            SaidView(blocks: FirstRun.onTheReader(menuCorner: corner, language: InterfaceLanguage.presentation)
                .enumerated().map { .step($0.offset + 1, $0.element) })
        }
        .padding(.top, 4)
    }
}

/// The steps of a job as a list that advances: what is behind, what is
/// happening, what is still to come.
///
/// Each step is marked the way the system marks the steps of an install: a
/// tick when it is done, a spinner while it is going, an open ring while it
/// waits its turn.
struct StageList: View {
    var stages: [JobScene.Stage]
    /// False when the step the list has reached is the owner's to take. A
    /// spinner there would say the computer was doing something.
    var working = true

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            ForEach(Array(stages.enumerated()), id: \.offset) { index, stage in
                HStack(alignment: .center, spacing: 8) {
                    mark(stage.state)
                        .frame(width: 16, height: 16)
                    Text(stage.title)
                        .foregroundStyle(stage.state == .waiting ? .secondary : .primary)
                }
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(InterfaceLanguage.format("Step {0}, {1}, {2}", "\(index + 1)", "\(stage.title)", "\(stage.state == .done ? "done" : stage.state == .current ? "in progress" : "not started")"))
            }
        }
    }

    @ViewBuilder
    private func mark(_ state: JobScene.Stage.State) -> some View {
        switch state {
        case .done:
            Image(systemName: "checkmark.circle.fill")
                .symbolRenderingMode(.hierarchical)
                .foregroundStyle(.green)
        case .current:
            if working {
                ProgressView().controlSize(.small)
            } else {
                Image(systemName: "arrow.right.circle.fill")
                    .symbolRenderingMode(.hierarchical)
                    .foregroundStyle(Color.accentColor)
            }
        case .waiting:
            Image(systemName: "circle")
                .foregroundStyle(.tertiary)
        }
    }
}

/// A first install from the moment Cobalt starts being copied to the
/// moment the reader has been found on Wi-Fi and saved. One thing is on
/// screen at a time, and it changes when the server says the last thing
/// has happened; the owner is never left with something to type.
struct SetupPane: View {
    @EnvironmentObject private var store: Companion
    @EnvironmentObject private var desk: Desk
    var job: FollowedJob
    var scene: JobScene
    var setup: SetupProgress

    private var mounted: Reader? {
        store.state?.readers.first { $0.volume == job.volume }
    }

    private var heading: String {
        switch setup.stage {
        case .eject: return mounted == nil ? "Unplug your Kobo" : "Eject your Kobo"
        case .finding: return "Open Cobalt on your Kobo"
        case .securing: return "Pairing with this Mac"
        case .ready: return readyHeading
        case .notFound: return "Couldn’t find your Kobo"
        case .several: return "Found more than one Kobo"
        case .noNetwork: return "This Mac is offline"
        default: return scene.heading
        }
    }

    /// A reader the owner named is called by that name. One saved under
    /// the name every first reader gets is "kobo", which is no name at all
    /// at the head of a sentence.
    private var readyHeading: String {
        guard let name = setup.savedAs, name.lowercased() != "kobo" else {
            return "Your Kobo is ready."
        }
        return InterfaceLanguage.format("{0} is ready.", "\(name)")
    }

    var body: some View {
        if setup.stage == .ready {
            ready
        } else if setup.stage == .several || setup.stage == .noNetwork {
            // One thing is wrong and there is one thing to do about it, so
            // it is said under the heading and the button is under that.
            Page(width: 520) {
                Masthead(heading, message: FirstRun.notFoundCauses(setup.stage).first ?? "") {
                    ReaderDrawing(model: "", screen: .blank, present: false)
                } actions: {
                    LookAgainButtons(stage: setup.stage)
                }
                .padding(.top, 28)
                VStack(alignment: .leading, spacing: 16) {
                    notes
                    if !store.reader.error.isEmpty {
                        Notice(store.reader.error, kind: .caution)
                    }
                    details
                }
                .padding(.horizontal, Metrics.margin)
                .padding(.top, 22)
            }
        } else {
            SetupFlow(title: heading, subtitle: mounted?.model ?? "", screen: setup.stage == .writing ? .page : .launcher,
                      hasActions: setup.stage == .notFound || setup.stage == .eject) {
                if setup.stage == .finding {
                    OnTheReader(corner: mounted?.menuCorner ?? store.lastMenuCorner)
                }
                if !scene.stages.isEmpty {
                    StageList(stages: scene.stages, working: job.running)
                }
                notes
                switch setup.stage {
                case .eject:
                    if mounted != nil {
                        Prose(store.computer?.ejects == true ? "Cobalt is installed. Eject your Kobo before you unplug it." : "Eject your Kobo in Finder, then unplug it.")
                    } else {
                        Prose("After your Kobo restarts, wait one minute on the home screen. Join the same Wi-Fi as this Mac and open Cobalt.")
                    }
                case .finding:
                    finding
                case .notFound:
                    LookAgainCauses(stage: setup.stage)
                default:
                    Elapsed(scene.elapsed)
                    if !scene.waiting.isEmpty { Prose(scene.waiting) }
                    if !scene.pulled.isEmpty { Notice(scene.pulled, kind: .caution) }
                    if !scene.quiet.isEmpty { Notice(scene.quiet) }
                }
                if !store.reader.error.isEmpty, setup.stage == .eject {
                    Notice(store.reader.error, kind: .caution)
                }
                details
            } buttons: {
                switch setup.stage {
                case .eject:
                    if let reader = mounted {
                        if store.computer?.ejects == true {
                            Button("Eject".cobaltText) { Task { await store.ejectThenLook(volume: reader.volume) } }
                                .buttonStyle(.borderedProminent)
                                .keyboardShortcut(.defaultAction)
                                .disabled(store.reader.ejecting)
                        }
                    } else {
                        Button("Find on Wi-Fi".cobaltText) { Task { await store.lookAgain() } }
                            .buttonStyle(.borderedProminent)
                            .keyboardShortcut(.defaultAction)
                    }
                case .notFound:
                    LookAgainButtons(stage: setup.stage)
                default:
                    EmptyView()
                }
            }
        }
    }

    /// What did not go as planned and did not stop it, in the server's own
    /// sentences, before anything is offered.
    private var notes: some View {
        ForEach(setup.notes, id: \.self) { note in
            Notice(note)
        }
    }

    @ViewBuilder
    private var details: some View {
        if !scene.said.isEmpty {
            Folded(title: "Details") { SaidView(blocks: scene.said) }
        }
    }

    @ViewBuilder
    private var finding: some View {
        VStack(alignment: .leading, spacing: 4) {
            ProgressView(value: Double(min(setup.waited, setup.limit)), total: Double(max(setup.limit, 1)))
                .accessibilityLabel("Looking for the reader".cobaltText)
            Text("\(Said.elapsed(TimeInterval(setup.waited))) of \(Said.elapsed(TimeInterval(setup.limit)))")
                .font(.callout)
                .monospacedDigit()
                .foregroundStyle(.secondary)
        }
        if setup.waited * 2 >= setup.limit {
            // Half the time has gone. What is most often missing is said
            // while there is still time to do it.
            Notice("Keep Cobalt open on your Kobo and check that it’s on the same Wi-Fi as this Mac.")
        }
    }

    /// The end of the path: the reader, that it is ready, and the
    /// things most people do next, each a row that goes there.
    private var ready: some View {
        Page {
            ReaderHeader(screen: .launcher) {
                Label("Setup complete".cobaltText, systemImage: "checkmark.circle.fill")
                    .font(.headline).foregroundStyle(.green)
                Text(readyHeading).font(Faces.reader(26)).accessibilityAddTraits(.isHeader)
                Text("You can now send books, articles and apps over Wi-Fi.".cobaltText)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Sections {
                if setup.secured == false || !setup.notes.isEmpty {
                    Section {
                        notes
                        if setup.secured == false {
                            Notice("Couldn’t verify whether other computers can manage this Kobo.".cobaltText, kind: .caution)
                        }
                    }
                }
                Section("Get started".cobaltText) {
                    way("Send a Book or Article", "paperplane") { leave(for: .send) }
                    way("Browse Apps", "square.grid.2x2") { leave(for: .apps) }
                    if let name = setup.savedAs, !name.isEmpty {
                        way("Choose Stable or Beta Updates", "arrow.down.circle") {
                            Task {
                                await store.dismissReaderJob()
                                desk.settingsTab = .updates
                                desk.readerSettings = name
                            }
                        }
                    }
                    way("Set Up the Browser Extension", "globe") {
                        leave(for: .send)
                        NSApp.sendAction(#selector(AppDelegate.showBrowserSettings(_:)), to: nil, from: nil)
                    }
                }
                if !scene.said.isEmpty {
                    Section {
                        details
                    }
                }
            }
            HStack {
                Spacer(minLength: 0)
                Button("Done".cobaltText) { Task { await store.dismissReaderJob() } }
                    .buttonStyle(.borderedProminent)
                    .keyboardShortcut(.defaultAction)
            }
            .padding(.horizontal, Metrics.margin)
            .padding(.bottom, 12)
        }
    }

    /// A row that goes somewhere, with the arrow at its end that says so.
    private func way(_ title: String, _ symbol: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack {
                Label(title, systemImage: symbol)
                Spacer(minLength: 8)
                Image(systemName: "chevron.forward")
                    .font(.footnote.weight(.semibold))
                    .foregroundStyle(.tertiary)
                    .accessibilityHidden(true)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    private func leave(for place: Place) {
        Task {
            await store.dismissReaderJob()
            if place == .apps {
                desk.scope = .all
                store.closeApp()
                store.search("")
            }
            store.place = place
        }
    }
}

/// Why the reader was not found.
struct LookAgainCauses: View {
    @EnvironmentObject private var store: Companion
    var stage: SetupStage

    var body: some View {
        SaidView(blocks: FirstRun.notFoundCauses(stage).map { .item($0) })
        if !store.reader.error.isEmpty {
            Notice(store.reader.error, kind: .caution)
        }
    }
}

/// The one thing to do about a reader that was not found, and the way into
/// System Settings beside it when the system may be what is in the way.
struct LookAgainButtons: View {
    @EnvironmentObject private var store: Companion
    var stage: SetupStage

    var body: some View {
        if stage == .notFound {
            Button("Open Local Network Settings".cobaltText) { NSWorkspace.shared.open(Privacy.localNetwork(origin: store.origin).settings) }
        }
        Button("Scan Again".cobaltText) { Task { await store.lookAgain() } }
            .buttonStyle(.borderedProminent)
            .keyboardShortcut(.defaultAction)
    }
}
