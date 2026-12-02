import Foundation
import Testing
@testable import Scry

/// Private comments on the lines of a review: writing one, what shows
/// under the rows, done and outdated comments, and the inspector's list.
@MainActor
struct CommentsTests {
    /// Two text files of a review, and a lock file.
    private func sample() -> FakeChanges {
        let source = FakeChanges(files: [
            FakeChanges.file(0, "Sources/Sync/SyncEngine.swift", group: nil),
            FakeChanges.file(1, "Sources/Sync/SyncQueue.swift", group: nil),
            FakeChanges.file(2, "Podfile.lock", group: nil, noise: (.lock, "lock file: known name")),
        ])
        source.grouped = false
        source.keepsCommentsHere = true
        for index in 0..<3 { source.diffs[UInt32(index)] = FakeChanges.added(lines: 6, addedAt: [2]) }
        return source
    }

    private func model(_ source: FakeChanges, defaults: UserDefaults = .isolated) async -> ChangesViewModel {
        let viewModel = ChangesViewModel(
            source: source, defaults: defaults, now: { Date(timeIntervalSince1970: 1_720) }
        )
        viewModel.pollsExplanations = false
        await viewModel.load()
        return viewModel
    }

    /// The unified row that shows `line` of the new side.
    private func row(_ viewModel: ChangesViewModel, newLine line: UInt32) -> Int {
        viewModel.diff?.unified.firstIndex { $0.new == line } ?? -1
    }

    /// Lines are selected by their numbers; Comment opens the composer
    /// under the last one, and Save keeps a private draft that shows
    /// there, counts in the file list and is listed in the inspector.
    @Test func aCommentIsWrittenOnTheSelectedLines() async {
        let source = sample()
        let viewModel = await model(source)
        #expect(viewModel.canComment && viewModel.canSelectLines)
        // Nothing selected: nothing to comment.
        viewModel.commentSelection()
        #expect(viewModel.composer == nil)

        viewModel.pressLine(row: row(viewModel, newLine: 3))
        viewModel.pressLine(row: row(viewModel, newLine: 3), rowDelta: 2)
        viewModel.releaseLine()
        #expect(viewModel.selection == 3...5)
        #expect(viewModel.hintStrip.contains(.commentLines))

        viewModel.commentSelection()
        #expect(viewModel.composerLines == "lines 3–5 · new side")
        #expect(viewModel.cards(underRow: row(viewModel, newLine: 5))?.composer == true)
        #expect(viewModel.cards(underRow: row(viewModel, newLine: 4)) == nil)
        #expect(!viewModel.canSaveComment)

        viewModel.composer?.text = "Who calls flush()?\n"
        await viewModel.saveComment()
        #expect(viewModel.composer == nil)
        #expect(viewModel.selection == nil)
        #expect(source.comments.map(\.text) == ["Who calls flush()?"])
        #expect((source.comments[0].first, source.comments[0].last, source.comments[0].oldSide) == (3, 5, false))

        let cards = viewModel.cards(underRow: row(viewModel, newLine: 5))
        #expect(cards?.comments.map(\.comment.id) == ["c1"])
        #expect(cards?.composer == false)
        #expect(viewModel.openComments == ["Sources/Sync/SyncEngine.swift": 1])
        #expect(viewModel.reviewItems.map(\.label) == ["SyncEngine.swift:3–5"])
        #expect(viewModel.age(of: source.comments[0]) == "12 minutes ago")
    }

