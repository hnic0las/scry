import Foundation
import Testing
@testable import Scry

/// A file's history a test fills in, in place of a repository.
final class FakeHistory: HistorySource, @unchecked Sendable {
    /// The points loaded at first, and those the next page adds.
    var points: [HistoryPoint]
    var older: [HistoryPoint] = []
    var total: UInt32?
    var failure: ScryError?
    private(set) var started = 0
    private(set) var asked: [(index: UInt32, pin: HistoryPin?)] = []
    private(set) var counted: [HistoryPin] = []

    init(points: [HistoryPoint]) {
        self.points = points
    }

    func header() -> HistoryHeader {
        HistoryHeader(
            repository: "offline-sync", root: "/r", path: "Sources/SyncEngine.swift", name: "SyncEngine.swift",
            me: "Alex Martin", fromHead: fromHead, gitDir: "/r/.git"
        )
    }

    /// The history starts at what is not committed.
    var fromHead = true
    private(set) var refreshed = 0
    /// The changes handed out, in the order they were asked.
    private(set) var made: [FakeChanges] = []

    func refresh() throws -> HistoryList {
        refreshed += 1
        return HistoryList(points: points, more: !older.isEmpty)
    }

    func start() throws -> HistoryList {
        started += 1
        if let failure { throw failure }
        return HistoryList(points: points, more: !older.isEmpty)
    }

    func loadOlder() throws -> HistoryList {
        points += older
        older = []
        return HistoryList(points: points, more: false)
    }

    func count() throws -> UInt32 {
        total ?? UInt32(points.count { $0.kind == .commit } + older.count)
    }

    /// The commits the inspector can read, by the point's place.
    var commits: [UInt32: CommitDetails] = [:]
    private(set) var commitsRead: [UInt32] = []

    /// The point named `key` now, as the core finds it.
    private func point(_ key: String) throws -> HistoryPoint {
        guard let point = points.first(where: { $0.key == key }) else {
            throw ScryError.Refused(message: "This point is no longer in the history.")
        }
        return point
    }

    func commitDetails(key: String) throws -> CommitDetails? {
        let index = try point(key).index
        commitsRead.append(index)
        return commits[index]
    }

    func changes(key: String, pin: HistoryPin?) throws -> ChangesSource {
        let point = try point(key)
        asked.append((point.index, pin))
        // The pin itself has nothing to show.
        let isPin = pin == .point(key: key) || (pin == .workingCopy && point.kind == .notCommitted)
        let source = FakeChanges(files: isPin ? [] : [FakeChanges.file(0, point.path, group: nil)])
        source.diffs[0] = FakeChanges.text(lines: 10, changesAt: [2])
        source.singleFile = true
        source.hasHistory = false
        made.append(source)
        return source
    }

    func pinnedCounts(key: String, pin: HistoryPin) throws -> PointCounts {
        counted.append(pin)
        return PointCounts(added: try point(key).index, removed: 0, same: pin == .point(key: key))
    }

    static func commit(
        _ index: UInt32, _ subject: String, author: String = "Sam Lee", time: Int64 = 1_000, head: Bool = false,
        path: String = "Sources/SyncEngine.swift", oldPath: String? = nil
    ) -> HistoryPoint {
        HistoryPoint(
            index: index, key: "id\(subject)", kind: .commit, id: "id\(subject)", shortId: "id\(index)", subject: subject, author: author,
            time: time, path: path, oldPath: oldPath, added: 2, removed: 1, head: head
        )
    }

    static func uncommitted(_ index: UInt32, staged: Bool = false) -> HistoryPoint {
        HistoryPoint(
            index: index, key: staged ? "staged" : "not-committed", kind: staged ? .staged : .notCommitted, id: "", shortId: "", subject: "", author: "",
            time: 0, path: "Sources/SyncEngine.swift", oldPath: nil, added: 1, removed: 0, head: false
        )
    }
}

@MainActor
struct HistoryViewModelTests {
    /// What is not committed, then three commits, the last one a rename.
    private func sample() -> FakeHistory {
        FakeHistory(points: [
            FakeHistory.uncommitted(0),
            FakeHistory.commit(1, "Retry", author: "Alex Martin", head: true),
            FakeHistory.commit(2, "Rename", oldPath: "Sources/SyncManager.swift"),
            FakeHistory.commit(3, "Start", path: "Sources/SyncManager.swift"),
        ])
    }

