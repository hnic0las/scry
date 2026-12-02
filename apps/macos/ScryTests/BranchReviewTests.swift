import Foundation
import Testing
@testable import Scry

/// A review in memory: three commits, the second a merge when asked, and
/// one change per range.
final class FakeReview: BranchReviewSource, @unchecked Sendable {
    var commits: [BranchCommit]
    var read = BranchProgress(commits: [], viewedByCommits: [])
    var hasMoved = false
    /// The pull request the review reads, when it reads one.
    var pull: ReviewedPull?
    /// The change each range gives; one is made for a range not set.
    var changes: [BranchRange: FakeChanges] = [:]
    private(set) var asked: [BranchRange] = []

    init(merge: Bool = false) {
        commits = [("7c1d2e3", "Add SyncClient protocol"), ("351410c", "Queue uploads"), ("a1b2c3d", "Retry uploads")]
            .enumerated().map { index, commit in
                BranchCommit(
                    id: commit.0 + "0000", shortId: commit.0, subject: commit.1, author: "Priya Shah", age: "6 d",
                    files: 2, merge: merge && index == 1
                )
            }
        read.commits = Array(repeating: .empty, count: commits.count)
    }

    func info() -> BranchReviewInfo {
        BranchReviewInfo(
            repository: "offline-sync", root: "/r", branch: "feature/offline-sync", base: "main",
            mergeBase: "4d5e6f7", commits: commits, pull: pull
        )
    }

    func normalized(range: BranchRange) -> BranchRange {
        // A commit that is not there is not another one: all changes.
        guard let ends = range.ends, ends.upperBound < commits.count else { return .all }
        let (first, end) = (ends.lowerBound, ends.upperBound)
        return first == end ? .commit(at: UInt32(first)) : .commits(first: UInt32(first), end: UInt32(end))
    }

    func changesSource(range: BranchRange) -> ChangesSource {
        asked.append(range)
        if let made = changes[range] { return made }
        let made = FakeChanges(files: [FakeChanges.file(0, "Sources/Sync/SyncEngine.swift", group: nil)])
        made.grouped = false
        made.title = "Review · feature/offline-sync"
        made.diffs[0] = FakeChanges.added(lines: 4, addedAt: [1])
        changes[range] = made
        return made
    }

    func step(range: BranchRange, forward: Bool) -> UInt32? {
        let readable = commits.indices.filter { !commits[$0].merge }
        guard let ends = range.ends else { return (forward ? readable.first : readable.last).map(UInt32.init) }
        let next = forward ? readable.first { $0 > ends.upperBound } : readable.last { $0 < ends.lowerBound }
        return next.map(UInt32.init)
    }

    func progress() -> BranchProgress { read }
    func moved() -> Bool { hasMoved }

    /// The user's last review, as the core would give it.
    var last = LastReview(state: .never, first: 0, newCommits: 0, rebased: false, age: "", onGithub: false, read: [])
    var refusal: ScryError?

    func lastReview() -> LastReview { last }

    func markReviewed() throws {
        if let refusal { throw refusal }
        last = LastReview(
            state: .nothing, first: 0, newCommits: 0, rebased: false, age: "now", onGithub: false,
            read: commits.map { _ in true }
        )
    }

    func forgetReviewed() throws {
        last = LastReview(state: .never, first: 0, newCommits: 0, rebased: false, age: "", onGithub: false, read: [])
    }
}

@MainActor
struct BranchReviewTests {
    /// The ranges a model was asked to show.
    final class Shown {
        var ranges: [(range: BranchRange, file: String?, step: Bool)] = []
    }

    private func model(_ source: FakeReview = FakeReview()) -> (BranchReviewModel, Shown) {
        let review = BranchReviewModel(source: source, defaults: .isolated)
        let shown = Shown()
        review.show = { shown.ranges.append(($0, $1, $2)) }
        return (review, shown)
    }

