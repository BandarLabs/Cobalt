import CoreGraphics
import Testing

@testable import MirrorKit

private let blank = PdfSheet(
    lines: [], pictures: [], strokes: [], size: CGSize(width: 600, height: 800))

private func sheet(_ lines: [(String, CGFloat)]) -> PdfSheet {
    var sheet = blank
    sheet.lines = lines.map {
        PdfLine(
            runs: [.init(text: $0.0)], size: 10,
            frame: CGRect(x: 100, y: $0.1, width: 300, height: 12))
    }
    return sheet
}

struct ScriptTests {
    @Test func aFormulaInASentenceKeepsItsSourceAndCanBeSaid() {
        let blocks = Script.blocks(
            "keys of dimension  $d_k$, and divide by  $\\sqrt{d_k}$.", page: 0, sheet: blank)
        guard case .paragraph(let runs) = blocks.first else {
            Issue.record("not a paragraph")
            return
        }
        #expect(runs.map(\.text) == ["keys of dimension ", "d_k", ", and divide by ", "√d_k", "."])
        #expect(runs.map(\.tex) == ["", "d_k", "", "\\sqrt{d_k}", ""])
        #expect(PdfReader.html(runs).contains("<math alttext=\"d_k\"><mtext>d_k</mtext></math>, and"))
    }

    @Test func aFormulaAloneTakesTheNumberWrittenAfterIt() {
        let blocks = Script.blocks("as:\n\n$$ y = \\frac{a}{b} $$\n\n(1)\n\nwhere", page: 0, sheet: blank)
        #expect(
            blocks == [
                .paragraph([.init(text: "as:")]), .formula("y = \\frac{a}{b} \\qquad (1)"),
                .paragraph([.init(text: "where")]),
            ])
    }

    @Test func aConditionInAFormulaStandsApartFromWhatItIsAbout() {
        let blocks = Script.blocks("$$x=1\\mathrm{where}\\mathrm{head}$$", page: 0, sheet: blank)
        #expect(blocks == [.formula("x=1\\text{ where }\\mathrm{head}")])
    }

    @Test func pricesAreNotTakenForAFormula() {
        let blocks = Script.blocks("It cost $5 at first and $10 after.", page: 0, sheet: blank)
        #expect(blocks == [.paragraph([.init(text: "It cost $5 at first and $10 after.")])])
    }

    @Test func aMarkSetAsAFormulaIsOnlyAMark() {
        let blocks = Script.blocks(
            "gradients ${}^{4}$. See Figure $\\boxed{2}$.\n\n$^{4}$To illustrate why.", page: 0,
            sheet: blank)
        #expect(
            blocks == [
                .paragraph([
                    .init(text: "gradients "), .init(text: "4", raised: 1),
                    .init(text: ". See Figure "), .init(text: "2"), .init(text: "."),
                ]),
                .note([.init(text: "4", raised: 1), .init(text: "To illustrate why.")]),
            ])
    }

    @Test func aFigureIsWhereTheModelSaysAndTakesItsLabelsWithIt() {
        let page = sheet([("Scaled Dot-Product Multi-Head", 70), ("of the values, where", 300)])
        let blocks = Script.blocks(
            "Scaled Dot-Product\n\n<img src=\"images/bbox_100_100_900_300.jpg\" />\n\n"
                + "Figure 2: (left) Attention.\n\nof the values, where",
            page: 3, sheet: page)
        #expect(
            blocks == [
                .picture(
                    page: 3, area: CGRect(x: 60, y: 70, width: 480, height: 170), formula: false),
                .caption([.init(text: "Figure 2: (left) Attention.")]),
                .paragraph([.init(text: "of the values, where")]),
            ])
    }

    @Test func aTableKeepsItsRowsAndNothingElse() {
        let blocks = Script.blocks(
            "<table border=1 onclick=\"x()\"><tr><td rowspan=\"2\">Model</td><td>$10^{20}$</td></tr></table>",
            page: 0, sheet: blank)
        guard case .table(let html, let letters) = blocks.first else {
            Issue.record("not a table")
            return
        }
        #expect(
            html == "<table><tr><td rowspan=\"2\">Model</td><td>"
                + "<math alttext=\"10^{20}\"><mtext>10^20</mtext></math></td></tr></table>")
        #expect(letters == 10)
    }

    @Test func thePageNumberAndTheRunningHeadAreLeftOut() {
        let blocks = Script.blocks(
            "Origin of Species 23\n\n# Introduction\n\nIt is.\n\n23", page: 0, sheet: blank,
            furniture: ["origin of species"])
        #expect(blocks == [.heading(1, [.init(text: "Introduction")]), .paragraph([.init(text: "It is.")])])
    }

    @Test func aPageTheModelMadeUpIsNotShown() {
        let page = sheet([
            ("The kingfisher sits by the water and waits for a fish", 100),
            ("to come near enough to be caught in the shallow stream", 120),
        ])
        let read = "The kingfisher sits by the water and waits for a fish to come near enough to be"
        #expect(Script.agrees([.paragraph([.init(text: read)])], with: page, least: 0.85))
        let made = "Certainly! Here is what the document appears to say about birds and rivers"
        #expect(!Script.agrees([.paragraph([.init(text: made)])], with: page, least: 0.85))
        #expect(!Script.agrees([.paragraph([.init(text: "The kingfisher sits")])], with: page, least: 0.85))
    }
}