    /// Esc closes an empty composer at once and asks before dropping
    /// typed text; a comment that cannot be kept says why and stays.
    @Test func theComposerAsksBeforeDroppingText() async {
        let source = sample()
        let viewModel = await model(source)
        viewModel.pressLine(row: row(viewModel, newLine: 2))
        viewModel.releaseLine()
        viewModel.commentSelection()
        #expect(viewModel.composerLines == "line 2 · new side")
        viewModel.cancelComment()
        #expect(viewModel.composer == nil)

        viewModel.commentSelection()
        viewModel.composer?.text = "Half a thought"
        viewModel.cancelComment()
        #expect(viewModel.asksToDiscardComment)
        #expect(viewModel.composer != nil)

        source.failure = ScryError.Failed(message: "The disk is full.")
        await viewModel.saveComment()
        #expect(viewModel.commentError == "The disk is full.")
        #expect(viewModel.composer?.text == "Half a thought")

        viewModel.discardComment()
        #expect(viewModel.composer == nil && !viewModel.asksToDiscardComment)
        #expect(source.comments.isEmpty)
    }

    /// Another file does not take the place of a comment being typed
    /// without asking, as Esc does; the same file read again keeps it.
    @Test func anotherFileAsksBeforeDroppingText() async {
        let source = sample()
        let viewModel = await model(source)
        viewModel.pressLine(row: row(viewModel, newLine: 2))
        viewModel.releaseLine()
        viewModel.commentSelection()
        viewModel.composer?.text = "Half a thought"

        await viewModel.select(viewModel.files[1])
        #expect(viewModel.selected?.path == "Sources/Sync/SyncEngine.swift")
        #expect(viewModel.asksToDiscardComment)
        #expect(viewModel.composer?.text == "Half a thought")

        // The list read again, as when the working copy changes.
        viewModel.asksToDiscardComment = false
        await viewModel.load()
        #expect(viewModel.composer?.text == "Half a thought")
        #expect(!viewModel.asksToDiscardComment)

        viewModel.discardComment()
        await viewModel.select(viewModel.files[1])
        #expect(viewModel.selected?.path == "Sources/Sync/SyncQueue.swift")

        // An empty composer is nothing to keep.
        viewModel.pressLine(row: row(viewModel, newLine: 2))
        viewModel.releaseLine()
        viewModel.commentSelection()
        await viewModel.select(viewModel.files[0])
        #expect(viewModel.selected?.path == "Sources/Sync/SyncEngine.swift" && viewModel.composer == nil)
    }

    /// A comment is edited in place, marked done (it then leaves the
    /// counts and the inspector's list unless asked), reopened and
    /// deleted after the window asked.
    @Test func aCommentIsEditedDoneAndDeleted() async {
        let source = sample()
        _ = try? source.addComment(index: 0, oldSide: false, first: 2, last: 2, text: "First")
        _ = try? source.addComment(index: 1, oldSide: false, first: 1, last: 1, text: "Second")
        let viewModel = await model(source)
        let placed = viewModel.fileComments[0]

        viewModel.edit(placed)
        #expect(viewModel.composer?.id == "c1")
        // Unchanged, esc closes without asking.
        viewModel.cancelComment()
        #expect(viewModel.composer == nil)
        viewModel.edit(placed)
        viewModel.composer?.text = "First, reworded"
        await viewModel.saveComment()
        #expect(source.comments[0].text == "First, reworded")

        // The file's only comment is the one in hand.
        #expect(viewModel.commentInHand?.comment.id == "c1")
        #expect(viewModel.hintStrip.contains(.markCommentDone))
        await viewModel.markCommentDone()
        #expect(source.comments[0].done)
        #expect(viewModel.commentInHand == nil)
        #expect(viewModel.openComments == ["Sources/Sync/SyncQueue.swift": 1])
        #expect(viewModel.reviewItems.map(\.id) == ["c2"])
        #expect(viewModel.doneCommentCount == 1 && viewModel.mineCount == 1)
        viewModel.itemFilter = .done
        #expect(viewModel.reviewItems.map(\.id) == ["c1"])
        #expect(viewModel.reviewItems.map(\.state) == ["done"])
        viewModel.itemFilter = .all

        await viewModel.setDone(viewModel.reviewComments[0], false)
        #expect(!source.comments[0].done)

        // What the window's dialog does: Delete on the comment it asked about.
        viewModel.commentToDelete = viewModel.reviewComments[0]
        await viewModel.delete(viewModel.reviewComments[0])
        #expect(source.comments.map(\.id) == ["c2"])
        #expect(viewModel.commentToDelete == nil)
        #expect(viewModel.fileComments.isEmpty)
    }