    /// With no review remembered there is no row; marked as reviewed,
    /// nothing is new; when commits come, the row reads them alone, and
    /// says when the branch was rebased or cannot be told.
    @Test func whatIsNewSinceTheLastReviewIsARange() async {
        let source = FakeReview()
        let (review, shown) = model(source)
        await review.refreshProgress()
        #expect(review.sinceRow == nil && review.sinceRange == nil && !review.canForgetReviewed)

        await review.markReviewed()
        #expect(review.sinceRow?.title == "Nothing new since your last review")
        #expect(review.sinceRow?.detail == "Every commit was read")
        #expect(review.reviewedText == "Reviewed just now")
        #expect(review.sinceRange == nil && review.canForgetReviewed)

        // Two commits were pushed since, after a rebase.
        source.last = LastReview(
            state: .new, first: 1, newCommits: 2, rebased: true, age: "2 d", onGithub: false,
            read: [true, false, false]
        )
        await review.refreshProgress()
        #expect(review.sinceRow?.title == "Since your last review")
        #expect(review.sinceRow?.detail == "2 new commits · rebased since")
        #expect(review.sinceRange == .commits(first: 1, end: 2))
        #expect(!review.isNew(0) && review.isNew(1) && review.isNew(2))
        if let range = review.sinceRange { review.select(range, file: "a.swift") }
        #expect(shown.ranges.last?.range == .commits(first: 1, end: 2))

        // One new commit is read alone; a review given on GitHub is not
        // Scry's to forget.
        source.last = LastReview(
            state: .new, first: 2, newCommits: 1, rebased: false, age: "3 h", onGithub: true,
            read: [true, true, false]
        )
        await review.refreshProgress()
        #expect(review.sinceRange == .commit(at: 2))
        #expect(review.sinceRow?.detail == "1 new commit")
        #expect(review.reviewedText == "Reviewed on GitHub 3 h ago")
        #expect(!review.canForgetReviewed)

        source.last = LastReview(
            state: .unknown, first: 0, newCommits: 3, rebased: true, age: "1 w", onGithub: true,
            read: [false, false, false]
        )
        await review.refreshProgress()
        #expect(review.sinceRow?.title == "Since your last review: cannot tell")
        #expect(review.sinceRange == nil && !review.isNew(0))

        // A refusal is said, and nothing changes.
        source.refusal = ScryError.Refused(message: "A review is remembered in a git repository.")
        await review.markReviewed()
        #expect(review.reviewedError == "A review is remembered in a git repository.")
        #expect(review.lastReview?.state == .unknown)
        source.refusal = nil
        await review.forgetReviewed()
        #expect(review.sinceRow == nil && review.reviewedError == nil)
    }

    /// The branch moved while the review could not be read again (a
    /// comment being written): it is, once that is over.
    @Test func aReloadHeldIsMadeLater() async {
        let source = FakeReview()
        source.hasMoved = true
        let review = BranchReviewModel(source: source, defaults: .isolated) {
            AsyncStream { continuation in
                continuation.yield()
                continuation.finish()
            }
        }
        var asked = 0
        var can = false
        review.reload = {
            asked += 1
            return can
        }
        await review.reloadIfHeld()
        #expect(asked == 0)
        await review.watch()
        #expect(asked == 1)
        await review.reloadIfHeld()
        #expect(asked == 2)
        can = true
        await review.reloadIfHeld()
        await review.reloadIfHeld()
        #expect(asked == 3)
    }

    private func changes(
        _ source: FakeReview, _ review: BranchReviewModel, range: BranchRange = .all
    ) -> ChangesViewModel {
        ChangesViewModel(
            source: source.changesSource(range: range), defaults: .isolated, review: review, range: range
        )
    }

    // MARK: Ranges

    @Test func rangesAreNamedForTheSectionHeading() {
        #expect(BranchRange.all.label(of: 7) == "All changes")
        #expect(BranchRange.commit(at: 1).label(of: 7) == "Commit 2 of 7")
        #expect(BranchRange.commits(first: 2, end: 4).label(of: 7) == "Commits 3 to 5 of 7")
        #expect(BranchRange.commits(first: 4, end: 2).ends == 2...4)
        #expect(BranchRange.all.ends == nil)
    }

