import CoreGraphics
import Foundation
import Vision

/// Reads words out of a picture with what the system has, which is on every
/// Mac and needs nothing fetched.
enum Sight {
    /// The lines of a picture of a page, in the order they are read, placed
    /// in a page `size` large as they would be had the file had words in it.
    /// What reads a PDF then reads a photograph of one.
    ///
    /// Nothing when the system could not look at all, which happens: its
    /// recogniser needs parts of the machine that may be busy or asleep.
    static func lines(_ image: CGImage, size: CGSize) -> [PdfLine]? {
        let request = VNRecognizeTextRequest()
        request.recognitionLevel = .accurate
        request.usesLanguageCorrection = true
        request.automaticallyDetectsLanguage = true
        try? VNImageRequestHandler(cgImage: image, options: [:]).perform([request])
        guard let results = request.results else { return nil }
        let found = results.compactMap { seen -> PdfLine? in
            guard let best = seen.topCandidates(1).first, best.confidence > 0.25 else { return nil }
            let box = seen.boundingBox
            // Down the side of the line itself. A page laid down crooked has
            // boxes round its long lines much taller than the lines are.
            let tall = hypot(
                (seen.topLeft.x - seen.bottomLeft.x) * size.width,
                (seen.topLeft.y - seen.bottomLeft.y) * size.height)
            let frame = CGRect(
                x: box.minX * size.width, y: (1 - box.maxY) * size.height,
                width: box.width * size.width, height: box.height * size.height)
            // The box holds a line from the top of its tall letters to the
            // bottom of its long ones, a little less than its size.
            return PdfLine(
                runs: [PdfLine.Run(text: best.string)], size: tall / 1.05,
                frame: CGRect(
                    x: frame.minX, y: frame.midY - tall / 2, width: frame.width, height: tall))
        }
        return evened(found)
    }

    /// Has the system load what it reads with, which it keeps for as long as
    /// this runs. The first look after a restart can take half a minute.
    static func warm() {
        guard
            let context = CGContext(
                data: nil, width: 64, height: 64, bitsPerComponent: 8, bytesPerRow: 64,
                space: CGColorSpaceCreateDeviceGray(),
                bitmapInfo: CGImageAlphaInfo.none.rawValue),
            let blank = context.makeImage()
        else { return }
        _ = lines(blank, size: CGSize(width: 64, height: 64))
    }

    /// Sizes measured by eye differ from line to line of one paragraph, by
    /// whether a line happens to have a tall letter in it. A line long enough
    /// to be running text is set in the size running text is.
    static func evened(_ lines: [PdfLine]) -> [PdfLine] {
        let long = lines.filter { $0.text.count > 40 }.map(\.size).sorted()
        guard long.count > 2 else { return lines }
        let body = long[long.count / 2]
        return lines.map { line in
            var line = line
            let ratio = line.size / body
            let running = line.text.count > 40 ? 0.7...1.45 : 0.85...1.18
            if running.contains(ratio) { line.size = body }
            return line
        }
    }
}
