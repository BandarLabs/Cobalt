import CoreGraphics
import Dispatch
import Testing

@testable import MirrorKit

private func words(_ text: String, x: Double = 0, y: Double = 0, width: Double = 100) -> Piece {
    Piece("AXStaticText", value: text, frame: CGRect(x: x, y: y, width: width, height: 20))
}

private func box(_ children: [Piece], _ role: String = "AXGroup", subrole: String = "") -> Piece {
    Piece(role, subrole: subrole, children: children)
}

private let sentence =
    "The kingfisher sits by the water and waits for a fish to come near enough to be caught."

struct PageWriterTests {
    @Test func aLinkInASentenceStaysInTheSentence() {
        let link = Piece("AXLink", address: "https://example.org/a", children: [words("a fish")])
        let page = PageWriter.write(box([box([words("It eats "), link, words(" a day.")])]))
        #expect(
            page.html == "\n<p>It eats <a href=\"https://example.org/a\">a fish</a> a day.</p>")
        #expect(page.linked == 6)
    }

    @Test func twoCaptionsOnTwoLinesAreNotRunTogether() {
        let page = PageWriter.write(
            box([box([words("Male", y: 0), words("England", y: 24)])]))
        #expect(page.html.contains("Male England"))
    }

    @Test func aPageOfBoxesAsDeepAsAreReadIsWrittenOffAQueue() async {
        var page = box([words(sentence, width: 400)])
        for _ in 0..<90 { page = box([page]) }
        let deep = page
        let html = await withCheckedContinuation { done in
            DispatchQueue(label: "test.deep").async {
                done.resume(returning: Room.run { PageWriter.write(deep).html })
            }
        }
        #expect(html.contains("The kingfisher sits"))
    }

    /// An essay whose paragraphs are only lines with an empty one between them.
    @Test func anEmptyLineBetweenTwoRunsOfWordsPartsThem() {
        func set(_ text: String, y: Double, height: Double, width: Double = 430) -> Piece {
            Piece("AXStaticText", value: text, frame: CGRect(x: 20, y: y, width: width, height: height))
        }
        func page(_ pieces: Piece...) -> String {
            let column = Piece(
                "AXGroup", frame: CGRect(x: 20, y: 0, width: 435, height: 900), children: pieces)
            return PageWriter.write(box([column])).html
        }
        let one = set(sentence + " " + sentence, y: 0, height: 47)
        #expect(page(one, set(sentence, y: 62, height: 32)).contains("caught. <br><br>The kingfisher"))
        // Lines set well apart, and one paragraph going on in another colour.
        #expect(!page(one, set(sentence, y: 56, height: 32)).contains("<br><br>"))
        #expect(!page(one, set("near the sea.", y: 47, height: 16)).contains("<br><br>"))
        // Further down nothing has a height, and the words themselves tell.
        let below = set(sentence, y: 900, height: 0)
        let after = page(one, set(sentence, y: 62, height: 32), below, below)
        #expect(after.components(separatedBy: "<br><br>").count == 4)
        let going = page(one, below, set("and its mate", y: 900, height: 0, width: 80))
        #expect(going.contains("caught. and its mate"))
    }

    @Test func theMarksAThreadIsWorkedWithAreNotAParagraph() {
        func page(_ text: String) -> String { PageWriter.write(box([box([words(text)])])).html }
        #expect(!page("|  [\u{2013}]").contains("<p>"))
        #expect(!page("\u{25B2}\u{25BC}").contains("<p>"))
        #expect(page("* * *").contains("<p>"))
        #expect(page("[1]").contains("<p>"))
    }

    @Test func theRowUnderAPictureInABoxOfFactsIsItsCaption() {
        func row(_ cell: Piece...) -> Piece {
            Piece("AXRow", children: cell.map { Piece("AXCell", children: [$0]) })
        }
        let bird = Piece(
            "AXImage", address: "https://example.org/bird.jpg",
            frame: CGRect(x: 0, y: 0, width: 250, height: 250))
        let facts = Piece(
            "AXTable",
            children: [row(bird), row(words("Male, England")), row(words("Order"), words("Coraciiformes"))])
        let html = PageWriter.write(box([facts])).html
        #expect(html.contains("<figcaption>Male, England</figcaption></figure>"))
        #expect(html.components(separatedBy: "Male, England").count == 2)
        #expect(html.contains("Coraciiformes"))
    }

    @Test func wordsOutOfSightOnTwoLinesAreNotRunTogether() {
        func hidden(_ text: String, x: Double, width: Double) -> Piece {
            Piece("AXStaticText", value: text, frame: CGRect(x: x, y: 1920, width: width, height: 0))
        }
        func page(_ pieces: Piece...) -> String { PageWriter.write(box([box(pieces)])).html }
        let name = hidden("Ronan Browne", x: 60, width: 115)
        #expect(page(name, hidden("journalist", x: 60, width: 80)).contains("Browne journalist"))
        #expect(page(name, hidden("journalist", x: 40, width: 80)).contains("Browne journalist"))
        #expect(page(name, hidden("s", x: 175, width: 8)).contains("Brownes"))
        // A paragraph over several lines, and a link that ends its last word.
        let long = hidden(String(repeating: sentence, count: 4) + " sea", x: 60, width: 600)
        #expect(page(long, hidden("bird", x: 240, width: 30)).contains("seabird"))
    }

    @Test func marksThatMeanSomethingInAPageAreWrittenAsThemselves() {
        #expect(PageWriter.escaped("plain \u{7FE0} \u{2019}s") == "plain \u{7FE0} \u{2019}s")
        #expect(PageWriter.escaped("a < b && \"c\" > d") == "a &lt; b &amp;&amp; &quot;c&quot; &gt; d")
        #expect(PageWriter.escaped("\u{FEFF}one\u{200B}two\u{FFFC}") == "onetwo")
        #expect(PageWriter.escaped("") == "")
    }

    @Test func scriptsWithoutSpacesAreGivenNone() {
        let page = PageWriter.write(
            box([box([words("\u{7FE0}\u{9CE5}", y: 0), words("\u{6C34}\u{8FBA}", y: 24)])]))
        #expect(page.html.contains("\u{7FE0}\u{9CE5}\u{6C34}\u{8FBA}"))
    }

    @Test func aLineEndedOnPurposeEndsThereAndAWrappedOneDoesNot() {
        let cell = Piece(
            "AXGroup", frame: CGRect(x: 0, y: 0, width: 250, height: 48),
            children: [words("Male", y: 0, width: 30), words("England", y: 24, width: 50)])
        #expect(PageWriter.write(box([cell])).html.contains("Male <br>England"))
        let full = Piece(
            "AXGroup", frame: CGRect(x: 0, y: 0, width: 250, height: 48),
            children: [
                words("The kingfisher sits by the ", y: 0, width: 230), words("water", y: 24),
            ])
        #expect(!PageWriter.write(box([full])).html.contains("<br>"))
    }

    @Test func aBoxBesideTheOpeningWaitsUntilTheOpeningHasBeenRead() throws {
        var facts = box([words("Order", x: 420, y: 0), words("Coraciiformes", x: 420, y: 300)])
        facts.frame = CGRect(x: 420, y: 0, width: 200, height: 400)
        let first = box([words(sentence, y: 0, width: 400)])
        let second = box([words("It nests. " + sentence, y: 60, width: 400)])
        let heading = Piece("AXHeading", level: 2, children: [words("Taxonomy", y: 120)])
        var page = box([facts, first, second, heading])
        page.frame = CGRect(x: 0, y: 0, width: 640, height: 900)
        let html = PageWriter.write(box([page])).html
        let at = try ["The kingfisher sits", "It nests", "Coraciiformes", "Taxonomy"].map {
            try #require(html.range(of: $0)).lowerBound
        }
        #expect(at == at.sorted())
    }

    @Test func aBoxAboveTheOpeningStaysAboveIt() throws {
        var note = box([words("For other uses, see below.", y: 0)])
        note.frame = CGRect(x: 0, y: 0, width: 300, height: 100)
        let html = PageWriter.write(box([note, box([words(sentence, y: 120, width: 400)])])).html
        let at = try ["For other uses", "The kingfisher"].map {
            try #require(html.range(of: $0)).lowerBound
        }
        #expect(at == at.sorted())
    }

    @Test func aWordSplitByAStyleIsNotGivenASpace() {
        let bold = box([words("un", x: 0, width: 10)], subrole: "AXStrongStyleGroup")
        let page = PageWriter.write(box([box([bold, words("happy", x: 10)])]))
        #expect(page.html.contains("<strong>un</strong>happy"))
    }

    @Test func aWordInABoxOfItsOwnStaysInItsLine() {
        func italic(_ text: String, x: Double, height: Double = 20) -> Piece {
            var word = words(text, x: x, width: 80)
            word.frame.size.height = height
            return Piece("AXGroup", frame: word.frame, domID: "mw8w", children: [word])
        }
        var before = words("Eggs of ", x: 0, width: 50)
        var after = words(", in a museum", x: 130, width: 90)
        let caption = box([before, italic("Alcedo atthis", x: 50), after])
        #expect(PageWriter.write(box([caption])).html == "\n<p>Eggs of Alcedo atthis, in a museum</p>")
        // Further down than anybody has scrolled, nothing has a height yet.
        before.frame.size.height = 0
        after.frame.size.height = 0
        let unseen = box([before, italic("Alcedo atthis", x: 50, height: 0), after])
        #expect(PageWriter.write(box([unseen])).html == "\n<p>Eggs of Alcedo atthis, in a museum</p>")
        let opening = box([italic("Alcedo atthis", x: 0), words(" is a bird.", x: 80)])
        #expect(PageWriter.write(box([opening])).html == "\n<p>Alcedo atthis is a bird.</p>")
    }

    @Test func aNameThatBeganANewLineStaysInItsParagraph() {
        let name = Piece(
            "AXGroup", frame: CGRect(x: 0, y: 24, width: 90, height: 20), domID: "mwDQ",
            children: [words("Eurasian kingfisher", y: 24, width: 90)])
        let line = box([words("It is also called the ", width: 380), name])
        #expect(
            PageWriter.write(box([line])).html
                == "\n<p>It is also called the Eurasian kingfisher</p>")
    }

    @Test func aLineCutShortByAPictureBesideItWasNotEndedOnPurpose() {
        let picture = Piece(
            "AXImage", label: "/500px-Alcedo.jpg?width=500", address: "https://example.org/a.jpg",
            frame: CGRect(x: 250, y: 0, width: 150, height: 200))
        let text = Piece(
            "AXGroup", frame: CGRect(x: 0, y: 0, width: 400, height: 48),
            children: [
                words("It is resident in most of it, but ", width: 235),
                words("migrates", y: 24, width: 50),
            ])
        let html = PageWriter.write(box([box([picture, text])])).html
        #expect(!html.contains("<br>"))
        #expect(html.contains("alt=\"\""))
    }

    @Test func aFormulaIsWrittenInItsOwnMarkup() {
        func part(_ kind: String, _ children: [Piece], x: Double = 0, y: Double = 0) -> Piece {
            Piece(
                "AXGroup", subrole: "AXMath\(kind)", frame: CGRect(x: x, y: y, width: 9, height: 9),
                children: children)
        }
        func letter(_ kind: String, _ value: String, x: Double = 0, y: Double = 0) -> Piece {
            part(kind, [words(value, x: x, y: y, width: 9)], x: x, y: y)
        }
        let power = part(
            "SubscriptSuperscript",
            [letter("Identifier", "e", y: 10), letter("Number", "2", x: 9, y: 0)])
        let half = part("Fraction", [letter("Number", "1", y: 0), letter("Number", "2", y: 20)])
        let limit = part(
            "UnderOver", [letter("Operator", "lim", y: 0), letter("Identifier", "n", y: 14)])
        var formula = Piece(
            "AXGroup", subrole: "AXDocumentMath", frame: CGRect(x: 100, y: 0, width: 60, height: 20),
            children: [power, half, limit])
        let shown =
            "<msup><mi>e</mi><mn>2</mn></msup><mfrac><mn>1</mn><mn>2</mn></mfrac>"
            + "<munder><mo>lim</mo><mi>n</mi></munder></math>"
        let line = box([words("so ", width: 100), formula, words(" holds.", x: 160)])
        #expect(PageWriter.write(box([line])).html == "\n<p>so <math>\(shown) holds.</p>")
        formula.frame = CGRect(x: 0, y: 40, width: 400, height: 20)
        #expect(PageWriter.write(box([formula])).html == "\n<math display=\"block\">\(shown)")
    }

    @Test func linesBesideAPictureWithATableUnderItAreNotCutShort() {
        func run(_ value: String, _ x: Double, _ y: Double, _ width: Double) -> Piece {
            words(value, x: x, y: y, width: width)
        }
        let caption = Piece(
            "AXGroup", frame: CGRect(x: 500, y: 0, width: 260, height: 200),
            children: [run("The waveform of a chord.", 500, 180, 200)])
        let table = Piece(
            "AXGroup", frame: CGRect(x: 450, y: 220, width: 310, height: 200),
            children: [run("Transforms", 460, 230, 90)])
        let first = Piece(
            "AXGroup", frame: CGRect(x: 0, y: 0, width: 760, height: 210),
            children: [
                run("In mathematics, the transform is an integral transform ", 0, 10, 460),
                run("that takes a function as input and outputs another function,", 0, 36, 470),
                run("and it says how much of every frequency there is in the first.", 0, 62, 480),
            ])
        let second = Piece(
            "AXGroup", frame: CGRect(x: 0, y: 212, width: 760, height: 200),
            children: [
                run("The critical case for this is the normal distribution ", 0, 240, 410),
                run("(e.g., diffusion), and the transform of one is another one,", 0, 266, 430),
                run("which is the only function of its kind that this is true of.", 0, 292, 430),
            ])
        var section = box([caption, table, first, second])
        section.frame = CGRect(x: 0, y: 0, width: 760, height: 412)
        let page = PageWriter.write(section)
        #expect(!page.html.contains("<br>"))
    }

    @Test func aFullLineSetInFromBothEdgesIsNotTakenForACentredOne() {
        func paragraph(second x: Double) -> Piece {
            Piece(
                "AXGroup", frame: CGRect(x: 0, y: 0, width: 700, height: 50),
                children: [
                    words("specified by that section, for purposes", x: 70, width: 560),
                    words("such as criticism, comment and news", x: x, y: 24, width: 340),
                ])
        }
        #expect(!PageWriter.write(box([paragraph(second: 70)])).html.contains("<br>"))
        // The next line of a centred verse starts somewhere else.
        #expect(PageWriter.write(box([paragraph(second: 180)])).html.contains("<br>"))
    }

    @Test func aLineEndsAtTheTableStandingInItsParagraph() {
        func page(with table: [Piece]) -> Piece {
            box(table + [
                Piece(
                    "AXGroup", frame: CGRect(x: 0, y: 0, width: 760, height: 180),
                    children: [
                        words("The house was the residence of the ", x: 0, y: 30, width: 340),
                        words("mamanatowick, the leader of them all.", x: 0, y: 56, width: 330),
                    ])
            ])
        }
        let table = Piece("AXTable", frame: CGRect(x: 460, y: 0, width: 300, height: 400))
        #expect(!PageWriter.write(page(with: [table])).html.contains("<br>"))
        #expect(PageWriter.write(page(with: [])).html.contains("<br>"))
    }

    @Test func aLineOfSeveralRunsIsMeasuredFromItsFirstToItsLast() {
        let line = Piece(
            "AXGroup", frame: CGRect(x: 0, y: 0, width: 400, height: 48),
            children: [
                words("In mathematics, the transform is an ", width: 290),
                Piece("AXLink", address: "https://example.org/i", children: [
                    words("integral", x: 290, width: 70)
                ]),
                words("operation that takes a function.", y: 24, width: 250),
            ])
        #expect(!PageWriter.write(box([line])).html.contains("<br>"))
    }

    @Test func aLinkToEditThePartUnderAHeadingIsNotPartOfThePage() {
        let heading = Piece(
            "AXHeading", level: 2, frame: CGRect(x: 0, y: 0, width: 120, height: 24),
            children: [words("Definition", width: 120)])
        func beside(_ text: String) -> Piece {
            Piece(
                "AXLink", address: "https://example.org/e",
                frame: CGRect(x: 130, y: 4, width: 30, height: 16),
                children: [words(text, x: 130, y: 4, width: 30)])
        }
        let html = PageWriter.write(box([box([heading, beside("edit")])])).html
        #expect(html == "\n<h2>Definition</h2>")
        let story = PageWriter.write(box([box([heading, beside("by the harbour master")])])).html
        #expect(story.contains("harbour master"))
    }

    @Test func severalLinesOfADerivationAreNotSqueezedIntoTheSentence() {
        func table(width: Double) -> Piece {
            let cell = Piece("AXGroup", subrole: "AXMathTableCell", children: [words("x")])
            let row = Piece("AXGroup", subrole: "AXMathTableRow", children: [cell])
            return Piece(
                "AXGroup", subrole: "AXDocumentMath",
                frame: CGRect(x: 100, y: 0, width: width, height: 20),
                children: [Piece("AXGroup", subrole: "AXMathTable", children: [row, row])])
        }
        let small = PageWriter.write(box([box([words("so "), table(width: 40)])])).html
        #expect(small.contains("so <math>"))
        let long = PageWriter.write(box([box([words("so "), table(width: 300)])])).html
        #expect(long.contains("</p>\n<math display=\"block\">"))
    }

    @Test func aBoxUnderSomeWordsIsAParagraphOfItsOwn() {
        let under = Piece(
            "AXGroup", frame: CGRect(x: 0, y: 24, width: 400, height: 20),
            children: [words("Second", y: 24)])
        let html = PageWriter.write(box([box([words("First", y: 0), under])])).html
        #expect(html == "\n<p>First</p>\n<p>Second</p>")
    }

    @Test func aMarkOnAWordStaysOnIt() {
        var number = words("[8]", x: 103, y: -4, width: 12)
        number.frame.size.height = 11
        let raised = box([number], subrole: "AXSuperscriptStyleGroup")
        let html = PageWriter.write(box([box([words("a chamber."), raised])])).html
        #expect(html == "\n<p>a chamber.<sup>[8]</sup></p>")
        let needed = box([words("[citation needed\u{200A}"), words("]", x: 104, width: 4)])
        #expect(PageWriter.write(box([needed])).html == "\n<p>[citation needed]</p>")
    }

    @Test func aMenuKeepsTheNameThatSaysItIsOne() {
        let menu = Piece(
            "AXGroup", subrole: "AXLandmarkNavigation", domID: "site-menu",
            children: [words("Home")])
        #expect(PageWriter.write(box([menu])).html.contains("<nav id=\"site-menu\">"))
    }

    @Test func aNumberedListIsWrittenAsOneWithoutItsNumbers() {
        let item = box([Piece("AXListMarker", value: "1. "), words("Milk")])
        let page = PageWriter.write(box([box([item], "AXList")]))
        #expect(page.html.contains("<ol>\n<li>Milk</li></ol>"))
    }

    @Test func aPictureNotYetScrolledToIsWrittenWithoutASize() {
        let far = Piece("AXImage", label: "Map", address: "https://example.org/map.png")
        let html = PageWriter.write(box([far])).html
        #expect(html.contains("src=\"https://example.org/map.png\""))
        #expect(!html.contains("width"))
    }

    @Test func onlyRunningParagraphsCountAsProse() {
        let labels = (0..<40).map { box([words("Label \($0)", y: Double($0) * 30)]) }
        let page = PageWriter.write(box(labels + [box([words(sentence)])]))
        #expect(page.prose == sentence.count)
        #expect(page.paragraphs == [sentence])
    }

    @Test func anEditableBoxWithPartsIsReadByItsParts() {
        let note = Piece(
            "AXTextArea", value: "Title Body",
            children: [
                Piece("AXHeading", level: 1, children: [words("Title")]), box([words("Body")]),
            ])
        let html = PageWriter.write(box([note])).html
        #expect(html.contains("<h1>Title</h1>"))
        #expect(html.contains("<p>Body</p>"))
    }
}

