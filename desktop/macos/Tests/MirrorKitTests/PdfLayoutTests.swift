import CoreGraphics
import Testing

@testable import MirrorKit

/// A line of ten-point type in a column from 100 to 500.
private func line(
    _ text: String, y: CGFloat, x: CGFloat = 100, to right: CGFloat = 500, size: CGFloat = 10,
    bold: Bool = false, maths: Bool = false
) -> PdfLine {
    PdfLine(
        runs: [PdfLine.Run(text: text, bold: bold, maths: maths)], size: size,
        frame: CGRect(x: x, y: y, width: right - x, height: size * 0.95))
}

private func sheet(
    _ lines: [PdfLine], pictures: [CGRect] = [], strokes: [CGRect] = []
) -> PdfSheet {
    PdfSheet(
        lines: lines, pictures: pictures, strokes: strokes, size: CGSize(width: 600, height: 800))
}

private func words(_ block: PdfBlock) -> String {
    switch block {
    case .formula(let tex): tex
    case .table(let html, _): html
    case .listing(let code): code
    case .heading(_, let runs), .paragraph(let runs), .item(let runs), .caption(let runs),
        .note(let runs):
        runs.map(\.text).joined()
    case .picture, .typeset: ""
    }
}

struct PdfLayoutTests {
    /// A page as it is found by looking at a window: a bar, the text, and the
    /// count at the foot.
    private func looked(_ text: [String]) -> [PdfLine] {
        func line(_ words: String, _ y: CGFloat, x: CGFloat = 200) -> PdfLine {
            PdfLine(
                runs: [PdfLine.Run(text: words)], size: 16,
                frame: CGRect(x: x, y: y, width: CGFloat(words.count) * 7.6, height: 17))
        }
        return [line("Library", 12, x: 20), line("Aa", 12, x: 900)]
            + text.enumerated().map { line($1, 90 + CGFloat($0) * 26) }
            + [line("Page 31 of 412", 700, x: 430), line("8%", 700, x: 940)]
    }

    @Test func aBookThatIsOnlyDrawnIsReadWithoutTheBarsRoundIt() {
        let text = [
            "The lamps along the quay had been lit and the last boat was coming in under",
            "oars, slowly, because the tide had turned an hour before and nobody aboard had",
            "slept. A man in the bow held up a lantern and called out a name. No one on the",
            "steps answered him. He called again, and this time a window opened over the",
            "chandler's shop and a woman leaned out with a shawl round her shoulders.",
            "She said that he had better come up, if he was the one they had written to",
            "about the house, and that he should mind the third stair, which was rotten and",
            "had been since the spring. Then the window closed, and he stood there looking at",
            "it with the lantern in his hand until the others had tied up the boat.",
        ]
        let page = Drawn(looked(text), size: CGSize(width: 1000, height: 730))
        #expect(page?.reading == .yes)
        #expect(page?.written.html.contains("the last boat") == true)
        #expect(page?.written.html.contains("Library") == false)
        #expect(page?.written.html.contains("Page 31") == false)
    }

    @Test func wordsOnAMapAreNotAPage() {
        let names = ["Harbour Road", "Old Town", "St Mary's", "Ferry", "Museum", "Mill Lane"]
        #expect(Drawn(looked(names), size: CGSize(width: 1000, height: 730)) == nil)
    }

    @Test func linesOfOneParagraphAreJoinedAndABrokenWordIsMended() {
        let blocks = PdfLayout.blocks([
            sheet([
                line("The kingfisher sits by the water and waits for the smallest sign of move-", y: 200),
                line("ment under the surface before it dives.", y: 212, to: 320),
                line("Then it goes back to the same branch, and it waits there all over again", y: 224),
                line("until the light has gone.", y: 236, to: 220),
            ])
        ])
        #expect(blocks.count == 2)
        #expect(words(blocks[0]).contains("sign of movement under"))
    }

    @Test func aHyphenThatBelongsToTheWordIsKept() {
        let hyphens = PdfLayout.Hyphens([sheet([line("a state-of-the-art and self-attention", y: 1)])])
        #expect(hyphens.keeps("self", "attention"))
        #expect(!hyphens.keeps("atten", "tion"))
    }

    @Test func aSentenceCutByThePageAndAFigureIsClosedUp() {
        let blocks = PdfLayout.blocks([
            sheet([line("The bird was seen on the river every morning of that long winter, and it", y: 600)]),
            sheet(
                [
                    line("Figure 1: The river in winter.", y: 260, to: 300),
                    line("was still there in the spring when the water had gone down again.", y: 300),
                ], pictures: [CGRect(x: 100, y: 80, width: 400, height: 170)]),
        ])
        #expect(words(blocks[0]).contains("winter, and it was still there"))
        guard case .picture(let page, _, let formula) = blocks[1] else {
            Issue.record("the figure comes after the sentence")
            return
        }
        #expect(page == 1 && !formula)
        #expect(words(blocks[2]) == "Figure 1: The river in winter.")
    }