    private func viewModel(_ source: FakeHistory) -> HistoryViewModel {
        HistoryViewModel(source: source, defaults: .isolated, now: { Date(timeIntervalSince1970: 1_000 + 3 * 86_400) })
    }

    /// The history opens on its newest point, with the file at that
    /// point read, and says how many commits touched the file.
    @Test func opensOnTheNewestPointWithItsFile() async {
        let source = sample()
        let history = viewModel(source)
        #expect(history.loading)
        await history.load()
        #expect(!history.loading)
        #expect(history.points.count == 4)
        #expect(history.selected?.index == 0)
        #expect(history.file?.selected?.path == "Sources/SyncEngine.swift")
        #expect(history.file?.header.singleFile == true)
        #expect(history.summary == "3 commits · renames followed")
        #expect(history.loadedSummary == nil)
        #expect(source.asked.map(\.index) == [0])
        #expect(source.asked.first?.pin == nil)
    }

    /// A commit made while the history is open arrives in the list with
    /// a dot; the point on screen stays, at its new place, and its file
    /// is not read again.
    @Test func aCommitMadeMeanwhileArrivesInTheList() async {
        let source = sample()
        let history = viewModel(source)
        await history.load()
        await history.select(history.points[2])
        let file = history.file
        let asked = source.asked.count
        #expect(history.live)
        #expect(history.updatedAt == nil)

        // Nothing changed: nothing moves.
        await history.refresh()
        #expect(history.updatedAt == nil)

        source.points = [
            FakeHistory.uncommitted(0),
            FakeHistory.commit(1, "Timeout", head: true),
            FakeHistory.commit(2, "Retry", author: "Alex Martin"),
            FakeHistory.commit(3, "Rename", oldPath: "Sources/SyncManager.swift"),
            FakeHistory.commit(4, "Start", path: "Sources/SyncManager.swift"),
        ]
        await history.refresh()
        #expect(history.points.count == 5)
        #expect(history.selected?.subject == "Rename")
        #expect(history.selected?.index == 3)
        #expect(history.file === file)
        #expect(source.asked.count == asked)
        #expect(source.started == 1)
        #expect(history.updatedAt != nil)
        #expect(history.points.map(history.hasArrived) == [false, true, false, false, false])
        #expect(history.summary == "4 commits · renames followed")
        // Shown, the commit has no dot left.
        await history.select(history.points[1])
        #expect(!history.hasArrived(history.points[1]))
    }

    /// What is not committed is read again in place when the file
    /// changes on disk; once committed, the newest point is shown.
    @Test func whatIsNotCommittedFollowsTheWorkingCopy() async throws {
        let source = sample()
        let history = viewModel(source)
        await history.load()
        let file = try #require(history.file)
        let changes = try #require(source.made.last)

        changes.list = [FakeChanges.file(0, "Sources/SyncEngine.swift", group: nil, content: "2")]
        await history.refresh()
        #expect(history.file === file)
        #expect(file.selected?.contentId == "2")
        #expect(history.updatedAt != nil)
        #expect(history.selected?.kind == .notCommitted)
        #expect(!history.hasArrived(history.points[0]))

        // Its counts change while a commit is shown: a dot.
        await history.select(history.points[1])
        source.points[0] = HistoryPoint(
            index: 0, key: "not-committed", kind: .notCommitted, id: "", shortId: "", subject: "", author: "", time: 0,
            path: "Sources/SyncEngine.swift", oldPath: nil, added: 4, removed: 0, head: false
        )
        await history.refresh()
        #expect(history.hasArrived(history.points[0]))

        await history.select(history.points[0])
        source.points = [
            FakeHistory.commit(0, "Timeout", head: true),
            FakeHistory.commit(1, "Retry", author: "Alex Martin"),
        ]
        await history.refresh()
        #expect(history.selected?.subject == "Timeout")
        #expect(history.file?.selected?.path == "Sources/SyncEngine.swift")
    }