struct JudgeTests {
    private func page(
        stretch: Int, lead: Int = 0, letters: Int, controls: Int = 0, film: Double = 0
    ) -> Written {
        var page = Written()
        page.stretch = stretch
        page.lead = lead
        page.letters = letters
        page.controls = controls
        page.film = film
        return page
    }

    @Test func anArticleIsReadAndAMailboxIsNot() {
        #expect(Judge.read(page(stretch: 6000, letters: 9000)) == .yes)
        #expect(Judge.read(page(stretch: 90, letters: 7000, controls: 60)) == .no)
    }

    @Test func aShopWithALongFootnoteIsNotTakenForAStory() {
        #expect(Judge.read(page(stretch: 2000, lead: 6000, letters: 10_000)) == .unsure)
    }

    @Test func aPageBehindAFilmIsBeingWatched() {
        #expect(Judge.read(page(stretch: 6000, letters: 9000, film: 0.6)) == .no)
    }

    @Test func aFrontPageIsReadOnlyWhenItsSentencesAreInView() {
        let page = page(stretch: 3000, letters: 5000)
        var slogan = Glance()
        slogan.pictures = 0.3
        #expect(Judge.read(page, shows: slogan, isFront: true) == .unsure)
        #expect(Judge.read(page, shows: slogan) == .yes)
        var journal = Glance()
        journal.prose = 0.25
        #expect(Judge.read(page, shows: journal, isFront: true) == .yes)
        #expect(Judge.isFront("https://example.org/"))
        #expect(!Judge.isFront("https://example.org/notes/1"))
        #expect(!Judge.isFront(""))
    }