    /// With several comments in a file, the one in hand is the one on
    /// the selected lines.
    @Test func theCommentInHandIsOnTheSelectedLines() async {
        let source = sample()
        _ = try? source.addComment(index: 0, oldSide: false, first: 2, last: 3, text: "First")
        _ = try? source.addComment(index: 0, oldSide: false, first: 6, last: 6, text: "Second")
        let viewModel = await model(source)
        #expect(viewModel.commentInHand == nil)
        viewModel.pressLine(row: row(viewModel, newLine: 6))
        viewModel.releaseLine()
        #expect(viewModel.commentInHand?.comment.id == "c2")
    }

    /// A click on a comment in the inspector opens its file; a comment
    /// whose file is not in the range on screen is listed, out of reach.
    @Test func theInspectorGoesToAComment() async {
        let source = sample()
        _ = try? source.addComment(index: 1, oldSide: false, first: 4, last: 4, text: "In the queue")
        source.comments.append(LineComment(
            id: "c9", path: "Sources/Gone.swift", oldSide: false, first: 1, last: 1, on: ["x"], text: "Elsewhere",
            created: 1, edited: nil, done: false
        ))
        let viewModel = await model(source)
        #expect(viewModel.selected?.path == "Sources/Sync/SyncEngine.swift")
        #expect(viewModel.reviewItems.map(\.reachable) == [true, false])

        let scrolls = viewModel.scrollRequest
        await viewModel.show(source.comments[0])
        #expect(viewModel.selected?.path == "Sources/Sync/SyncQueue.swift")
        #expect(viewModel.scrollTarget == row(viewModel, newLine: 4))
        #expect(viewModel.scrollRequest > scrolls)

        await viewModel.show(source.comments[1])
        #expect(viewModel.selected?.path == "Sources/Sync/SyncQueue.swift")
    }

    /// An outdated comment still shows, where its lines were.
    @Test func anOutdatedCommentShowsWhereItsLinesWere() async {
        let source = sample()
        _ = try? source.addComment(index: 0, oldSide: false, first: 2, last: 3, text: "About old code")
        source.outdated = ["c1"]
        let viewModel = await model(source)
        let cards = viewModel.cards(underRow: row(viewModel, newLine: 3))
        #expect(cards?.comments.first?.outdated == true)
        #expect(cards?.comments.first?.comment.on == ["line 2", "line 3"])
    }

    /// A noise file with a comment to deal with is never hidden, and
    /// says why it stays; done, it is hidden again.
    @Test func aCommentedFileIsNeverHiddenAsNoise() async {
        let source = sample()
        _ = try? source.addComment(index: 2, oldSide: false, first: 1, last: 1, text: "Why this version?")
        let viewModel = await model(source)
        viewModel.toggleNoise()
        #expect(viewModel.listed.map(\.name) == ["SyncEngine.swift", "SyncQueue.swift", "Podfile.lock"])
        #expect(viewModel.noiseCount == 0)
        #expect(viewModel.noiseReason(viewModel.files[2]) == "lock file · kept: it has a comment")

        await viewModel.setDone(viewModel.reviewComments[0], true)
        #expect(viewModel.listed.map(\.name) == ["SyncEngine.swift", "SyncQueue.swift"])
        #expect(viewModel.noiseSummary == "1 hidden")
    }