    @Test func whatEveryPageSaysAtItsHeadBelongsToThePage() {
        let pages = (1...4).map { number in
            sheet([
                line("Notes on the River \(number)", y: 30, to: 240, size: 9),
                line("Page \(number) has a sentence of its own that is long enough to be read here.", y: 200),
                line("\(number)", y: 770, x: 295, to: 305),
            ])
        }
        let text = PdfLayout.blocks(pages).map(words).joined(separator: "\n")
        #expect(!text.contains("Notes on the River"))
        #expect(text.contains("Page 3 has a sentence"))
    }

    @Test func aNumberedBoldLineIsAHeadingOfItsDepth() {
        let blocks = PdfLayout.blocks([
            sheet([
                line("3.2 Where it nests", y: 180, to: 210, bold: true),
                line("The nest is a tunnel in the bank with a chamber at the end of it for eggs.", y: 200),
            ])
        ])
        guard case .heading(let level, _) = blocks[0] else {
            Issue.record("the first line is a heading")
            return
        }
        #expect(level == 3)
    }

    @Test func twoColumnsAreReadOneAfterTheOther() {
        let left = (0..<6).map {
            line("left \($0) words that run the whole width of it", y: 200 + CGFloat($0) * 12, x: 50, to: 290)
        }
        let right = (0..<6).map {
            line("right \($0) words that run the whole width of it", y: 200 + CGFloat($0) * 12, x: 310, to: 550)
        }
        let blocks = PdfLayout.blocks([sheet(left + right)])
        #expect(blocks.count == 1)
        #expect(words(blocks[0]).hasPrefix("left 0"))
        #expect(words(blocks[0]).contains("left 5 words that run the whole width of it right 0"))
    }

    @Test func numbersWrittenBeforeAllTheirItemsGoBackInFrontOfThem() {
        let blocks = PdfLayout.blocks([
            sheet([
                line("1)", y: 200, to: 108), line("2)", y: 212, to: 108),
                line("New payments are sent to everybody who is keeping the record of them.", y: 200, x: 118),
                line("Each of them gathers the payments it hears about into a block of them.", y: 212, x: 118),
            ])
        ])
        #expect(blocks.count == 2)
        #expect(words(blocks[0]).hasPrefix("1) New payments"))
        #expect(words(blocks[1]).hasPrefix("2) Each of them"))
    }

    @Test func aTableIsTheGroundBetweenItsRules() {
        let rules = [300, 320, 380].map { CGRect(x: 120, y: CGFloat($0), width: 360, height: 0.5) }
        let blocks = PdfLayout.blocks([
            sheet(
                [
                    line("The table under this line says how many were seen in each of the years.", y: 200),
                    line("Year   Seen", y: 306, x: 130, to: 300),
                    line("2024   14", y: 330, x: 130, to: 300),
                    line("2025   19", y: 350, x: 130, to: 300),
                    line("They have been more common since the water was cleaned a few years ago.", y: 420),
                ], strokes: rules)
        ])
        #expect(blocks.map(words) == [
            "The table under this line says how many were seen in each of the years.", "",
            "They have been more common since the water was cleaned a few years ago.",
        ])
    }
}

struct SightTests {
    @Test func aLongLineMeasuredALittleTallIsStillRunningText() {
        let long = "words enough to be a line of a paragraph and no heading"
        let sizes: [CGFloat] = [10, 10.4, 12.6, 9.8, 10.1]
        let lines = sizes.enumerated().map { line(long, y: CGFloat($0.offset) * 14, size: $0.element) }
        let title = line("The River", y: 100, to: 200, size: 17)
        let evened = Sight.evened(lines + [title])
        #expect(Set(evened.dropLast().map(\.size)).count == 1)
        #expect(evened.last?.size == 17)
    }

    @Test func aScannedPageIsAPictureOfItself() {
        var page = sheet([])
        page.scanned = true
        let whole = CGRect(origin: .zero, size: page.size)
        #expect(PdfLayout.blocks([page]) == [.picture(page: 0, area: whole, formula: false)])
    }
}

struct WrappingTests {
    @Test func bothHalvesOfABrokenWordStayOnOneLine() {
        let word = { (at: Int, wide: Int, joins: Bool) in
            Wrapping.Word(across: at..<(at + wide), down: 0..<20, line: 18, joins: joins)
        }
        let laid = Wrapping.lay(
            [word(0, 60, false), word(70, 30, true), word(0, 30, false)], across: 110, space: 8,
            pitch: 30)
        #expect(laid.words.map(\.x) == [0, 0, 30])
        #expect(laid.words[1].line == laid.words[2].line)
    }

    @Test func theStrokeAtTheEndOfAHalfWordIsTakenOffAndNothingElse() {
        // An upright letter with a hyphen touching it.
        let width = 30
        let height = 20
        var greys = [UInt8](repeating: 255, count: width * height)
        for y in 2..<18 { for x in 2..<6 { greys[y * width + x] = 0 } }
        for y in 9..<11 { for x in 6..<16 { greys[y * width + x] = 0 } }
        let ink = Ink(width: width, height: height, greys: greys)
        let left = ink.withoutHyphen(0..<20, 0..<height, thin: 4)
        #expect(left.upperBound >= 6 && left.upperBound <= 8)
    }
}