    /// The pin follows its commit when the places move, and its counts
    /// are read again.
    @Test func thePinFollowsItsCommitThroughARefresh() async {
        let source = sample()
        let history = viewModel(source)
        await history.load()
        await history.togglePin(history.points[2])
        source.points = [
            FakeHistory.commit(0, "Timeout", head: true),
            FakeHistory.commit(1, "Retry", author: "Alex Martin"),
            FakeHistory.commit(2, "Rename", oldPath: "Sources/SyncManager.swift"),
        ]
        await history.refresh()
        #expect(history.mode == .againstPin)
        #expect(history.isPinned(history.points[2]))
        #expect(history.pinnedCounts.count == 3)

        // The pinned commit is gone, as after a rebase: each change again.
        source.points = [FakeHistory.commit(0, "Timeout", head: true)]
        await history.refresh()
        #expect(history.mode == .eachChange)
        #expect(history.selected?.subject == "Timeout")
    }

    /// The history is read again each time the repository tells; one
    /// that goes back from a commit never is.
    @Test func theHistoryListensToTheRepository() async {
        let source = sample()
        let (stream, tell) = AsyncStream.makeStream(of: Void.self)
        let history = HistoryViewModel(source: source, defaults: .isolated, watch: { _ in stream })
        await history.load()
        tell.yield()
        tell.finish()
        await history.watch()
        #expect(source.refreshed == 1)

        let old = sample()
        old.fromHead = false
        let fixed = HistoryViewModel(source: old, defaults: .isolated, watch: { _ in AsyncStream { $0.finish() } })
        await fixed.load()
        #expect(!fixed.live)
        await fixed.refresh()
        #expect(old.refreshed == 0)
    }

    /// A point says what it is, who wrote it ("You" for the user's own
    /// commits) and how long ago.
    @Test func aPointSaysWhoAndWhen() async {
        let history = viewModel(sample())
        await history.load()
        #expect(HistoryViewModel.title(history.points[0]) == "Not committed")
        #expect(HistoryViewModel.title(history.points[1]) == "Retry")
        #expect(history.detail(history.points[1]) == "id1 · You · 3 d")
        #expect(history.detail(history.points[2]) == "id2 · Sam Lee · 3 d")
        let now = Date(timeIntervalSince1970: 100_000_000)
        #expect(HistoryViewModel.age(of: 100_000_000 - 30, now: now) == "now")
        #expect(HistoryViewModel.age(of: 100_000_000 - 300, now: now) == "5 min")
        #expect(HistoryViewModel.age(of: 100_000_000 - 7_200, now: now) == "2 h")
        #expect(HistoryViewModel.age(of: 100_000_000 - 70 * 86_400, now: now) == "2 mo")
        #expect(HistoryViewModel.age(of: 100_000_000 - 800 * 86_400, now: now) == "2 y")
        #expect(HistoryViewModel.age(of: 100_000_000 + 50, now: now) == "now")
    }

    /// Older and newer step through the points; at the end of the page,
    /// older loads the next one first.
    @Test func olderAndNewerStepThroughThePoints() async {
        let source = sample()
        source.older = [FakeHistory.commit(4, "Before"), FakeHistory.commit(5, "First")]
        let history = viewModel(source)
        await history.load()
        #expect(history.more)
        #expect(history.loadedSummary == "3 of 5 loaded")
        #expect(history.summary == "5 commits · renames followed")
        #expect(!history.canGoToNewer && history.canGoToOlder)
        await history.older()
        #expect(history.selected?.index == 1)
        await history.newer()
        #expect(history.selected?.index == 0)
        await history.select(history.points[3])
        #expect(history.canGoToOlder)
        await history.older()
        #expect(history.points.count == 6)
        #expect(history.selected?.index == 4)
        #expect(!history.more && history.loadedSummary == nil)
        await history.older()
        #expect(history.selected?.index == 5)
        #expect(!history.canGoToOlder)
        await history.older()
        #expect(history.selected?.index == 5)
    }

    /// The inspector is the window's: the toolbar's button and its key,
    /// made for the point first shown, still show or hide it once another
    /// point is shown (found while taking the README's screenshots).
    @Test func theInspectorFollowsTheWindowFromPointToPoint() async {
        let history = viewModel(sample())
        await history.load()
        let first = history.file
        #expect(first?.inspectorShown == true)
        await history.older()
        #expect(history.file !== first)
        first?.toggleInspector()
        #expect(history.file?.showsInspector == false)
        first?.toggleInspector()
        #expect(history.file?.inspectorShown == true)
    }