    @Test func aShortArticleThatFillsTheViewIsRead() {
        let page = page(stretch: 600, lead: 500, letters: 3000, controls: 15)
        var shows = Glance()
        shows.prose = 0.22
        shows.controls = 15
        #expect(Judge.read(page, shows: shows) == .yes)
        shows.prose = 0.08
        #expect(Judge.read(page, shows: shows) == .unsure)
        shows.controls = 4
        shows.paragraphs = 3
        #expect(Judge.read(page, shows: shows) == .yes)
        #expect(Judge.read(page, shows: shows, isFront: true) == .unsure)
    }

    @Test func aBrowsersPdfViewerIsKnownWhateverTheAddressSays() {
        let field = Piece("AXTextField", value: "3", domID: "pageSelector")
        let inside = Piece(
            "AXWebArea", address: "chrome-extension://mhjfbmdgcfjbbpaeojofohoefgiehjai/index.html",
            children: [Piece("AXGroup", children: [field])])
        let page = Piece(
            "AXWebArea", address: "https://example.org/pdf/1706",
            children: [Piece("AXGroup", children: [inside])])
        #expect(Viewer(in: page)?.page == 2)
        #expect(Viewer(in: box([words(sentence)])) == nil)
        let firefox = Piece(
            "AXWebArea",
            children: [
                Piece(
                    "AXGroup", domID: "outerContainer",
                    children: [
                        Piece("AXTextField", value: "1", domID: "pageNumber"),
                        Piece("AXGroup", domID: "viewerContainer"),
                    ])
            ])
        #expect(Viewer(in: firefox)?.page == 0)
    }

