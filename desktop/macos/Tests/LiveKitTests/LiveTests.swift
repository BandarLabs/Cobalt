import Testing
import AppKit
@testable import LiveKit

struct LiveTests {
    @Test func testRejectsBadSize() {
        for line in ["ok", "LIVE 100 4000", "LIVE 1000 90000", "LIVE 320 321 extra"] {
            #expect(Panel(line) == nil)
        }
    }

    @Test func testPanelFitsAndPads() throws {
        let panel = try #require(Panel("LIVE 1072 1360"))
        let context = try #require(CGContext(data: nil, width: 100, height: 40, bitsPerComponent: 8,
            bytesPerRow: 100, space: CGColorSpaceCreateDeviceGray(), bitmapInfo: 0))
        context.setFillColor(gray: 0, alpha: 1)
        context.fill(CGRect(x: 0, y: 0, width: 100, height: 40))
        let png = try panel.png(#require(context.makeImage()))
        let image = try #require(NSBitmapImageRep(data: png))
        #expect(image.pixelsWide == 1072)
        #expect(image.pixelsHigh == 1360)
        #expect(image.colorAt(x: 536, y: 5)?.whiteComponent == 1)
        #expect(image.colorAt(x: 536, y: 680)?.whiteComponent == 0)
    }
}