    /// In one commit, a comment on lines a later commit changes again
    /// is warned about before it is saved.
    @Test func aCommentOnLinesChangedLaterIsWarned() async {
        let review = FakeReview()
        let source = sample()
        source.laterLines[0] = [LaterLines(first: 4, count: 2, commit: 2, shortId: "a1b2c3d")]
        let model = BranchReviewModel(source: review, defaults: .isolated)
        let viewModel = ChangesViewModel(
            source: source, defaults: .isolated, review: model, range: .commit(at: 0)
        )
        viewModel.pollsExplanations = false
        await viewModel.load()

        viewModel.pressLine(row: row(viewModel, newLine: 2))
        viewModel.releaseLine()
        viewModel.commentSelection()
        #expect(viewModel.composerLater == nil)
        viewModel.discardComment()

        viewModel.pressLine(row: row(viewModel, newLine: 5))
        viewModel.releaseLine()
        viewModel.commentSelection()
        #expect(viewModel.composerLater?.shortId == "a1b2c3d")
    }

    /// Outside a review nothing is commented; with Explain off too,
    /// lines are not selected at all.
    @Test func commentsAreForReviews() async {
        let source = sample()
        source.keepsCommentsHere = false
        let viewModel = await model(source)
        #expect(!viewModel.canComment)
        viewModel.pressLine(row: 0)
        viewModel.commentSelection()
        #expect(viewModel.composer == nil)
        #expect(viewModel.cards(underRow: 0) == nil)
    }

    /// Esc on a comment opened for editing and not changed closes it,
    /// whatever spaces its saved text ends with.
    @Test func anUnchangedEditClosesWithoutAsking() async throws {
        let source = sample()
        source.comments = [LineComment(
            id: "c1", path: "Sources/Sync/SyncEngine.swift", oldSide: false, first: 3, last: 3,
            on: ["line"], text: "Why?\n", created: 1, edited: nil, done: false
        )]
        let viewModel = await model(source)
        let placed = try #require(viewModel.fileComments.first)
        viewModel.edit(placed)
        #expect(viewModel.composer != nil)
        viewModel.cancelComment()
        #expect(viewModel.composer == nil && !viewModel.asksToDiscardComment)
    }

    /// Next and previous file go on from a file the filter left out of
    /// the list, by its place among all the files.
    @Test func theNextFileFollowsAFileFilteredOut() async {
        let viewModel = await model(sample())
        await viewModel.select(viewModel.files[1])
        viewModel.filterText = "Engine"
        #expect(viewModel.listed.map(\.path) == ["Sources/Sync/SyncEngine.swift"])
        #expect(viewModel.canGoToPreviousFile && !viewModel.canGoToNextFile)
        await viewModel.previousFile()
        #expect(viewModel.selected?.path == "Sources/Sync/SyncEngine.swift")
    }

    /// The folder menu marks the files the list shows, not those the
    /// filter leaves out.
    @Test func theFolderMenuMarksTheFilesShown() async {
        let viewModel = await model(sample())
        viewModel.filterText = "Queue"
        let folder = ChangesViewModel.Folder(
            key: "/Sources/Sync", name: "Sources/Sync", path: "Sources/Sync", depth: 0, count: 1,
            added: 0, removed: 0, collapsed: false
        )
        #expect(viewModel.files(in: folder).map(\.path) == ["Sources/Sync/SyncQueue.swift"])
    }

    /// Another review over a comment being typed asks first, as Esc does.
    @Test func anotherReviewAsksBeforeDroppingAComment() async throws {
        let root = RootViewModel(defaults: .isolated)
        let source = sample()
        root.open(changes: source)
        let viewModel = try #require(root.changes)
        viewModel.pollsExplanations = false
        await viewModel.load()
        viewModel.pressLine(row: row(viewModel, newLine: 3))
        viewModel.releaseLine()
        viewModel.commentSelection()
        viewModel.composer?.text = "Why?"
        root.startReview(root: "/r")
        #expect(root.reviewStart == nil && viewModel.asksToDiscardComment)
        root.showPullRequests(root: "/r")
        #expect(root.pullRequests == nil)
        viewModel.discardComment()
        root.startReview(root: "/r")
        #expect(root.reviewStart != nil)
    }
}