    @Test func aPageWhoseMenuLitUpSaysWhatItDid() {
        var before = Written()
        before.html = "<ul class=\"menu\"><li id=\"a\">Top</li></ul><p>Words.</p>"
        var after = before
        after.html = "<ul class=\"menu open\"><li id=\"a\" class=\"lit\">Top</li></ul><p>Words.</p>"
        #expect(after.says(whatIsIn: before))
        after.html = before.html.replacingOccurrences(of: "Words", with: "More words")
        #expect(!after.says(whatIsIn: before))
    }

    @Test func aPageSeenFromItsTopIsOpenedAtItsTitle() {
        let long = String(repeating: "word ", count: 80)
        #expect(Eyes.isOpening(0, of: [long, long]))
        #expect(Eyes.isOpening(1, of: ["A note about who may copy this.", long]))
        #expect(!Eyes.isOpening(1, of: [long, long]))
    }

    @Test func whatACrashLeftBehindIsTakenAwayAndARunningOneIsLeftAlone() {
        #expect(Leftovers.kept(of: ["dead", "running", "notes"]) == ["notes", "running"])
    }

    @Test func aFewWordsSetCloseUnderAPictureAreItsCaption() {
        let picture = Piece(
            "AXImage", address: "https://example.org/a.jpg",
            frame: CGRect(x: 0, y: 0, width: 220, height: 160))
        let link = Piece("AXLink", frame: picture.frame, children: [picture])
        func box(_ caption: String, y: CGFloat) -> Piece {
            let frame = CGRect(x: 4, y: y, width: 212, height: 18)
            let words = Piece("AXStaticText", value: caption, frame: frame)
            return Piece(
                "AXGroup", frame: CGRect(x: 0, y: 0, width: 220, height: y + 18),
                children: [link, Piece("AXGroup", frame: frame, children: [words])])
        }
        let near = PageWriter.write(Piece("AXWebArea", children: [box("Eggs of the bird", y: 164)]))
        #expect(near.html.contains("<figcaption>Eggs of the bird</figcaption></figure>"))
        let far = PageWriter.write(Piece("AXWebArea", children: [box("Eggs of the bird", y: 260)]))
        #expect(!far.html.contains("<figcaption>"))
        let credit = Piece(
            "AXStaticText", value: "A Photographer", frame: CGRect(x: 8, y: 140, width: 80, height: 14))
        var both = box("Eggs of the bird", y: 164)
        both.children.insert(Piece("AXGroup", frame: credit.frame, children: [credit]), at: 1)
        let credited = PageWriter.write(Piece("AXWebArea", children: [both]))
        #expect(credited.html.contains("<figcaption>Eggs of the bird. A Photographer</figcaption>"))
    }