    /// On a commit the inspector says its message, who, when, its id and
    /// its parent, and lists its files with the history's own marked; off
    /// a commit it has nothing of the kind.
    @Test func theInspectorDescribesThePointsCommit() async {
        let source = sample()
        source.commits[1] = CommitDetails(
            id: "idRetry", subject: "Retry", body: "Uploads could hang.", author: "Alex Martin",
            time: 1_000, parents: ["id2"],
            files: [
                FakeChanges.file(0, "Sources/SyncClient.swift", group: nil),
                FakeChanges.file(1, "Sources/SyncEngine.swift", group: nil),
            ]
        )
        source.commits[2] = CommitDetails(
            id: "idRename", subject: "Rename", body: "", author: "Sam Lee", time: 1_000, parents: ["a", "b"], files: []
        )
        let history = viewModel(source)
        await history.load()
        #expect(history.commit == nil && history.commitFacts.isEmpty)
        #expect(source.commitsRead.isEmpty)

        await history.older()
        #expect(history.commit?.body == "Uploads could hang.")
        let facts = history.commitFacts
        #expect(facts.map(\.title) == ["Author", "Date", "Commit", "Parent"])
        #expect(facts[0].value == "You")
        #expect(facts[1].value.contains(" · "))
        #expect(facts[2].value == "idRetry" && facts[2].help == "idRetry")
        #expect(facts[3].value == "id2")
        #expect(history.commit?.files.map { history.isCurrent($0) } == [false, true])
        #expect(history.wholeCommitSentence.hasPrefix("Opens its 2 files as a change."))

        // A merge names its parents; an author who is not the user, by name.
        await history.older()
        #expect(history.commitFacts.map(\.title) == ["Author", "Date", "Commit", "Parents"])
        // How each reads is said, not found from its title.
        #expect(history.commitFacts.map(\.kind) == [.text, .long, .commit, .ids])
        #expect(history.commitFacts[0].value == "Sam Lee")
        #expect(history.commitFacts[3].value == "a  b")

        // A commit that cannot be read leaves the inspector to the file;
        // back on what is not committed there is no commit.
        await history.older()
        #expect(history.commit == nil && history.file != nil)
        await history.select(history.points[0])
        #expect(history.commit == nil)

        // The same commit is not read twice: the mode changes what it is
        // compared with, not what it is.
        await history.select(history.points[1])
        let read = source.commitsRead.count
        await history.setMode(.againstPin)
        #expect(source.commitsRead.count == read)
        #expect(history.commit?.subject == "Retry")
    }

