// Draws the icon of Smalt.app.
//
//   swiftc Icon.swift -o icon && ./icon OUT.iconset
//
// Smalt is glass coloured with cobalt, ground to a pigment. The icon is a pane
// of it: the square lettering and the blue of the project's own mark, S for
// Smalt, with the light that falls through glass from the upper left. It is
// drawn on every build, so no picture is kept in the repository.

import CoreGraphics
import Foundation
import ImageIO

/// The letter on a grid of five squares by seven.
let letter = [
    ".###.",
    "#...#",
    "#....",
    ".###.",
    "....#",
    "#...#",
    ".###.",
]
let space = CGColorSpace(name: CGColorSpace.sRGB)!
func color(_ hex: Int, _ alpha: CGFloat = 1) -> CGColor {
    CGColor(colorSpace: space, components: [
        CGFloat(hex >> 16 & 255) / 255, CGFloat(hex >> 8 & 255) / 255, CGFloat(hex & 255) / 255, alpha,
    ])!
}

/// One picture of the icon, `side` pixels square. The plate has the size and
/// the corner of every icon on the Mac: 824 of 1024 across.
func picture(_ side: Int) -> CGImage {
    let c = CGContext(
        data: nil, width: side, height: side, bitsPerComponent: 8, bytesPerRow: 0, space: space,
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    c.translateBy(x: 0, y: CGFloat(side))
    c.scaleBy(x: 1, y: -1)
    let whole = CGFloat(side), scale = whole / 1024, isSmall = side < 128
    let inset = isSmall ? (whole * 100 / 1024).rounded() : 100 * scale
    let plate = CGRect(x: inset, y: inset, width: whole - 2 * inset, height: whole - 2 * inset)
    let corner = plate.width * 185.4 / 824
    let shape = CGPath(roundedRect: plate, cornerWidth: corner, cornerHeight: corner, transform: nil)

    c.saveGState()
    c.setShadow(offset: CGSize(width: 0, height: -10 * scale), blur: 20 * scale, color: color(0, 0.28))
    c.addPath(shape)
    c.setFillColor(color(0x6699DD))
    c.fillPath()
    c.restoreGState()

    // Two edges of the pane, where the glass is thicker and its blue deeper.
    c.saveGState()
    c.addPath(shape)
    c.clip()
    c.move(to: CGPoint(x: plate.maxX, y: plate.minY))
    c.addLine(to: CGPoint(x: plate.maxX, y: plate.maxY))
    c.addLine(to: CGPoint(x: plate.minX, y: plate.maxY))
    c.closePath()
    c.setFillColor(color(0x4F82C9))
    c.fillPath()
    c.restoreGState()

    // Whole pixels for every square, so that nothing is blurred.
    let square = max(1, (plate.width / (isSmall ? 9.4 : 10.4)).rounded(.down))
    let left = (plate.midX - 2.5 * square).rounded(), top = (plate.midY - 3.5 * square).rounded()
    c.setShouldAntialias(false)
    c.setFillColor(color(0xFFFFFF))
    for (y, row) in letter.enumerated() {
        for (x, one) in row.enumerated() where one == "#" {
            c.addRect(CGRect(x: left + CGFloat(x) * square, y: top + CGFloat(y) * square, width: square, height: square))
        }
    }
    c.fillPath()
    return c.makeImage()!
}

guard CommandLine.arguments.count == 2 else { fatalError("usage: icon OUT.iconset") }
let folder = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
for (points, scale) in [(16, 1), (16, 2), (32, 1), (32, 2), (128, 1), (128, 2), (256, 1), (256, 2), (512, 1), (512, 2)] {
    let file = folder.appendingPathComponent("icon_\(points)x\(points)" + (scale == 2 ? "@2x" : "") + ".png")
    guard let to = CGImageDestinationCreateWithURL(file as CFURL, "public.png" as CFString, 1, nil) else { exit(1) }
    CGImageDestinationAddImage(to, picture(points * scale), nil)
    guard CGImageDestinationFinalize(to) else { exit(1) }
}