    @Test func theSentencesInTheWindowAreNotedAndACountOfVotesIsLeftOut() {
        let page = Piece(
            "AXWebArea",
            children: [
                box([words("+2200", y: 10)]), box([words(sentence, y: 40, width: 500)]),
                box([words("Further down. " + sentence, y: 4000, width: 500)]),
            ])
        let written = PageWriter.write(page, view: CGRect(x: 0, y: 0, width: 800, height: 600))
        #expect(written.seen == [String(sentence.prefix(50))])
        #expect(!written.html.contains("2200"))
        #expect(written.html.contains("Further down."))
    }

    @Test func aTimetableOfLabelsIsNotTakenForSentencesInView() {
        let view = CGRect(x: 0, y: 0, width: 600, height: 400)
        let labels = (0..<30).map { words("Hall \($0)", y: Double($0) * 13) }
        var table = box(labels)
        table.frame = view
        #expect(Glance(Piece("AXWebArea", children: [table]), view: view).prose == 0)
        var story = box([words(sentence, y: 0, width: 600)])
        story.frame = CGRect(x: 0, y: 0, width: 600, height: 100)
        #expect(Glance(Piece("AXWebArea", children: [story]), view: view).prose == 0.25)
    }

    @Test func codeOfSeveralLinesKeepsItsLinesAndAWordOfItStaysInItsSentence() {
        func code(_ text: String) -> Piece {
            Piece("AXGroup", subrole: "AXCodeStyleGroup", children: [words(text)])
        }
        let listing = PageWriter.write(box([box([code("int main()\n{\n    return 0;\n}")])]))
        #expect(listing.html.contains("<pre>int main()\n{\n    return 0;\n}</pre>"))
        let word = PageWriter.write(box([words("Call "), code("main()"), words(" first.")]))
        #expect(word.html.contains("<code>main()</code>"))
    }

    @Test func codeBetweenParagraphsDoesNotEndTheStretchTheyMake() {
        let code = Piece(
            "AXGroup", subrole: "AXCodeStyleGroup",
            children: [words(String(repeating: "let a = 1\n", count: 60))])
        let text = { box([words(sentence)]) }
        let plain = PageWriter.write(box([text(), text(), text()]))
        let mixed = PageWriter.write(box([text(), box([code]), text(), box([code]), text()]))
        #expect(mixed.stretch == plain.stretch)
    }

