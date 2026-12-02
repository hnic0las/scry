import Foundation
import Observation

/// S22, the sheet that lists a repository's open pull requests and shows
/// one before its review opens. Read only: GitHub is asked through the
/// user's own `gh`, and nothing is posted.
@MainActor
@Observable
final class PullRequestsViewModel: Identifiable {
    /// Reads GitHub for the sheet: the core, or a test's own.
    struct Reader: Sendable {
        var queue: @Sendable (String) throws -> PullQueue
        var page: @Sendable (String, UInt32) throws -> PullPage

        static let core = Reader(
            queue: { try pullRequests(path: $0) },
            page: { try pullRequest(path: $0, number: $1) }
        )
    }

    /// One group of the queue.
    struct Section: Identifiable, Equatable {
        let why: PullWhy
        let rows: [PullRow]

        var id: PullWhy { why }

        var title: String {
            switch why {
            case .reviewRequested: "Needs my review"
            case .mine: "My pull requests"
            case .other: "Others"
            }
        }
    }

    let root: String
    private(set) var queue: PullQueue?
    /// The queue is being read.
    private(set) var loading = false
    /// Why the queue could not be read.
    private(set) var error: String?
    /// The pull request shown on the right, by number.
    private(set) var selection: UInt32?
    private(set) var page: PullPage?
    private(set) var readingPage = false
    private(set) var pageError: String?
    /// Its commits are being fetched for the review.
    private(set) var opening = false
    private(set) var openError: String?
    /// What narrows the list: words of the title, an author, a number.
    var filter = ""

    @ObservationIgnored private let reader: Reader
    /// Opens the review of a pull request; gives why it could not.
    @ObservationIgnored private let open: (UInt32) async -> String?
    /// The latest page asked: an older answer is dropped.
    @ObservationIgnored private var request = 0

    /// `selection` is the pull request of the review on screen, when the
    /// sheet opens from it.
    init(
        root: String, selection: UInt32? = nil, reader: Reader = .core,
        open: @escaping (UInt32) async -> String?
    ) {
        self.root = root
        self.selection = selection
        self.reader = reader
        self.open = open
    }

    /// The repository's name on GitHub once read, its folder's before.
    var repository: String { queue?.repository ?? URL(fileURLWithPath: root).lastPathComponent }

    /// The queue's groups with the rows the filter leaves, empty groups
    /// left out.
    var sections: [Section] {
        let rows = (queue?.pulls ?? []).filter(matches)
        return [PullWhy.reviewRequested, .mine, .other].compactMap { why in
            let rows = rows.filter { $0.why == why }
            return rows.isEmpty ? nil : Section(why: why, rows: rows)
        }
    }

    private func matches(_ row: PullRow) -> Bool {
        let words = filter.lowercased().split(separator: " ")
        guard !words.isEmpty else { return true }
        let text = "\(row.title) \(row.author) #\(row.number) \(row.head)".lowercased()
        return words.allSatisfy { text.contains($0) }
    }

    /// The number the filter names, when no listed pull request has it:
    /// one that is not among those listed, or no longer open, can still
    /// be read.
    var numberAsked: UInt32? {
        let text = filter.trimmingCharacters(in: .whitespaces)
        guard let number = UInt32(text.hasPrefix("#") ? String(text.dropFirst()) : text), number > 0,
              queue?.pulls.contains(where: { $0.number == number }) == false
        else { return nil }
        return number
    }

    /// "Showing the 50 changed last of 73 open.", and what GitHub left
    /// out of its answer.
    var moreText: String? {
        guard let queue else { return nil }
        var said = queue.notices
        if queue.total > queue.pulls.count {
            said.insert("Showing the \(queue.pulls.count) changed last of \(queue.total) open.", at: 0)
        }
        return said.isEmpty ? nil : said.joined(separator: "\n")
    }