    @Test func aClickReadsOneCommitAndAShiftClickARange() {
        let (review, shown) = model()
        review.click(1, extending: false, from: .all, file: "a.swift")
        #expect(shown.ranges.last?.range == .commit(at: 1))
        #expect(shown.ranges.last?.file == "a.swift")
        #expect(shown.ranges.last?.step == false)

        // From commit 1, shift-click on 3: both and what is between.
        review.click(2, extending: true, from: .commit(at: 0), file: nil)
        #expect(shown.ranges.last?.range == .commits(first: 0, end: 2))
        // Inside a range, the end further from the click stays.
        review.click(1, extending: true, from: .commits(first: 0, end: 2), file: nil)
        #expect(shown.ranges.last?.range == .commits(first: 0, end: 1))
        // With nothing but all changes shown, shift has nothing to extend.
        review.click(2, extending: true, from: .all, file: nil)
        #expect(shown.ranges.last?.range == .commit(at: 2))
    }

    @Test func aMergeIsNotReadAlone() {
        let (review, shown) = model(FakeReview(merge: true))
        review.click(1, extending: false, from: .all, file: nil)
        #expect(shown.ranges.isEmpty)
        // It is read inside a range, and stepping goes over it.
        review.click(1, extending: true, from: .commit(at: 0), file: nil)
        #expect(shown.ranges.last?.range == .commits(first: 0, end: 1))
        review.step(from: .commit(at: 0), forward: true, file: nil)
        #expect(shown.ranges.last?.range == .commit(at: 2))
        #expect(review.neighbour(of: .commit(at: 2), forward: true) == nil)
    }

    @Test func theKeysMoveThroughTheCommitsAndBackToAllChanges() async {
        let source = FakeReview()
        let (review, shown) = model(source)
        let all = changes(source, review)
        all.moveRange(down: true, extending: false)
        #expect(shown.ranges.last?.range == .commit(at: 0))
        #expect(all.canGoToNextCommit && all.canGoToPreviousCommit)

        let first = changes(source, review, range: .commit(at: 0))
        #expect(!first.canGoToPreviousCommit)
        first.moveRange(down: false, extending: false)
        #expect(shown.ranges.last?.range == .all)
        first.moveRange(down: true, extending: true)
        #expect(shown.ranges.last?.range == .commits(first: 0, end: 1))

        let middle = changes(source, review, range: .commit(at: 1))
        middle.moveRange(down: false, extending: true)
        #expect(shown.ranges.last?.range == .commits(first: 0, end: 1))
        #expect(middle.rangeTitle == "Range · Commit 2 of 3")

        review.folded = true
        let before = middle.rangeFocusRequest
        middle.focusRange()
        #expect(!review.folded)
        #expect(middle.rangeFocusRequest == before + 1)
    }

    /// The arrows in the Range section show another range, which is
    /// another view: its section takes the keyboard, once. A range
    /// chosen otherwise later does not take it.
    @Test func theNextRangeKeepsTheKeys() async {
        let source = FakeReview()
        let (review, _) = model(source)
        let all = changes(source, review)
        all.focusRange()
        #expect(all.takeRangeFocus())

        all.moveRange(down: true, extending: false)
        let first = changes(source, review, range: .commit(at: 0))
        #expect(first.takeRangeFocus())
        first.moveRange(down: true, extending: false)
        let second = changes(source, review, range: .commit(at: 1))
        #expect(second.takeRangeFocus())
        #expect(!second.takeRangeFocus())

        // A click on a commit: no keyboard to keep.
        second.clickCommit(2, extending: false)
        let third = changes(source, review, range: .commit(at: 2))
        #expect(!third.takeRangeFocus())
    }

