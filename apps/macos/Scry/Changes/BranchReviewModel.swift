import Foundation
import Observation

/// What a review reads: the core's `BranchReview`, or a test's own.
protocol BranchReviewSource: Sendable {
    func info() -> BranchReviewInfo
    /// `range` with its ends in order and inside the review's commits.
    func normalized(range: BranchRange) -> BranchRange
    /// What `range` changes, for the Changes window.
    func changesSource(range: BranchRange) -> ChangesSource
    /// The commit to read after `range`, or before it.
    func step(range: BranchRange, forward: Bool) -> UInt32?
    func progress() -> BranchProgress
    /// The branch or the base moved since the review was read.
    func moved() -> Bool
}

extension BranchReview: BranchReviewSource {
    func changesSource(range: BranchRange) -> ChangesSource {
        changes(range: range)
    }
}

extension BranchRange {
    /// The place of the range's first and last commits; `nil` for all
    /// changes.
    var ends: ClosedRange<Int>? {
        switch self {
        case .all: nil
        case .commit(let at): Int(at)...Int(at)
        case .commits(let first, let end): Int(min(first, end))...Int(max(first, end))
        }
    }

    /// "All changes", "Commit 2 of 7", "Commits 3 to 5 of 7".
    func label(of total: Int) -> String {
        switch self {
        case .all: "All changes"
        case .commit(let at): "Commit \(at + 1) of \(total)"
        case .commits(let first, let end): "Commits \(min(first, end) + 1) to \(max(first, end) + 1) of \(total)"
        }
    }
}

/// S21, the review of a local branch: its commits and what was read of
/// each. One model for every range the window shows, so the Range section
/// is the same from place to place.
@MainActor
@Observable
final class BranchReviewModel {
    let info: BranchReviewInfo
    /// How much of each commit was read, in the commits' order.
    private(set) var rings: [BranchRing]
    /// How much of all changes was read.
    private(set) var allRing: BranchRing = .empty
    /// The files of all changes viewed in every commit that touched
    /// them, by path: viewed in all changes too.
    private(set) var viewedByCommits: Set<String> = []
    /// The files viewed in all changes, by path.
    private(set) var viewedInAll: Set<String> = []
    /// The Range section shows the selected row only.
    var folded: Bool {
        didSet { defaults.set(folded, forKey: Self.foldedKey) }
    }

    static let foldedKey = "reviewRangeFolded"

    @ObservationIgnored let source: BranchReviewSource
    @ObservationIgnored private let defaults: UserDefaults
    /// The repository's changes on disk, as they settle.
    @ObservationIgnored private let watcher: (() -> AsyncStream<Void>)?
    /// Shows a range: on `file` when it is in it, as a new place for Back
    /// when `step`.
    @ObservationIgnored var show: (BranchRange, _ file: String?, _ step: Bool) -> Void = { _, _, _ in }
    /// Opens the sheet again, to change the branch or the base.
    @ObservationIgnored var change: () -> Void = {}
    /// Reads the review again: the branch moved.
    /// Reads the review again; `false` when it could not for now (a
    /// comment is being written, another review is opening), and the
    /// next change of the repository asks again.
    @ObservationIgnored var reload: () async -> Bool = { true }
    /// The branch moved and the review could not be read again then.
    @ObservationIgnored private var reloadHeld = false
    @ObservationIgnored private var refreshing = false
    @ObservationIgnored private var refreshAgain = false

    init(
        source: BranchReviewSource,
        defaults: UserDefaults = .standard,
        watcher: (() -> AsyncStream<Void>)? = nil
    ) {
        self.source = source
        self.defaults = defaults
        self.watcher = watcher
        info = source.info()
        rings = Array(repeating: .empty, count: info.commits.count)
        folded = defaults.bool(forKey: Self.foldedKey)
    }

    var commitCount: Int { info.commits.count }

    /// "7 commits".
    var commitsText: String { commitCount == 1 ? "1 commit" : "\(commitCount) commits" }