    /// Reads the queue, again when called again, and shows the selected
    /// pull request, or the first one.
    func load() async {
        guard !loading else { return }
        loading = true
        error = nil
        let (reader, root) = (reader, root)
        let result = await Task.detached { Result { try reader.queue(root) } }.value
        loading = false
        switch result {
        case .success(let queue):
            self.queue = queue
            let kept = selection.flatMap { number in queue.pulls.first { $0.number == number } }
            await select((kept ?? queue.pulls.first)?.number, again: true)
        case .failure(let failure):
            queue = nil
            error = failure.message
        }
    }

    /// Shows the pull request `number` on the right.
    func select(_ number: UInt32?, again: Bool = false) async {
        guard again || number != selection else { return }
        selection = number
        request += 1
        let asked = request
        openError = nil
        pageError = nil
        guard let number else {
            page = nil
            return
        }
        if page?.row.number != number { page = nil }
        readingPage = true
        let (reader, root) = (reader, root)
        let result = await Task.detached { Result { try reader.page(root, number) } }.value
        guard asked == request else { return }
        readingPage = false
        switch result {
        case .success(let page): self.page = page
        case .failure(let failure): pageError = failure.message
        }
    }

    /// The row of the pull request shown, while its page is read.
    var selectedRow: PullRow? {
        page?.row ?? queue?.pulls.first { $0.number == selection }
    }

    var canOpen: Bool { selection != nil && !opening }

    /// Fetches the selected pull request's commits and opens their
    /// review; the sheet closes when it did.
    func confirm() async {
        guard canOpen, let selection else { return }
        opening = true
        openError = nil
        openError = await open(selection)
        opening = false
    }

    // MARK: Words

    /// "sam wants to merge 2 commits into main from feature/greet".
    static func sentence(_ row: PullRow) -> String {
        let commits = row.commits == 1 ? "1 commit" : "\(row.commits) commits"
        let author = row.author.isEmpty ? "Someone" : row.author
        return "\(author) wants to merge \(commits) into \(row.base) from \(row.head)"
    }

    /// "3 threads, 2 open", "1 thread, resolved", or nothing.
    static func threads(_ page: PullPage) -> String? {
        guard page.threads > 0 else { return nil }
        let threads = page.threads == 1 ? "1 thread" : "\(page.threads) threads"
        return page.openThreads == 0 ? "\(threads), resolved" : "\(threads), \(page.openThreads) open"
    }

    /// "2 passed, 1 failed, 1 running".
    static func checks(_ checks: [PullCheck]) -> String {
        let counted: [(PullCheckState, String)] = [
            (.failed, "failed"), (.pending, "running"), (.passed, "passed"), (.skipped, "skipped"),
        ]
        return counted.compactMap { state, word in
            let count = checks.count { $0.state == state }
            return count == 0 ? nil : "\(count) \(word)"
        }.joined(separator: ", ")
    }

    /// A description or a comment as it reads without a browser: the
    /// HTML that bots and templates write is taken out (comments, tags;
    /// a list item becomes a dash), the Markdown stays.
    static func readable(_ text: String) -> String {
        var text = text.replacingOccurrences(of: "\r\n", with: "\n")
        let rules: [(String, String)] = [
            ("<!--[\\s\\S]*?-->", ""),
            ("<li[^>]*>", "- "),
            ("<br\\s*/?>", "\n"),
            ("</?(details|summary|p|em|strong|b|i|a|blockquote|h[1-6]|ul|ol|li|code|pre|hr|img|div|span|sub|sup|table|thead|tbody|tr|td|th|kbd|picture|source)(\\s[^>]*)?/?>", ""),
            ("\\[//\\]: # \\([^)]*\\)", ""),
            ("\n{3,}", "\n\n"),
        ]
        for (pattern, with) in rules {
            text = text.replacingOccurrences(
                of: pattern, with: with, options: [.regularExpression, .caseInsensitive]
            )
        }
        for (entity, character) in [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'"), ("&amp;", "&")] {
            text = text.replacingOccurrences(of: entity, with: character)
        }
        return text.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    static func verdict(_ verdict: PullVerdict) -> String {
        switch verdict {
        case .asked: "review asked"
        case .approved: "approved"
        case .changesRequested: "changes requested"
        case .commented: "commented"
        case .dismissed: "review dismissed"
        }
    }
}
