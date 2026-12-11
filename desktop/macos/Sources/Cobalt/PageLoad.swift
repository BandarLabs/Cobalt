import AppKit
import WebKit

/// Loads a web page as Safari would and writes the document it ends up as.
///
/// `kobo clip` downloads a page and cuts the article out of what arrives.
/// More and more pages arrive as an empty frame that scripts fill in after
/// they load, or as a check for people that a browser passes without anyone
/// noticing, and a download sees neither the article nor a way past the
/// check. This is the browser the computer already has, asked to do what it
/// does every day: load the page, run its scripts, and hand back the document
/// once its text has stopped changing. Nothing is shown: the window sits off
/// every screen, and the app takes no place in the Dock.
///
/// Nothing is kept either. The page is loaded with a store that lives only as
/// long as this process, so no cookie, login or history of the owner's own
/// Safari is read, and nothing from this page is left behind.
@MainActor
final class PageLoad: NSObject, WKNavigationDelegate {
    /// How long a page has to settle before what it shows is taken.
    static let settle: TimeInterval = 1.5
    /// How long a page is waited for at all.
    static let limit: TimeInterval = 30

    private let view: WKWebView
    private let window: NSWindow
    private var failure: String?
    private var finished = false
    /// The HTTP status of the last page the window itself moved to, so a
    /// page that says "not found" is reported as missing rather than handed
    /// back as if it were the article.
    private var status: Int?

    private init(width: CGFloat, height: CGFloat) {
        let configuration = WKWebViewConfiguration()
        configuration.websiteDataStore = .nonPersistent()
        configuration.mediaTypesRequiringUserActionForPlayback = .all
        view = WKWebView(frame: NSRect(x: 0, y: 0, width: width, height: height), configuration: configuration)
        // Some sites send a stripped page, or none, to anything that does
        // not say it is a browser they know.
        view.customUserAgent =
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Safari/605.1.15"
        // A page held in no window is treated as hidden, and hidden pages have
        // their timers slowed until the scripts that fill them barely run. A
        // window far off every screen keeps it running and shows nothing.
        window = NSWindow(
            contentRect: NSRect(x: -20000, y: -20000, width: width, height: height),
            styleMask: [.borderless],
            backing: .buffered,
            defer: false
        )
        window.contentView = view
        window.isReleasedWhenClosed = false
        super.init()
        view.navigationDelegate = self
        window.orderFrontRegardless()
    }

    /// Loads `address`, writes the finished page to `output`, and prints the
    /// address it finally came from, then `status N` with the HTTP status the
    /// page came with when it came over HTTP. Answers the exit status.
    static func run(address: URL, into output: URL) async -> Int32 {
        let load = PageLoad(width: 1280, height: 1600)
        load.view.load(URLRequest(url: address, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: limit))
        let started = Date()
        var lastLength = -1
        var steadySince: Date?
        while Date().timeIntervalSince(started) < limit {
            try? await Task.sleep(nanoseconds: 300_000_000)
            if let failure = load.failure {
                FileHandle.standardError.write(Data("\(failure)\n".utf8))
                return 4
            }
            guard load.finished else { continue }
            let length = await load.textLength()
            if length > 0, length == lastLength {
                if let since = steadySince, Date().timeIntervalSince(since) >= settle {
                    return await load.write(to: output)
                }
                if steadySince == nil { steadySince = Date() }
            } else {
                steadySince = nil
            }
            lastLength = length
        }
        // Out of time. A page that has drawn something is worth more than
        // nothing; one that never finished loading is not.
        if load.finished, lastLength > 0 {
            return await load.write(to: output)
        }
        FileHandle.standardError.write(Data("the page did not finish loading\n".utf8))
        return 3
    }

    private func textLength() async -> Int {
        let script = "document.body ? document.body.innerText.length : 0"
        return (try? await view.evaluateJavaScript(script) as? Int) ?? 0
    }

    private func write(to output: URL) async -> Int32 {
        guard let html = try? await view.evaluateJavaScript("document.documentElement.outerHTML") as? String else {
            FileHandle.standardError.write(Data("the page could not be read\n".utf8))
            return 4
        }
        do {
            try Data(html.utf8).write(to: output, options: .atomic)
        } catch {
            FileHandle.standardError.write(Data("the page could not be written: \(error.localizedDescription)\n".utf8))
            return 4
        }
        print(view.url?.absoluteString ?? "")
        if let status { print("status \(status)") }
        return 0
    }

    // MARK: - WKNavigationDelegate

    nonisolated func webView(
        _ webView: WKWebView,
        decidePolicyFor navigationResponse: WKNavigationResponse,
        decisionHandler: @escaping @MainActor @Sendable (WKNavigationResponsePolicy) -> Void
    ) {
        MainActor.assumeIsolated {
            // Only the page's own answer counts: a frame inside it, an
            // advertisement say, may fail without the page being missing.
            if navigationResponse.isForMainFrame,
               let code = (navigationResponse.response as? HTTPURLResponse)?.statusCode {
                self.status = code
            }
            decisionHandler(.allow)
        }
    }

    nonisolated func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        MainActor.assumeIsolated { self.finished = true }
    }

    nonisolated func webView(_ webView: WKWebView, didStartProvisionalNavigation navigation: WKNavigation!) {
        // A check for people that passes moves on to the page itself, and the
        // wait starts again for that page.
        MainActor.assumeIsolated { self.finished = false }
    }

    nonisolated func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        MainActor.assumeIsolated { self.noteFailure(error) }
    }

    nonisolated func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        MainActor.assumeIsolated { self.noteFailure(error) }
    }

    private func noteFailure(_ error: Error) {
        // A navigation the page itself cancels to go somewhere else is not a
        // failure; the next one carries on.
        if (error as NSError).code == NSURLErrorCancelled { return }
        failure = error.localizedDescription
    }
}