    /// The filter, the chip of the inspector's list and the threads
    /// unfolded are the review's: another range finds them as they were.
    @Test func whatTheUserNarrowedStaysFromRangeToRange() async {
        let source = FakeReview()
        let (review, _) = model(source)
        let all = changes(source, review)
        all.filterText = "Sync"
        all.itemFilter = .findings
        all.showsDismissedFindings = true

        let first = changes(source, review, range: .commit(at: 0))
        #expect(first.filterText == "Sync")
        #expect(first.itemFilter == .findings)
        #expect(first.showsDismissedFindings)
        #expect(first.session === all.session)
    }

    // MARK: What was read

    @Test func theRingsFollowTheMarks() async {
        let source = FakeReview()
        let (review, _) = model(source)
        #expect(review.rings == [.empty, .empty, .empty])
        #expect(review.commitsText == "3 commits")

        let all = FakeChanges(files: [
            FakeChanges.file(0, "a.swift", group: nil, viewed: .viewed),
            FakeChanges.file(1, "b.swift", group: nil),
            FakeChanges.file(2, "c.swift", group: nil),
        ])
        source.changes[.all] = all
        source.read = BranchProgress(commits: [.full, .part, .empty], viewedByCommits: ["b.swift", "gone.swift"])
        await review.refreshProgress()
        #expect(review.rings == [.full, .part, .empty])
        // A file no longer in all changes counts for nothing.
        #expect(review.viewedByCommits == ["b.swift"])
        #expect(review.viewedInAll == ["a.swift", "b.swift"])
        #expect(review.allRing == .part)

        source.read.viewedByCommits = ["b.swift", "c.swift"]
        await review.refreshProgress()
        #expect(review.allRing == .full)
    }

    @Test func aFileViewedInEveryCommitIsViewedInAllChanges() async {
        let source = FakeReview()
        let all = FakeChanges(files: [
            FakeChanges.file(0, "a.swift", group: nil),
            FakeChanges.file(1, "b.swift", group: nil),
        ])
        all.grouped = false
        source.changes[.all] = all
        source.read.viewedByCommits = ["b.swift"]
        let (review, _) = model(source)
        let viewModel = changes(source, review)
        await viewModel.load()

        #expect(viewModel.files.map(\.viewed) == [.notViewed, .viewed])
        #expect(viewModel.derivedViewed == ["b.swift"])
        #expect(viewModel.viewedSummary == "1 of 2 viewed")
        // The commits hold that mark: this range does not remove it.
        viewModel.toggleViewed(viewModel.files[1])
        #expect(all.viewed.isEmpty)
        #expect(viewModel.files[1].viewed == .viewed)
        viewModel.toggleViewed(viewModel.files[0])
        #expect(all.viewed.map(\.index) == [0])
    }

    @Test func aCommitSaysWhichFilesWereViewedInAllChanges() async {
        let source = FakeReview()
        let all = FakeChanges(files: [FakeChanges.file(0, "a.swift", group: nil, viewed: .viewed)])
        source.changes[.all] = all
        let one = FakeChanges(files: [
            FakeChanges.file(0, "a.swift", group: nil),
            FakeChanges.file(1, "b.swift", group: nil),
        ])
        one.grouped = false
        source.changes[.commit(at: 0)] = one
        let (review, _) = model(source)
        let viewModel = changes(source, review, range: .commit(at: 0))
        await viewModel.load()
        // A commit shows without waiting for the whole branch to be
        // read; what was viewed in all changes follows.
        await review.refreshProgress()

        #expect(viewModel.viewedElsewhere(viewModel.files[0]) == "viewed in All changes")
        #expect(viewModel.viewedElsewhere(viewModel.files[1]) == nil)
        // Its box is this commit's: nothing is derived here.
        #expect(viewModel.files.map(\.viewed) == [.notViewed, .notViewed])
        #expect(viewModel.derivedViewed.isEmpty)
    }

    // MARK: Changed again later