    /// A message wrapped at 72 columns reads as paragraphs in the
    /// inspector; lists, trailers and indented lines keep their lines.
    @Test func aCommitsBodyReadsAsParagraphs() {
        let body = "Uploads could hang\nfor minutes.\n\n- one\n- two\n  more\n\nFixes: #3\nRefs: #4\n1. first\nthen"
        #expect(HistoryViewModel.paragraphs(body)
            == "Uploads could hang for minutes.\n\n- one\n- two\n  more\n\nFixes: #3\nRefs: #4\n1. first then")
        #expect(HistoryViewModel.paragraphs("") == "")
    }

    /// "Against a pin" pins the newest commit, reads each point against
    /// it and counts what differs; the pin itself has nothing to show.
    @Test func againstAPinComparesEveryPointWithIt() async {
        let source = sample()
        let history = viewModel(source)
        await history.load()
        #expect(history.canPin)
        await history.select(history.points[3])
        await history.setMode(.againstPin)
        #expect(history.mode == .againstPin)
        #expect(history.pin == .point(key: history.points[1].key))
        #expect(history.pinName == "HEAD")
        #expect(history.isPinned(history.points[1]))
        #expect(source.asked.last?.pin == .point(key: history.points[1].key))
        #expect(history.modeSentence == "Each point shows everything between it and the pin, HEAD.")
        // The counts on the rows are against the pin; none on the pin.
        #expect(history.counts(history.points[3]).added == 3)
        #expect(history.counts(history.points[1]).added == nil)
        await history.select(history.points[1])
        #expect(history.file?.files.isEmpty == true)
        #expect(history.file?.emptyMessage.hasPrefix("This point is the pin") == true)
        // Back to each change: the points' own counts, no pin asked.
        await history.setMode(.eachChange)
        #expect(source.asked.last?.pin == nil)
        #expect(history.counts(history.points[3]).added == 2)
        #expect(!history.isPinned(history.points[1]))
        #expect(history.pin == .point(key: history.points[1].key))
    }

    /// The key pins the selected point, the working copy included but
    /// not the index; on the pin itself, it goes back to each change.
    @Test func theKeyPinsTheSelectedPoint() async {
        let source = FakeHistory(points: [
            FakeHistory.uncommitted(0), FakeHistory.uncommitted(1, staged: true),
            FakeHistory.commit(2, "Retry", head: true), FakeHistory.commit(3, "Start"),
        ])
        let history = viewModel(source)
        await history.load()
        await history.togglePinOnSelected()
        #expect(history.mode == .againstPin)
        #expect(history.pin == .workingCopy)
        #expect(history.pinName == "the working copy")
        #expect(history.isPinned(history.points[0]))
        await history.select(history.points[1])
        #expect(!history.canPinSelected)
        await history.togglePinOnSelected()
        #expect(history.pin == .workingCopy)
        await history.select(history.points[3])
        await history.togglePinOnSelected()
        #expect(history.pin == .point(key: history.points[3].key))
        #expect(history.pinName == "id3")
        await history.togglePinOnSelected()
        #expect(history.mode == .eachChange)
    }

    /// Read again after a commit, the selected commit stays selected and
    /// the pin follows its commit to its new place.
    @Test func readingAgainKeepsThePointAndThePin() async {
        let source = sample()
        let history = viewModel(source)
        await history.load()
        await history.select(history.points[2])
        await history.togglePinOnSelected()
        await history.select(history.points[3])
        // The change not committed was committed: every place moves.
        source.points = [
            FakeHistory.commit(0, "New", head: true),
            FakeHistory.commit(1, "Retry", author: "Alex Martin"),
            FakeHistory.commit(2, "Rename", oldPath: "Sources/SyncManager.swift"),
            FakeHistory.commit(3, "Start", path: "Sources/SyncManager.swift"),
        ]
        await history.load()
        #expect(history.selected?.subject == "Start")
        #expect(history.pin == .point(key: history.points[2].key))
        #expect(history.mode == .againstPin)
    }

    /// A commit lands while a point is being read: the core's list moved
    /// under the window, and the point read is still the one asked, not
    /// the one now at its place.
    @Test func aPointIsReadByItsKeyNotItsPlace() async {
        let source = sample()
        let history = viewModel(source)
        await history.load()
        let rename = history.points[2]
        // The core read its list again: every place moved by one.
        source.points = [
            FakeHistory.uncommitted(0),
            FakeHistory.commit(1, "New", head: true),
            FakeHistory.commit(2, "Retry", author: "Alex Martin"),
            FakeHistory.commit(3, "Rename", oldPath: "Sources/SyncManager.swift"),
            FakeHistory.commit(4, "Start", path: "Sources/SyncManager.swift"),
        ]
        await history.select(rename)
        #expect(source.asked.last?.index == 3)
        #expect(history.selected?.subject == "Rename")
    }

    /// A history that cannot be read says why; a file with no point has
    /// nothing selected.
    @Test func saysWhyAHistoryCannotBeRead() async {
        let source = sample()
        source.failure = ScryError.Failed(message: "git failed.")
        let history = viewModel(source)
        await history.load()
        #expect(history.error == "git failed.")
        #expect(history.points.isEmpty)

        let empty = viewModel(FakeHistory(points: []))
        await empty.load()
        #expect(empty.selected == nil && empty.file == nil)
        #expect(empty.summary == "Not committed yet")
        #expect(!empty.canPin)
        await empty.setMode(.againstPin)
        #expect(empty.mode == .eachChange)
    }

    /// Only a commit has a whole commit to show; leaving goes back to
    /// the changed files.
    @Test func showsTheWholeCommitAndLeaves() async {
        var shown: [String] = []
        var left = 0
        let history = HistoryViewModel(
            source: sample(), defaults: .isolated, showCommit: { point, file in shown.append(file.map { "\(point.id) \($0)" } ?? point.id) }, leave: { left += 1 }
        )
        await history.load()
        #expect(!history.canShowWholeCommit)
        history.showWholeCommit()
        #expect(shown.isEmpty)
        await history.older()
        #expect(history.canShowWholeCommit)
        history.showWholeCommit()
        #expect(shown == ["idRetry"])
        // A file of the commit's list opens the whole commit on it.
        history.showWholeCommit(on: FakeChanges.file(1, "Sources/SyncClient.swift", group: nil))
        #expect(shown == ["idRetry", "idRetry Sources/SyncClient.swift"])
        history.showChangedFiles()
        #expect(left == 1)
    }
}