    @Test func aHeadingThatLinksToItselfDoesNotEndWhatIsBeingRead() {
        func page(_ link: String) -> Written {
            let anchor = Piece("AXLink", address: link, children: [words("The next part of it")])
            let heading = Piece("AXHeading", level: 2, children: [anchor])
            let text = box([words(sentence)])
            return PageWriter.write(
                Piece(
                    "AXWebArea", address: "https://example.org/a",
                    children: [text, text, heading, text]))
        }
        let own = page("https://example.org/a#next")
        let other = page("https://example.org/b")
        #expect(own.linked == 0)
        #expect(own.stretch > other.stretch)
    }

    @Test func aNoticeLaidOverThePageIsNotWhatWasBeingRead() {
        var notice = box([words(sentence, y: 40, width: 500)])
        notice.subrole = "AXApplicationDialog"
        let view = CGRect(x: 0, y: 0, width: 800, height: 600)
        #expect(PageWriter.write(Piece("AXWebArea", children: [notice]), view: view).seen.isEmpty)
    }

    @Test func anAdvertIsLeftOutAndAPageAboutOneIsNot() {
        let picture = Piece(
            "AXImage", label: "Advertisement", address: "https://s0.2mdn.net/1.jpg",
            frame: CGRect(x: 0, y: 0, width: 728, height: 90))
        let slot = Piece("AXGroup", domID: "google_ads_iframe_/2/lb_0", children: [picture])
        let story = Piece("AXGroup", domClass: "story", children: [words(sentence, y: 100)])
        let page = Piece("AXWebArea", children: [Piece("AXGroup", children: [slot, story])])
        let kept = Adverts.removed(from: page)
        #expect(!PageWriter.write(page).html.contains("2mdn"))
        #expect(PageWriter.write(page).html.contains(String(sentence.prefix(30))))
        #expect(kept.children[0].children.count == 1)
        let long = words(String(repeating: sentence, count: 30))
        #expect(!Adverts.isOne(Piece("AXGroup", domClass: "ads", children: [long])))
    }

    @Test func theNamesOfBoxesToTypeInAreNotPartOfThePage() {
        let field = Piece("AXTextField")
        let form = box([box([words("Search by citation:")]), box([words("Title"), field]), box([words("Section"), field])])
        let page = PageWriter.write(box([form, box([words(sentence)])]))
        #expect(!page.html.contains("citation") && !page.html.contains("Section"))
        #expect(page.controls == 2)
        let asked = box([box([words(sentence)]), field])
        #expect(PageWriter.write(asked).html.contains(String(sentence.prefix(30))))
    }

    @Test func anAccentWrittenApartIsJoinedToItsLetter() {
        #expect(Array("Sen\u{303}or".joined.utf8) == Array("Se\u{F1}or".utf8))
        #expect("Harbour \u{2014} 12".joined == "Harbour \u{2014} 12")
    }

    @Test func aBannerThatAsksForADonationIsNotWhatWasBeingRead() {
        let ask = "Dear readers: if you can, please help. Donor support is very important to us."
        let banner = Piece("AXGroup", domID: "site-fundraiser", domClass: "banner", children: [words(ask)])
        let cookies = Piece("AXGroup", domClass: "cc-window cc-banner", children: [words("This site uses cookies.")])
        let part = Piece("AXGroup", domID: "donation-of-1910", children: [words(sentence, y: 100)])
        let flag = Piece("AXGroup", domClass: "banner", children: [words("The flag was flown.", y: 200)])
        let html = PageWriter.write(Piece("AXWebArea", children: [cookies, banner, part, flag])).html
        #expect(!html.contains("Dear readers") && !html.contains("cookies"))
        #expect(html.contains("The flag was flown") && html.contains(String(sentence.prefix(30))))
    }

    @Test func aClickOnThePagesWordsIsToldFromOneOnAButton() {
        let story = box([words(sentence, y: 100, width: 400)])
        let button = Piece(
            "AXButton", frame: CGRect(x: 0, y: 200, width: 100, height: 20),
            children: [words("Something to press and nothing to read", y: 200)])
        let page = box([story, button, linked("A headline that leads somewhere else")])
        #expect(Glance.isText(at: CGPoint(x: 50, y: 110), in: page))
        #expect(!Glance.isText(at: CGPoint(x: 50, y: 210), in: page))
        #expect(!Glance.isText(at: CGPoint(x: 50, y: 10), in: page))
    }

    private func linked(_ text: String) -> Piece {
        Piece("AXLink", address: "https://example.org/a", children: [words(text)])
    }

    @Test func aSentenceUnderEachOfThirtyHeadlinesIsNoStretch() {
        let card = [Piece("AXHeading", level: 2, children: [linked("Harbour")]), box([words(sentence)])]
        let front = PageWriter.write(box((0..<30).flatMap { _ in card }))
        #expect(front.prose > 2000)
        #expect(front.stretch < 100)
        let told = [Piece("AXHeading", level: 2, children: [words("Harbour")]), box([words(sentence)])]
        #expect(PageWriter.write(box((0..<30).flatMap { _ in told })).stretch > 1500)
    }

    @Test func aNumberThatIsOnlyDrawnIsReadWithTheWordsRoundIt() {
        func row(_ name: String, y: Double = 100, height: Double = 20) -> [Piece] {
            Piece.spoken([
                Piece("AXStaticText", value: "Ran ", frame: CGRect(x: 0, y: 100, width: 30, height: height)),
                Piece("AXGroup", subrole: "AXEmptyGroup", title: name, label: name, frame: CGRect(x: 30, y: y, width: 9, height: height)),
                Piece("AXStaticText", value: " commands", frame: CGRect(x: 39, y: 100, width: 80, height: height)),
            ])
        }
        #expect(PageWriter.write(box(row("5"))).html == "\n<p>Ran 5 commands</p>")
        // The same before anybody has scrolled to it, and after it has
        // scrolled out of a list.
        #expect(PageWriter.write(box(row("5", height: 0))).html == "\n<p>Ran 5 commands</p>")
        #expect(PageWriter.write(box(row("5", height: 1))).html == "\n<p>Ran 5 commands</p>")
        // What describes a thing is not a word of the line, nor is a box that
        // stands on another line.
        #expect(!PageWriter.write(box(row("Drag to resize"))).html.contains("Drag"))
        #expect(!PageWriter.write(box(row("5", y: 300))).html.contains("5"))
    }