    @Test func linesChangedAgainLaterLeadToTheirCommit() async {
        let source = FakeReview()
        let (review, shown) = model(source)
        let one = source.changesSource(range: .commit(at: 0)) as! FakeChanges
        one.laterLines[0] = [LaterLines(first: 2, count: 2, commit: 2, shortId: "a1b2c3d")]
        let viewModel = changes(source, review, range: .commit(at: 0))
        await viewModel.load()

        #expect(viewModel.later.count == 1)
        #expect(viewModel.isChangedLater(2) && viewModel.isChangedLater(3))
        #expect(!viewModel.isChangedLater(1) && !viewModel.isChangedLater(4) && !viewModel.isChangedLater(nil))
        // The button sits on the run's first line only.
        #expect(viewModel.laterRun(startingAt: 2)?.shortId == "a1b2c3d")
        #expect(viewModel.laterRun(startingAt: 3) == nil)

        viewModel.showLater(viewModel.later[0])
        #expect(shown.ranges.last?.range == .commit(at: 2))
        #expect(shown.ranges.last?.file == "Sources/Sync/SyncEngine.swift")
        #expect(shown.ranges.last?.step == true)
    }

    @Test func allChangesAsksForNoLaterLine() async {
        let source = FakeReview()
        let (review, _) = model(source)
        let all = source.changesSource(range: .all) as! FakeChanges
        all.laterLines[0] = [LaterLines(first: 2, count: 1, commit: 2, shortId: "a1b2c3d")]
        let viewModel = changes(source, review)
        await viewModel.load()
        #expect(viewModel.later.isEmpty)
    }

    // MARK: The filter

    @Test func theFilterNarrowsTheListAndWhatNextFileReaches() async {
        let source = FakeChanges(files: [
            FakeChanges.file(0, "Sources/Sync/SyncEngine.swift", group: nil),
            FakeChanges.file(1, "Tests/SyncTests/SyncEngineTests.swift", group: nil),
            FakeChanges.file(2, "Package.resolved", group: nil),
        ])
        source.grouped = false
        let viewModel = ChangesViewModel(source: source, defaults: .isolated)
        await viewModel.load()
        #expect(viewModel.visibleFiles.count == 3 && !viewModel.isFiltering)

        viewModel.filterText = " syncengine "
        #expect(viewModel.isFiltering)
        #expect(viewModel.visibleFiles.map(\.index) == [0, 1])
        #expect(viewModel.sections.first?.files.count == 2)
        #expect(viewModel.filePosition == "1 of 2")
        await viewModel.nextFile()
        #expect(viewModel.selected?.index == 1)
        #expect(!viewModel.canGoToNextFile)
        // Every file still counts for what is left to read.
        #expect(viewModel.viewedSummary == "0 of 3 viewed")

        viewModel.filterText = "nothing like it"
        #expect(viewModel.visibleFiles.isEmpty && viewModel.sections.isEmpty)
        viewModel.focusFilter()
        #expect(viewModel.filterFocusRequest == 1)
    }

    // MARK: The sheet

    private func reader(commits: UInt32 = 7, ahead: UInt32 = 4) -> ReviewStartViewModel.Reader {
        ReviewStartViewModel.Reader(
            options: { _ in
                BranchOptions(
                    repository: "offline-sync", root: "/r",
                    branches: [
                        BranchChoice(name: "feature/offline-sync", current: true, remote: false),
                        BranchChoice(name: "main", current: false, remote: false),
                        BranchChoice(name: "origin/main", current: false, remote: true),
                    ],
                    branch: "feature/offline-sync"
                )
            },
            suggestedBase: { _, branch in branch == "main" ? "origin/main" : "main" },
            summary: { _, _, _ in
                BranchSummary(
                    mergeBase: "4d5e6f7", mergeBaseAge: "3 d", baseAhead: ahead, commits: commits,
                    authors: ["Priya Shah"], files: 18, added: 705, removed: 86
                )
            }
        )
    }

