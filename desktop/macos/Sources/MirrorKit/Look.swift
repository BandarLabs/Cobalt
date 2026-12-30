import Foundation

/// One look at one program's front window, said in numbers.
///
/// Never the words themselves, only how many there are: this is run against
/// whatever somebody has open to find out why it was or was not shown, and
/// what they had open is not for a log.
public enum Look {
    public static func describe(pid: Int32, html: URL?) -> String {
        guard Eyes.allowed else { return "This program may not read other programs' windows." }
        let scene = Scene.now(only: [pid])
        guard let window = scene.windows.first else { return "no window on the screen" }
        let program = Eyes.program(pid)
        let began = Date()
        func ms() -> Int { Int(Date().timeIntervalSince(began) * 1000) }
        guard let element = Eyes.window(of: program, at: window.frame, titled: window.title) else {
            return "the window is on the screen and the program does not list it"
        }
        var lines = ["window \(Int(window.frame.width))x\(Int(window.frame.height))"]
        for pane in Eyes.panes(in: element).prefix(4) {
            let at = ms()
            var written = Written()
            var reading = Reading.no
            var roles: [String: (count: Int, letters: Int)] = [:]
            if pane.kind == .text {
                written = Styled.page(Eyes.styled(pane.element))
                reading = Judge.read(document: written.letters)
            } else if let tree = Eyes.copy(pane.element) {
                written = PageWriter.write(tree, view: pane.view)
                reading = Judge.read(
                    written, shows: Glance(tree, view: pane.view),
                    isFront: Judge.isFront(tree.address))
                func count(_ piece: Piece) {
                    let name = piece.role + (piece.subrole.isEmpty ? "" : "/" + piece.subrole)
                    roles[name, default: (0, 0)].count += 1
                    roles[name, default: (0, 0)].letters += piece.value.count
                    piece.children.forEach(count)
                }
                count(tree)
            }
            lines.append(
                "\(pane.kind) view \(Int(pane.view.width))x\(Int(pane.view.height)): "
                    + "letters \(written.letters) prose \(written.prose) linked \(written.linked) "
                    + "controls \(written.controls) headings \(written.headings) "
                    + "pictures \(written.pictures) film \(String(format: "%.2f", written.film)) "
                    + "stretch \(written.stretch) lead \(written.lead) reading \(reading) in \(ms() - at) ms")
            if pane.kind != .whole {
                let top = Eyes.wordsAtTop(of: pane.view, in: program, among: written.paragraphs)
                let place = top.flatMap { top in
                    written.paragraphs.firstIndex { !top.isEmpty && $0.contains(top.prefix(60)) }
                }
                let said = top == nil ? "nowhere" : "paragraph \((place ?? 0) + 1)"
                lines.append("  scrolled to \(said) of \(written.paragraphs.count)")
            }
            let most = roles.sorted { $0.value.count > $1.value.count }.prefix(10)
            if !most.isEmpty {
                lines.append(
                    "  "
                        + most.map { "\($0.key) \($0.value.count) (\($0.value.letters))" }
                        .joined(separator: ", "))
            }
            if let html, written.letters > 0 {
                try? written.html.write(to: html, atomically: true, encoding: .utf8)
                lines.append("  written to \(html.path)")
                break
            }
        }
        return lines.joined(separator: "\n")
    }
}