    @Test func versesAreReadThoughNoLineOfThemIsLong() {
        let line = box([words("Two roads diverged in a yellow wood,")])
        let poem = PageWriter.write(box(Array(repeating: line, count: 20)))
        #expect(Judge.read(poem) == .yes)
        let menu = box([linked("Two roads diverged in a yellow wood,")])
        #expect(PageWriter.write(box(Array(repeating: menu, count: 20))).stretch == 0)
    }

    /// A poem as some sites set it, with a box to every line and an empty one
    /// between the verses. `apart` is the space between the boxes.
    private func poem(_ verses: Int, sight: Bool = true, apart: Double = 0, gaps: Bool = true) -> Piece {
        var y = 0.0
        var lines: [Piece] = []
        for _ in 0..<verses {
            if gaps, !lines.isEmpty {
                lines.append(Piece("AXGroup", subrole: "AXEmptyGroup", frame: CGRect(x: 0, y: y, width: 600, height: sight ? 32 : 0)))
                if sight { y += 32 }
            }
            for line in ["Two roads diverged in a yellow wood,", "And sorry I could not travel both", "And be one traveler, long I stood"] {
                let height = sight ? 24.0 : 0
                lines.append(
                    Piece("AXGroup", frame: CGRect(x: 0, y: y, width: 600, height: height), children: [
                        Piece("AXStaticText", value: line, frame: CGRect(x: 0, y: y, width: 300, height: height))
                    ]))
                if sight { y += 24 + apart }
            }
        }
        return box(lines)
    }

    @Test func aPoemIsSetInVersesAndNotAParagraphToALine() {
        let shown = PageWriter.write(poem(4))
        #expect(shown.html.components(separatedBy: "<p>").count - 1 == 4)
        #expect(
            shown.html.hasPrefix(
                "\n<p>Two roads diverged in a yellow wood,<br>And sorry I could not travel both<br>"))
        #expect(shown.verses == 12)
        // It is written the same whether or not it has been scrolled to.
        #expect(PageWriter.write(poem(4, sight: false)).html == shown.html)
    }

    @Test func shortParagraphsWithSpaceBetweenThemStayParagraphs() {
        let spaced = PageWriter.write(poem(4, apart: 16, gaps: false))
        #expect(!spaced.html.contains("<br>"))
        #expect(PageWriter.write(poem(4, sight: false, gaps: false)).html == spaced.html)
        let linked = box(poem(4).children.map { line in
            var line = line
            line.children = line.children.map { Piece("AXLink", address: "https://example.org/a", children: [$0]) }
            return line
        })
        #expect(!PageWriter.write(linked).html.contains("<br>"))
    }

    @Test func aPoemIsReadWithAMenuAboveItAndNotUnderAWallOfLinks() {
        let menu = Piece("AXList", children: (0..<30).map { _ in box([self.linked("Poems and their poets")]) })
        #expect(Judge.read(PageWriter.write(box([menu, poem(5)]))) == .yes)
        let shelves = Piece("AXList", children: (0..<120).map { _ in box([self.linked("Poems and their poets")]) })
        #expect(Judge.read(PageWriter.write(box([shelves, poem(3)]))) != .yes)
    }

    @Test func theQuestionAboutCookiesIsNotPartOfThePage() {
        let button = Piece("AXButton", title: "Accept all")
        let notice = box([box([words("We use cookies to improve this site. " + sentence)]), button])
        let story = box([words(sentence)])
        let page = PageWriter.write(box([box([notice, story])]))
        #expect(!page.html.contains("cookies"))
        #expect(page.html.contains("kingfisher"))
        // A recipe has cookies in it too, and a button to print it.
        let recipe = box([box([words("Bake the cookies. " + sentence)]), Piece("AXButton", title: "Print")])
        #expect(PageWriter.write(box([recipe])).html.contains("Bake the cookies"))
    }
}

struct PolicyTests {
    private func window(_ id: UInt32, share: Double) -> Standing {
        Standing(id: id, pid: 1, app: "App", title: "", frame: .zero, share: share)
    }

    @Test func aWindowWithTheScreenToItselfIsReadWithoutAClick() {
        let windows = [window(1, share: 0.95), window(2, share: 0.05)]
        #expect(Policy.target(windows, chosen: nil) { _ in .yes } == .window(1))
    }

    @Test func aWindowThatIsNotToBeShownIsNeitherThereNorSeenThrough() {
        var scene = Scene()
        let front = CGRect(x: 0, y: 0, width: 400, height: 300)
        let back = CGRect(x: 100, y: 100, width: 800, height: 600)
        scene.order = [
            Scene.Mark(frame: front, pid: 1, id: 7), Scene.Mark(frame: back, pid: 2, id: 8),
        ]
        scene.windows = [
            Standing(id: 7, pid: 1, app: "", title: "", frame: front, share: 0.2),
            Standing(id: 8, pid: 2, app: "", title: "", frame: back, share: 0.5),
        ]
        let left = scene.without([7])
        #expect(left.windows.map(\.id) == [8])
        #expect(left.window(at: CGPoint(x: 150, y: 150)) == nil)
        #expect(left.window(at: CGPoint(x: 700, y: 500)) == 8)
    }