    @Test func theSheetProposesTheCurrentBranchAgainstTheBaseGitFound() async {
        var started: [(String, String)] = []
        let sheet = ReviewStartViewModel(root: "/r", reader: reader()) { started.append(($0, $1)) }
        #expect(!sheet.canStart)
        await sheet.load()
        #expect(sheet.branch == "feature/offline-sync")
        #expect(sheet.base == "main" && sheet.foundBase == "main")
        #expect(sheet.summaryText == "7 commits by Priya Shah · 18 files")
        #expect(sheet.explanation == "The branch’s own changes since it left main (merge base 4d5e6f7, 3 d ago). "
            + "main has 4 newer commits; they are not part of the review.")
        #expect(sheet.canStart)
        sheet.confirm()
        #expect(started.first?.0 == "feature/offline-sync" && started.first?.1 == "main")
    }

    @Test func theBaseGitFoundFollowsTheBranchAndAChosenOneStays() async {
        let sheet = ReviewStartViewModel(root: "/r", reader: reader()) { _, _ in }
        await sheet.load()
        await sheet.choose(branch: "main")
        #expect(sheet.base == "origin/main")

        await sheet.choose(base: "feature/offline-sync")
        await sheet.choose(branch: "origin/main")
        #expect(sheet.base == "feature/offline-sync")
        #expect(sheet.foundBase == "main")
    }

    @Test func aBranchWithNoCommitOfItsOwnCannotBeReviewed() async {
        let sheet = ReviewStartViewModel(root: "/r", reader: reader(commits: 0, ahead: 0)) { _, _ in }
        await sheet.load()
        #expect(sheet.summaryText == "This branch has no commit of its own against main.")
        #expect(sheet.explanation == "The branch’s own changes since it left main (merge base 4d5e6f7, 3 d ago).")
        #expect(!sheet.canStart)
    }

    @Test func theSheetOpenedFromAReviewKeepsItsBranchAndBase() async {
        let sheet = ReviewStartViewModel(root: "/r", branch: "main", base: "origin/main", reader: reader()) { _, _ in }
        await sheet.load()
        #expect(sheet.branch == "main" && sheet.base == "origin/main")
        #expect(sheet.foundBase == "origin/main")
    }

    // MARK: The window

    @Test func aRangeTakesThePlaceOfTheOneOnScreenAndALaterCommitIsAStep() async throws {
        let root = RootViewModel(defaults: .isolated)
        let source = FakeReview()
        root.open(review: source, file: "Sources/Sync/SyncEngine.swift")
        let all = try #require(root.changes)
        #expect(all.range == .all && all.review != nil)
        #expect(!root.canGoBack)
        #expect(root.reviewRoot == "/r")

        all.clickCommit(0, extending: false)
        let first = try #require(root.changes)
        #expect(first.range == .commit(at: 0))
        #expect(first.review === all.review)
        #expect(!root.canGoBack)
        // The same range again changes nothing.
        first.clickCommit(0, extending: false)
        #expect(root.changes === first)

        first.showLater(LaterLines(first: 2, count: 1, commit: 2, shortId: "a1b2c3d"))
        #expect(root.changes?.range == .commit(at: 2))
        #expect(root.canGoBack)
        #expect(root.backHelp == "Back to Review · feature/offline-sync, commit 1 of 3")
        root.goBack()
        #expect(root.changes === first)
    }

    // MARK: Read again in place

    /// The branch as it is after a commit landed before the second one:
    /// the commits read before are one place further.
    private func landed(on source: FakeReview) -> FakeReview {
        let again = FakeReview()
        again.commits = [source.commits[0]] + [
            BranchCommit(
                id: "9f8e7d60000", shortId: "9f8e7d6", subject: "Log uploads", author: "Priya Shah", age: "now",
                files: 1, merge: false
            ),
        ] + source.commits.dropFirst()
        again.read.commits = Array(repeating: .empty, count: again.commits.count)
        return again
    }

    /// The branch moved: the review is read again where the reader is.
    /// The same window and models, the same file, the same commits at
    /// their new place, Back as it was; nothing shows "Opening…".
    @Test func aReviewReadAgainKeepsTheReadersPlace() async throws {
        let root = RootViewModel(defaults: .isolated)
        let source = FakeReview()
        root.open(review: source, file: "Sources/Sync/SyncEngine.swift")
        let all = try #require(root.changes)
        all.clickCommit(1, extending: false)
        let second = try #require(root.changes)
        second.showLater(LaterLines(first: 2, count: 1, commit: 2, shortId: "a1b2c3d"))
        let third = try #require(root.changes)
        await third.load()
        third.filterText = "Sync"
        let review = try #require(third.review)

        let again = landed(on: source)
        root.readReview = { _ in again }
        #expect(await review.reloadOrHold())

        #expect(root.opening == nil)
        #expect(root.changes === third && third.review === review)
        #expect(review.commitCount == 4)
        // Commit 3 of 3 is commit 4 of 4 now; the place before it too.
        #expect(third.range == .commit(at: 3))
        #expect(second.range == .commit(at: 2))
        #expect(third.selected?.path == "Sources/Sync/SyncEngine.swift")
        #expect(third.filterText == "Sync")
        #expect(root.canGoBack)
        root.goBack()
        #expect(root.changes === second)
        #expect(again.asked.contains(.commit(at: 2)) && again.asked.contains(.commit(at: 3)))
    }

    /// Commits the branch no longer has: their range is all changes.
    @Test func aRangeWhoseCommitsAreGoneIsAllChanges() {
        let old = FakeReview().commits
        let new = Array(old.prefix(1))
        #expect(BranchReviewModel.range(.commit(at: 0), from: old, to: new) == .commit(at: 0))
        #expect(BranchReviewModel.range(.commit(at: 2), from: old, to: new) == .all)
        #expect(BranchReviewModel.range(.commits(first: 0, end: 1), from: old, to: new) == .all)
        #expect(BranchReviewModel.range(.all, from: old, to: new) == .all)
        // The same commits in another order are not the range.
        let swapped = [old[1], old[0], old[2]]
        #expect(BranchReviewModel.range(.commits(first: 0, end: 1), from: old, to: swapped) == .all)
        #expect(BranchReviewModel.range(.commits(first: 1, end: 2), from: old, to: old) == .commits(first: 1, end: 2))
    }

    /// The branch was deleted: the review stays as it was, says it was
    /// not read again, and no alert comes back at each change of the
    /// repository.
    @Test func aReviewThatCannotBeReadAgainStaysAndSaysSo() async throws {
        let root = RootViewModel(defaults: .isolated)
        root.open(review: FakeReview())
        let shown = try #require(root.changes)
        let review = try #require(shown.review)
        root.readReview = { _ in throw ScryError.Failed(message: "fatal: bad revision 'topic'") }

        #expect(await !review.reloadOrHold())
        #expect(review.readError == "fatal: bad revision 'topic'")
        #expect(root.openError == nil && !root.failedOverOverview)
        #expect(root.changes === shown)

        // Read again later: the note goes.
        root.readReview = { _ in FakeReview() }
        await review.reloadIfHeld()
        #expect(review.readError == nil)
    }

    /// A comment being written holds the reading: its lines could move
    /// under it. Saved, the review is read.
    @Test func aCommentBeingWrittenHoldsTheReading() async throws {
        let root = RootViewModel(defaults: .isolated)
        let source = FakeReview()
        source.changes[.all] = {
            let changes = FakeChanges(files: [FakeChanges.file(0, "Sources/Sync/SyncEngine.swift", group: nil)])
            changes.grouped = false
            changes.keepsCommentsHere = true
            changes.diffs[0] = FakeChanges.added(lines: 4, addedAt: [1])
            return changes
        }()
        root.open(review: source)
        let shown = try #require(root.changes)
        shown.pollsExplanations = false
        await shown.load()
        let review = try #require(shown.review)
        final class Reads: @unchecked Sendable { var count = 0 }
        let reads = Reads()
        root.readReview = { _ in
            reads.count += 1
            return FakeReview()
        }

        shown.pressLine(row: 0)
        shown.releaseLine()
        shown.commentSelection()
        shown.composer?.text = "Why?"
        #expect(await !review.reloadOrHold())
        #expect(reads.count == 0)

        await shown.saveComment()
        #expect(reads.count == 1)
    }

    @Test func aBranchAgainstItsMergeBaseIsAskedAsAReview() {
        typealias Request = RootViewModel.ChangesRequest
        let ends = RootViewModel.reviewEnds(of: Request(root: "/r", revisions: "main...feature"))
        #expect(ends?.base == "main" && ends?.branch == "feature")
        let head = RootViewModel.reviewEnds(of: Request(root: "/r", revisions: "main..."))
        #expect(head?.base == "main" && head?.branch == "HEAD")
        // Two commits, the index or some paths only: a plain change.
        #expect(RootViewModel.reviewEnds(of: Request(root: "/r", revisions: "main..feature")) == nil)
        #expect(RootViewModel.reviewEnds(of: Request(root: "/r", staged: true, revisions: "a...b")) == nil)
        #expect(RootViewModel.reviewEnds(of: Request(root: "/r", revisions: "a...b", paths: ["src"])) == nil)
        #expect(RootViewModel.reviewEnds(of: Request(root: "/r")) == nil)
    }

    @Test func aRecentRepositorySaysWhichBranchWaitsToBeReviewed() async {
        let recents = RecentRepositories(defaults: .isolated)
        for path in ["/code/merging", "/code/clean", "/code/feature"] { recents.add(path) }
        let list = OpenRepositoryViewModel(
            recents: recents,
            waiting: { path in
                path == "/code/merging" ? .resolving(headline: "Merging topic", unresolved: 1) : .nothing
            },
            reviewable: { path in
                path == "/code/clean" ? nil : ReviewableBranch(branch: "feature/offline-sync", base: "main", commits: 4)
            }
        ) { _ in }
        #expect(list.rows.allSatisfy { $0.branch == nil && $0.branchText == nil })
        await list.check()
        let rows = Dictionary(uniqueKeysWithValues: list.rows.map { ($0.path, $0) })
        #expect(rows["/code/feature"]?.branchText == "feature/offline-sync · 4 commits not on main")
        #expect(rows["/code/clean"]?.branch == nil)
        // An operation in progress is what waits there, not its branch.
        #expect(rows["/code/merging"]?.branch == nil)
        let one = OpenRepositoryViewModel.Row(
            path: "/r", branch: ReviewableBranch(branch: "fix", base: "origin/main", commits: 1)
        )
        #expect(one.branchText == "fix · 1 commit not on origin/main")
    }

    @Test func aChangeOffersAReviewAndAReviewDoesNot() {
        let root = RootViewModel(defaults: .isolated)
        let plain = FakeChanges(files: [])
        root.open(changes: plain)
        #expect(root.changes?.startReview != nil)
        root.changes?.startReview?()
        #expect(root.reviewStart?.root == "/r")
        #expect(root.reviewStart?.branch == nil)
        root.cancelReviewStart()

        root.open(review: FakeReview())
        #expect(root.changes?.startReview == nil)
        let reduced = FakeChanges(files: [])
        reduced.reduced = true
        root.open(changes: reduced)
        #expect(root.changes?.startReview == nil)
    }

    @Test func changeOpensTheSheetOnTheReviewsBranchAndBase() {
        let root = RootViewModel(defaults: .isolated)
        root.open(review: FakeReview())
        root.changes?.review?.change()
        #expect(root.reviewStart?.branch == "feature/offline-sync")
        #expect(root.reviewStart?.base == "main")
        root.cancelReviewStart()
        #expect(root.reviewStart == nil)
    }
}