    /// `refreshProgress`, once for the marks set in a row: a folder
    /// marked viewed is one reading of the branch, not one per file.
    func refreshProgressSoon() {
        guard !refreshing else {
            refreshAgain = true
            return
        }
        refreshing = true
        Task {
            repeat {
                refreshAgain = false
                await refreshProgress()
            } while refreshAgain
            refreshing = false
        }
    }

    /// Reads what was viewed, commit by commit and in all changes.
    func refreshProgress() async {
        let source = source
        let read = await Task.detached { () -> (BranchProgress, [ChangesFile]) in
            let progress = source.progress()
            let files = (try? source.changesSource(range: .all).files()) ?? []
            return (progress, files)
        }.value
        let (progress, files) = read
        rings = progress.commits
        let paths = Set(files.map(\.path))
        viewedByCommits = Set(progress.viewedByCommits).intersection(paths)
        viewedInAll = Set(files.filter { $0.viewed == .viewed }.map(\.path)).union(viewedByCommits)
        allRing = viewedInAll.isEmpty ? .empty : viewedInAll.count == files.count ? .full : .part
    }

    /// Watches the repository until the window leaves the review: when
    /// the branch or the base moves, the review is read again.
    func watch() async {
        guard let watcher else { return }
        let source = source
        for await _ in watcher() {
            guard await Task.detached(operation: { source.moved() }).value else { continue }
            if await reload() { return }
            reloadHeld = true
        }
    }

    /// Reads the review again when the branch moved while it could not
    /// be: the comment that held it is saved or dropped.
    func reloadIfHeld() async {
        guard reloadHeld else { return }
        reloadHeld = await !reload()
    }

    // MARK: Ranges

    func select(_ range: BranchRange, file: String? = nil, step: Bool = false) {
        show(source.normalized(range: range), file, step)
    }

    /// A click on the commit at `at`; with shift, the range from the one
    /// already shown to it.
    func click(_ at: Int, extending: Bool, from range: BranchRange, file: String?) {
        guard info.commits.indices.contains(at), !info.commits[at].merge || extending else { return }
        if extending, let ends = range.ends {
            // The end that stays is the one further from the click.
            let anchor = abs(ends.lowerBound - at) >= abs(ends.upperBound - at) ? ends.lowerBound : ends.upperBound
            select(.commits(first: UInt32(min(anchor, at)), end: UInt32(max(anchor, at))), file: file)
        } else {
            select(.commit(at: UInt32(at)), file: file)
        }
    }

    /// The commit after `range`, or before it; `nil` at the branch's ends.
    func neighbour(of range: BranchRange, forward: Bool) -> Int? {
        source.step(range: range, forward: forward).map(Int.init)
    }

    func step(from range: BranchRange, forward: Bool, file: String?) {
        guard let at = neighbour(of: range, forward: forward) else { return }
        select(.commit(at: UInt32(at)), file: file)
    }
}

/// The sheet that starts a review: which branch, against which base, and
/// what that would read.
@MainActor
@Observable
final class ReviewStartViewModel: Identifiable {
    /// Reads the repository for the sheet: the core, or a test's own.
    struct Reader: Sendable {
        var options: @Sendable (String) throws -> BranchOptions
        var suggestedBase: @Sendable (String, String) -> String?
        var summary: @Sendable (String, String, String) throws -> BranchSummary

        static let core = Reader(
            options: { try branchOptions(path: $0) },
            suggestedBase: { Scry.suggestedBase(path: $0, branch: $1) },
            summary: { try branchSummary(path: $0, branch: $1, base: $2) }
        )
    }

    let root: String
    private(set) var options: BranchOptions?
    private(set) var branch: String?
    private(set) var base: String?
    /// The base git suggests for the branch: marked "found from git"
    /// while it is the one chosen.
    private(set) var foundBase: String?
    private(set) var summary: BranchSummary?
    /// The summary is being read.
    private(set) var reading = false
    private(set) var error: String?

