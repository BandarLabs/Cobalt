import CoreGraphics
import Foundation

/// Whether something on the screen is there to be read.
public enum Reading: String, Equatable, Sendable {
    case yes
    case no
    /// It could be either. Its owner says which, by a click on its words.
    case unsure
}

/// Tells reading from working by what is on the page.
///
/// An article is paragraphs with a few links in them. A mailbox, a front page
/// or a dashboard has as many words and they are labels, or a sentence under
/// each of thirty headlines. So what is weighed is the longest stretch of
/// sentences and what stands before it, and never the amount of text.
public enum Judge {
    /// `shows` is what is in view of it, and `isFront` whether it is the page
    /// a site opens with.
    public static func read(
        _ page: Written, shows: Glance? = nil, isFront: Bool = false
    ) -> Reading {
        // A film filling most of what shows is being watched, whatever is
        // written under it.
        if page.film > 0.45 || page.letters == 0 { return .no }
        if page.stretch >= 1200 && page.lead < 2000 {
            // A journal's front page has its sentences in view. Most others
            // have a slogan there and the sentences somewhere below it.
            guard isFront, let shows else { return .yes }
            let reads = shows.prose >= 0.05 && shows.pictures < 0.45 && shows.controls < 15
            return reads ? .yes : .unsure
        }
        // However short it is, sentences are most of what can be seen of it.
        if let shows, page.stretch >= 400, shows.prose >= 0.18, shows.pictures < 0.3,
            shows.controls < 25
        {
            return .yes
        }
        // A short article, with one paragraph after another where it is open.
        // A list of things for sale has a sentence here and there.
        if let shows, !isFront, page.stretch >= 600, page.lead < 2000, shows.paragraphs >= 3,
            shows.controls < 15
        {
            return .yes
        }
        // A poem or a song, which has no sentence in it as long as one.
        if !isFront, page.lead < 2000, page.verses >= 8, page.versed * 4 >= page.letters
        {
            return .yes
        }
        // A short note with nothing else on the page.
        let share = Double(page.stretch) / Double(page.letters)
        if page.stretch >= 200 && share >= 0.6 && page.controls < 12 { return .yes }
        // A longer one, with the names of the site's other parts around it.
        if !isFront, page.stretch >= 600, share >= 0.5, page.lead < 2000, page.controls < 12 {
            return .yes
        }
        return page.stretch < 150 ? .no : .unsure
    }

    /// Whether an address is a whole site's and no page's in particular.
    public static func isFront(_ address: String) -> Bool {
        guard let link = URL(string: address), link.host != nil else { return false }
        return link.path.isEmpty || link.path == "/"
    }

    /// A document in a program made for documents is worth showing however
    /// little is in it: somebody opened it, and it is all there is.
    public static func read(document letters: Int) -> Reading {
        letters >= 40 ? .yes : .no
    }
}
