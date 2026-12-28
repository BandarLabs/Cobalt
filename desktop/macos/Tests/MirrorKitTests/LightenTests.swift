import CoreGraphics
import Testing

@testable import MirrorKit

struct LightenTests {
    /// A window of one grey on a white desktop, with lines of words on it.
    private func window(_ paper: UInt8, _ ink: UInt8) -> Lighten.Greys {
        var picture = Lighten.Greys(
            bytes: [UInt8](repeating: 255, count: 400 * 300), width: 400, height: 300)
        for y in 20..<280 {
            for x in 20..<380 {
                let isInk = y % 15 < 5 && x % 4 < 2 && x > 40 && x < 180
                picture.bytes[y * 400 + x] = isInk ? ink : paper
            }
        }
        return picture
    }

    private let frame = CGRect(x: 20, y: 20, width: 360, height: 260)

    /// Something with every grey in it, as a photograph has.
    private func put(photograph box: Lighten.Box, in picture: inout Lighten.Greys) {
        for y in box.top..<box.bottom {
            for x in box.left..<box.right {
                picture.bytes[y * picture.width + x] = UInt8((x * 37 + y * 91 + x * y) % 251)
            }
        }
    }

    @Test func aDarkWindowBecomesDarkWordsOnPaper() {
        var picture = window(20, 230)
        Lighten.windows(of: &picture, [frame])
        #expect(picture.bytes[100 * 400 + 300] == 255)
        #expect(picture.bytes[105 * 400 + 100] < 40)
    }

    @Test func aLightWindowIsLeftAsItIs() {
        var picture = window(245, 20)
        let before = picture.bytes
        Lighten.windows(of: &picture, [frame])
        #expect(picture.bytes == before)
    }

    @Test func aPhotographInADarkWindowIsNotTurnedOver() {
        var picture = window(20, 230)
        let box = Lighten.Box(left: 203, top: 61, right: 330, bottom: 171)
        put(photograph: box, in: &picture)
        let before = picture.bytes
        Lighten.windows(of: &picture, [frame])
        var changed = 0
        for y in box.top..<box.bottom {
            for x in box.left..<box.right where picture.bytes[y * 400 + x] != before[y * 400 + x] {
                changed += 1
            }
        }
        #expect(changed == 0)
        #expect(picture.bytes[(box.top - 3) * 400 + 260] == 255, "and the dark round it is")
        #expect(picture.bytes[100 * 400 + box.right + 2] == 255)
    }

    @Test func aPaleSkyIsPartOfThePhotographUnderIt() {
        var picture = window(20, 230)
        let box = Lighten.Box(left: 210, top: 60, right: 330, bottom: 180)
        put(photograph: box, in: &picture)
        for y in 60..<85 {
            for x in 210..<330 { picture.bytes[y * 400 + x] = UInt8(190 + (y * 3 + x * 5) % 40) }
        }
        let before = picture.bytes
        Lighten.windows(of: &picture, [frame])
        var changed = 0
        for y in 60..<180 {
            for x in 210..<330 where picture.bytes[y * 400 + x] != before[y * 400 + x] {
                changed += 1
            }
        }
        #expect(changed == 0)
    }

    @Test func aLargeHeadingIsTurnedOverWithTheRest() {
        var picture = window(20, 230)
        for y in 40..<90 {
            for x in 60..<340 where x % 28 < 9 || (y > 60 && y < 68) { picture.bytes[y * 400 + x] = 240 }
        }
        Lighten.windows(of: &picture, [frame])
        #expect(picture.bytes[50 * 400 + 84 + 2] < 40)
        #expect(picture.bytes[50 * 400 + 84 + 20] == 255)
    }

    @Test func somethingLightInADarkWindowStaysLight() {
        var picture = window(20, 230)
        for y in 60..<160 {
            for x in 210..<330 { picture.bytes[y * 400 + x] = 250 }
        }
        Lighten.windows(of: &picture, [frame])
        #expect(picture.bytes[100 * 400 + 270] == 250)
    }

    @Test func aLightWindowOverADarkOneIsNotTurnedOverWithIt() {
        var picture = window(20, 230)
        for y in 100..<200 {
            for x in 60..<300 { picture.bytes[y * 400 + x] = 250 }
        }
        let front = CGRect(x: 60, y: 100, width: 240, height: 100)
        Lighten.windows(of: &picture, [front, frame])
        #expect(picture.bytes[150 * 400 + 180] == 250)
        #expect(picture.bytes[230 * 400 + 300] == 255)
    }

    @Test func theDesktopSeenPastARoundedCornerStaysWhite() {
        var picture = window(20, 230)
        for away in 0..<8 {
            for along in 0..<(8 - away) {
                picture.bytes[(20 + away) * 400 + 20 + along] = 255
                picture.bytes[(279 - away) * 400 + 379 - along] = 255
            }
        }
        Lighten.windows(of: &picture, [frame])
        #expect(picture.bytes[20 * 400 + 20] == 255)
        #expect(picture.bytes[279 * 400 + 379] == 255)
        #expect(picture.bytes[40 * 400 + 200] == 255)
    }

    @Test func aFrameAPointTooWideLeavesNoLineDownTheSide() {
        var picture = window(20, 230)
        Lighten.windows(of: &picture, [frame.insetBy(dx: -1, dy: -1)])
        #expect(picture.bytes[150 * 400 + 19] == 255)
        #expect(picture.bytes[150 * 400 + 380] == 255)
        #expect(picture.bytes[19 * 400 + 200] == 255)
        #expect(picture.bytes[280 * 400 + 200] == 255)
        #expect(picture.bytes[150 * 400 + 300] == 255, "and it is still turned over")
    }

    @Test func aWindowPartlyOffThePictureIsStillDrawn() {
        var picture = window(20, 230)
        Lighten.windows(of: &picture, [CGRect(x: -30, y: -10, width: 410, height: 500)])
        #expect(picture.bytes[100 * 400 + 300] == 255)
    }
}

struct FollowingTests {
    private func window(_ id: UInt32, _ title: String, app: String = "Browser") -> Standing {
        Standing(id: id, pid: 1, app: app, title: title, frame: .zero, share: 0.4)
    }

    private func opened(_ windows: [Standing]) -> UInt32? {
        let link = Awaited(names: [1: "The page", 2: "Another", 3: "A letter"], from: 1)
        return link.opened(in: windows) { $0.app == "Browser" }
    }

    @Test func aLinkIsReadInTheWindowThatTakesItsName() {
        #expect(opened([window(2, "Another"), window(1, "The page")]) == nil, "not yet")
        #expect(opened([window(2, "Another"), window(1, "The link")]) == 1)
        #expect(opened([window(4, "The link"), window(1, "The page")]) == 4, "a new window")
        #expect(opened([window(2, "The link"), window(1, "The page")]) == 2)
    }

    @Test func aWindowThatIsNoBrowserIsNotTakenForALinkThatOpened() {
        let letter = window(3, "A letter, being written", app: "Mail")
        #expect(opened([letter, window(1, "The page")]) == nil)
    }

    @Test func onlyAWebAddressIsHandedToABrowser() {
        #expect(Following.isOpenable("https://example.org/a?b=1#c") != nil)
        for address in ["file:///etc/hosts", "javascript:alert(1)", "tel:123", "https://", ""] {
            #expect(Following.isOpenable(address) == nil, "\(address)")
        }
    }
}