    @ObservationIgnored private let reader: Reader
    @ObservationIgnored private let start: (String, String) -> Void
    /// The latest summary asked: an older answer is dropped.
    @ObservationIgnored private var request = 0

    /// `branch` and `base` are those of the review on screen, when the
    /// sheet changes one.
    init(
        root: String, branch: String? = nil, base: String? = nil, reader: Reader = .core,
        start: @escaping (String, String) -> Void
    ) {
        self.root = root
        self.branch = branch
        self.base = base
        self.reader = reader
        self.start = start
    }

    /// The repository folder's name.
    var repository: String { options?.repository ?? URL(fileURLWithPath: root).lastPathComponent }

    var branches: [BranchChoice] { options?.branches ?? [] }

    func load() async {
        let (reader, root) = (reader, root)
        do {
            let options = try await Task.detached { try reader.options(root) }.value
            self.options = options
            if branch == nil { branch = options.branch }
            guard let branch else {
                error = "This repository has no branch to review."
                return
            }
            foundBase = await Task.detached { reader.suggestedBase(root, branch) }.value
            if base == nil { base = foundBase }
            await readSummary()
        } catch {
            self.error = error.message
        }
    }

    func choose(branch: String) async {
        guard branch != self.branch else { return }
        self.branch = branch
        let (reader, root) = (reader, root)
        let hadFound = base == foundBase
        foundBase = await Task.detached { reader.suggestedBase(root, branch) }.value
        // A base the user chose stays; the one git found follows the branch.
        if hadFound || base == branch { base = foundBase }
        await readSummary()
    }

    func choose(base: String) async {
        guard base != self.base else { return }
        self.base = base
        await readSummary()
    }

    private func readSummary() async {
        request += 1
        let asked = request
        summary = nil
        error = nil
        guard let branch, let base else { return }
        reading = true
        let (reader, root) = (reader, root)
        let result = await Task.detached { Result { try reader.summary(root, branch, base) } }.value
        guard asked == request else { return }
        reading = false
        switch result {
        case .success(let summary): self.summary = summary
        case .failure(let failure): error = failure.message
        }
    }

    /// "The branch's own changes since it left main (merge base 4d5e6f7,
    /// 3 d ago). main has 4 newer commits; they are not part of the
    /// review."
    var explanation: String? {
        guard let summary, let base else { return nil }
        let age = summary.mergeBaseAge == "now" ? "just now" : "\(summary.mergeBaseAge) ago"
        var text = "The branch’s own changes since it left \(base) (merge base \(summary.mergeBase), \(age))."
        if summary.baseAhead > 0 {
            let commits = summary.baseAhead == 1 ? "1 newer commit; it is" : "\(summary.baseAhead) newer commits; they are"
            text += " \(base) has \(commits) not part of the review."
        }
        return text
    }

    /// "7 commits by Priya Shah · 18 files", or why there is nothing to
    /// review.
    var summaryText: String? {
        guard let summary, let base else { return nil }
        guard summary.commits > 0 else {
            return "This branch has no commit of its own against \(base)."
        }
        let commits = summary.commits == 1 ? "1 commit" : "\(summary.commits) commits"
        let files = summary.files == 1 ? "1 file" : "\(summary.files) files"
        let authors: String
        switch summary.authors.count {
        case 0: authors = ""
        case 1: authors = " by \(summary.authors[0])"
        case 2: authors = " by \(summary.authors[0]) and \(summary.authors[1])"
        default: authors = " by \(summary.authors[0]) and \(summary.authors.count - 1) others"
        }
        return "\(commits)\(authors) · \(files)"
    }

    var canStart: Bool {
        guard let summary else { return false }
        return summary.commits > 0 && branch != nil && base != nil
    }

    func confirm() {
        guard canStart, let branch, let base else { return }
        start(branch, base)
    }
}