    @Test func aSmallWindowOverAnotherOfItsProgramIsPartOfThatOne() {
        var scene = Scene()
        scene.screen = CGRect(x: 0, y: 0, width: 1500, height: 1000)
        let page = CGRect(x: 0, y: 0, width: 1200, height: 900)
        let offer = CGRect(x: 850, y: 90, width: 298, height: 126)
        scene.order = [
            .init(frame: offer, pid: 1, id: 8), .init(frame: page, pid: 1, id: 7),
            .init(frame: page, pid: 2, id: 6),
        ]
        scene.windows = [
            Standing(id: 8, pid: 1, app: "", title: "", frame: offer, share: 0),
            Standing(id: 7, pid: 1, app: "", title: "", frame: page, share: 0),
            Standing(id: 6, pid: 2, app: "", title: "", frame: page, share: 0),
        ]
        scene.joinPalettes()
        #expect(scene.windows.map(\.id) == [7, 6])
        #expect(scene.window(at: CGPoint(x: 900, y: 100)) == 7)
    }

    @Test func aPrivateWindowIsKnownByWhatEachBrowserCallsIt() {
        for title in [
            "Kingfisher - Google Chrome (Incognito)", "Kingfisher - Brave (Private)",
            "Kingfisher - Microsoft Edge - InPrivate", "Kingfisher \u{2014} Private Browsing",
        ] { #expect(Private.is(title: title, identifier: "")) }
        #expect(Private.is(title: "Kingfisher", identifier: "BrowserWindow?IsSecure=true&UUID=1"))
        #expect(!Private.is(title: "Kingfisher", identifier: "BrowserWindow?IsSecure=false&UUID=1"))
        #expect(!Private.is(title: "How incognito works - Google Chrome", identifier: ""))
        #expect(!Private.is(title: "Private gardens of London - Google Chrome", identifier: ""))
    }

    @Test func thePageInViewIsReadFromTheNameOfTheWindow() {
        #expect(Engine.pageInView("paper.pdf \u{2013} Page 3 of 15") == 2)
        #expect(Engine.pageInView("paper.pdf (page 12 of 15)") == 11)
        #expect(Engine.pageInView("Seite 4 von 9") == 3)
        #expect(Engine.pageInView("budget 2026.pdf") == nil)
        #expect(Engine.pageInView("minutes 12-11.pdf") == nil)
    }

    @Test func severalThingsOnTheScreenAreTheDesktopUntilOneIsChosen() {
        let windows = [window(1, share: 0.5), window(2, share: 0.5)]
        #expect(Policy.target(windows, chosen: nil) { _ in .yes } == .desktop)
        #expect(Policy.target(windows, chosen: 1) { _ in .yes } == .window(1))
    }

    @Test func whatCouldBeEitherStaysTheDesktop() {
        #expect(Policy.target([window(1, share: 0.95)], chosen: 1) { _ in .unsure } == .desktop)
    }

    @Test func choosingSomethingThatIsNotReadingGoesBackToTheDesktop() {
        let windows = [window(1, share: 0.5), window(2, share: 0.5)]
        #expect(Policy.target(windows, chosen: 1) { _ in .no } == .desktop)
    }

    @Test func aWindowPickedOnTheReaderIsShownWhereverItStands() {
        let windows = [window(1, share: 0.5), window(2, share: 0.5)]
        let target = Policy.target(windows, chosen: 1, picked: 2) { _ in .no }
        #expect(target == .window(2))
        #expect(Policy.target(windows, chosen: nil, picked: 9) { _ in .yes } == .desktop)
    }

    @Test func anEmptyScreenChangesNothing() {
        #expect(Policy.target([], chosen: nil) { _ in .yes } == .nothing)
    }

    @Test func aWindowIsWorthOnlyWhatShowsOfIt() {
        let screen = CGRect(x: 0, y: 0, width: 1000, height: 1000)
        let left = CGRect(x: 0, y: 0, width: 500, height: 1000)
        let shares = Occlusion.shares([left, screen], in: screen)
        #expect(shares == [0.5, 0.5])
    }
}

struct StyledTests {
    @Test func aDocumentsPicturesAreWhereTheyAreInTheTextOrNowhere() {
        let runs = [
            StyledRun("The house as it was in the spring.\n\u{FFFC}\nAnd in the autumn \u{FFFC} of that year.\n")
        ]
        let page = Styled.page(runs, pictures: ["a.png", "b.png"])
        #expect(page.html.contains("spring.</p>\n<figure><img src=\"a.png\" alt=\"\"></figure>\n<p>And"))
        #expect(page.html.contains("autumn <img src=\"b.png\" alt=\"\"> of that year."))
        #expect(page.pictures == 2)
        let unsaved = Styled.page(runs, pictures: ["a.png"])
        #expect(unsaved.pictures == 0)
        #expect(!unsaved.html.contains("img") && !unsaved.html.contains("\u{FFFC}"))
    }

    @Test func picturesAreTakenOutOfASavedDocumentInTheirOrder() {
        let album = Album.names()
        #expect(album.read == ["picture-0.png", "picture-1.png"])
        #expect(album.kept == 2)
    }

    @Test func aLineInLargerTypeIsAHeading() {
        let page = Styled.page([
            StyledRun("Minutes\n", size: 24, bold: true),
            StyledRun("Present: everybody who was asked to come to the meeting.\n"),
        ])
        #expect(page.html.contains("<h1>Minutes</h1>"))
        #expect(page.html.contains("<p>Present: everybody"))
    }

    @Test func aBoldWordInALineIsNotAHeading() {
        let page = Styled.page([
            StyledRun("Note: ", bold: true), StyledRun("bring a coat and something to eat."),
        ])
        #expect(page.html.contains("<p><strong>Note: </strong>bring a coat"))
    }

    @Test func bulletsWithTabsAreAList() {
        let page = Styled.page([StyledRun("\t•\tMilk\n\t•\tEggs\n"), StyledRun("Then home.")])
        #expect(page.html.contains("<ul><li>Milk</li><li>Eggs</li></ul>"))
        #expect(page.html.contains("<p>Then home.</p>"))
    }
}
