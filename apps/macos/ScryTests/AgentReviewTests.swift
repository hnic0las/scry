import AppKit
import Foundation
import Testing
@testable import Scry

/// "Review with Claude" on a range of a review: asking, where the ask
/// stands, the findings under their lines, keeping and dismissing them,
/// and the inspector's one list.
@MainActor
struct AgentReviewTests {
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

    private final class Clock: @unchecked Sendable {
        var seconds: TimeInterval = 1_000
    }

    private func model(
        _ source: FakeChanges, defaults: UserDefaults = .isolated, clock: Clock = Clock()
    ) async -> ChangesViewModel {
        let viewModel = ChangesViewModel(
            source: source, defaults: defaults, now: { Date(timeIntervalSince1970: clock.seconds) }
        )
        viewModel.pollsExplanations = false
        await viewModel.load()
        await viewModel.refreshAgentReview()
        return viewModel
    }

    private func row(_ viewModel: ChangesViewModel, newLine line: UInt32) -> Int {
        viewModel.diff?.unified.firstIndex { $0.new == line } ?? -1
    }

    /// Nothing asked: the button, and whether a session watches. Asked:
    /// waiting with the time, queued with nobody watching, no answer
    /// after ten minutes. Cancel takes the ask back.
    @Test func aReviewIsAskedAndWaitsForItsAnswer() async {
        let source = sample()
        let clock = Clock()
        source.askTime = 1_000_000
        let viewModel = await model(source, clock: clock)
        #expect(viewModel.canReviewWithAgent)
        #expect(viewModel.reviewState == .notAsked(watching: true))
        #expect(viewModel.hintStrip.contains(.reviewWithClaude))
        #expect(viewModel.reviewScope == "All changes: 3 files")

        await viewModel.reviewWithAgent()
        #expect(source.reviewAsks == ["All changes"])
        #expect(viewModel.reviewState == .waiting(seconds: 0, range: "All changes"))
        #expect(viewModel.reviewingNote == "Claude Code is reviewing")
        #expect(!viewModel.hintStrip.contains(.reviewWithClaude))
        // Asked already: not asked twice.
        await viewModel.reviewWithAgent()
        #expect(source.reviewAsks.count == 1)

        clock.seconds = 1_150
        await viewModel.refreshAgentReview()
        #expect(viewModel.reviewState == .waiting(seconds: 150, range: "All changes"))
        #expect(viewModel.reviewingNote == "Claude Code is reviewing · 2 min")

        source.review.watching = false
        await viewModel.refreshAgentReview()
        #expect(viewModel.reviewState == .noSession(range: "All changes"))
        #expect(viewModel.reviewingNote == nil)

        // Half an hour, as long as the ask is told to a session: after
        // that no answer comes, with a session watching or not.
        #expect(ChangesViewModel.reviewPatience == 1_800)
        clock.seconds = 1_000 + ChangesViewModel.reviewPatience - 1
        await viewModel.refreshAgentReview()
        #expect(viewModel.reviewState == .noSession(range: "All changes"))
        clock.seconds = 1_000 + ChangesViewModel.reviewPatience
        await viewModel.refreshAgentReview()
        #expect(viewModel.reviewState == .noAnswer)
        source.review.watching = true
        await viewModel.refreshAgentReview()
        #expect(viewModel.reviewState == .noAnswer)

        await viewModel.cancelReview()
        #expect(viewModel.reviewState == .notAsked(watching: true))
    }

    /// The agent's findings show under their lines, before the comments,
    /// count in the file list, and are summed up in the block.
    @Test func findingsShowUnderTheirLines() async throws {
        let source = sample()
        _ = try source.addComment(index: 0, oldSide: false, first: 4, last: 4, text: "Mine")
        let viewModel = await model(source)
        await viewModel.reviewWithAgent()
        source.answerReview([
            FakeChanges.finding("F1", "Sources/Sync/SyncEngine.swift", 4, severity: .high),
            FakeChanges.finding("F2", "Sources/Sync/SyncEngine.swift", 2, 3, severity: .low),
            FakeChanges.finding("F3", "Sources/Sync/SyncQueue.swift", 1),
        ])
        await viewModel.refreshAgentReview()

        guard case .answered(let answer) = viewModel.reviewState else {
            Issue.record("not answered: \(String(describing: viewModel.reviewState))")
            return
        }
        #expect(answer.by == "claude-code 2.1.330")
        #expect(viewModel.findingsSummary == "3 findings on All changes: 1 high, 1 medium, 1 low.")
        #expect(viewModel.pendingFindings == ["Sources/Sync/SyncEngine.swift": 2, "Sources/Sync/SyncQueue.swift": 1])

        let cards = viewModel.cards(underRow: row(viewModel, newLine: 4))
        #expect(cards?.findings.map(\.finding.id) == ["F1"])
        #expect(cards?.comments.map(\.comment.id) == ["c1"])
        #expect(viewModel.cards(underRow: row(viewModel, newLine: 3))?.findings.map(\.finding.id) == ["F2"])
        #expect(viewModel.cards(underRow: row(viewModel, newLine: 2)) == nil)

        // No finding: said so.
        source.answerReview([])
        await viewModel.refreshAgentReview()
        #expect(viewModel.findingsSummary == "No finding on All changes.")
        #expect(viewModel.cards(underRow: row(viewModel, newLine: 3)) == nil)

        // A new answer leaves what the user had not decided on: counted
        // apart, and shown under its lines like the others.
        source.answerReview([
            FakeChanges.finding("F4", "Sources/Sync/SyncQueue.swift", 1, severity: .high),
            FakeChanges.finding("F2", "Sources/Sync/SyncEngine.swift", 2, 3, severity: .low, earlier: true),
        ])
        await viewModel.refreshAgentReview()
        #expect(viewModel.findingsSummary
            == "1 finding on All changes: 1 high. 1 from an earlier review still waits.")
        #expect(viewModel.pendingFindingCount == 2)
        #expect(viewModel.cards(underRow: row(viewModel, newLine: 3))?.findings.map(\.finding.id) == ["F2"])
        source.answerReview([
            FakeChanges.finding("F1", "Sources/Sync/SyncEngine.swift", 4, earlier: true),
            FakeChanges.finding("F2", "Sources/Sync/SyncEngine.swift", 2, 3, earlier: true),
        ], failed: "The range could not be read.")
        await viewModel.refreshAgentReview()
        #expect(viewModel.findingsSummary == "No finding on All changes. 2 from an earlier review still wait.")
    }

    /// Keep makes a finding a private draft of the user's, which says
    /// where it comes from; Dismiss takes it out of the code and the
    /// list, and Show dismissed brings it back with Restore.
    @Test func aFindingIsKeptOrDismissed() async {
        let source = sample()
        source.answerReview([
            FakeChanges.finding("F1", "Sources/Sync/SyncEngine.swift", 4, text: "flush() is called twice."),
            FakeChanges.finding("F2", "Sources/Sync/SyncEngine.swift", 2),
            FakeChanges.finding("F3", "Sources/Sync/SyncQueue.swift", 1),
        ])
        let viewModel = await model(source)
        // Two pending in the file: the one on the selected lines is in hand.
        #expect(viewModel.findingInHand == nil)
        viewModel.pressLine(row: row(viewModel, newLine: 4))
        viewModel.releaseLine()
        #expect(viewModel.findingInHand?.finding.id == "F1")
        #expect(viewModel.hintStrip.contains(.keepFinding) && viewModel.hintStrip.contains(.dismissFinding))

        await viewModel.keepFindingInHand()
        #expect(source.comments.map(\.text) == ["flush() is called twice."])
        #expect(source.comments[0].from == "claude-code 2.1.330")
        let cards = viewModel.cards(underRow: row(viewModel, newLine: 4))
        #expect(cards?.findings.isEmpty == true)
        #expect(cards?.comments.map(\.comment.id) == ["c1"])
        #expect(viewModel.openComments == ["Sources/Sync/SyncEngine.swift": 1])
        #expect(viewModel.pendingFindingCount == 2)

        // The file's only pending finding is in hand without a selection.
        viewModel.clearSelection()
        #expect(viewModel.findingInHand?.finding.id == "F2")
        await viewModel.dismissFindingInHand()
        #expect(viewModel.cards(underRow: row(viewModel, newLine: 2)) == nil)
        #expect(viewModel.dismissedFindingCount == 1)
        #expect(viewModel.pendingFindings == ["Sources/Sync/SyncQueue.swift": 1])

        viewModel.showsDismissedFindings = true
        let dismissed = viewModel.cards(underRow: row(viewModel, newLine: 2))?.findings
        #expect(dismissed?.map(\.finding.state) == [.dismissed])
        await viewModel.restore(source.review.findings[1])
        #expect(viewModel.cards(underRow: row(viewModel, newLine: 2))?.findings.map(\.finding.state) == [.pending])

        await viewModel.dismissPendingFindings()
        #expect(viewModel.pendingFindingCount == 0)
        #expect(viewModel.dismissedFindingCount == 2)
    }

    /// The inspector lists comments and findings together, in reading
    /// order; the chips narrow it, and the next and previous keys walk
    /// it, across files.
    @Test func commentsAndFindingsAreOneList() async throws {
        let source = sample()
        _ = try source.addComment(index: 1, oldSide: false, first: 3, last: 3, text: "In the queue")
        _ = try source.addComment(index: 0, oldSide: false, first: 5, last: 5, text: "Done already")
        try source.setCommentDone(id: "c2", done: true)
        source.answerReview([
            FakeChanges.finding("F1", "Sources/Sync/SyncQueue.swift", 1),
            FakeChanges.finding("F2", "Sources/Sync/SyncEngine.swift", 4, severity: .high),
            FakeChanges.finding("F9", "Sources/Gone.swift", 1),
        ])
        let viewModel = await model(source)
        #expect(viewModel.reviewItems.map(\.id) == ["F2", "F1", "c1", "F9"])
        #expect(viewModel.reviewItems.map(\.state) == ["pending", "pending", "draft", "not in this range"])
        #expect(viewModel.reviewItems.map(\.label).first == "SyncEngine.swift:4")
        #expect((viewModel.mineCount, viewModel.pendingFindingCount, viewModel.doneCommentCount) == (1, 3, 1))

        viewModel.itemFilter = .mine
        #expect(viewModel.reviewItems.map(\.id) == ["c1"])
        viewModel.itemFilter = .findings
        #expect(viewModel.reviewItems.map(\.id) == ["F2", "F1", "F9"])
        viewModel.itemFilter = .done
        #expect(viewModel.reviewItems.map(\.id) == ["c2"])
        viewModel.itemFilter = .all

        #expect(viewModel.canStepItems && viewModel.hintStrip.contains(.nextItem))
        await viewModel.stepItem(forward: true)
        #expect(viewModel.itemShown == "F2")
        #expect(viewModel.scrollTarget == row(viewModel, newLine: 4))
        await viewModel.stepItem(forward: true)
        #expect(viewModel.itemShown == "F1")
        #expect(viewModel.selected?.path == "Sources/Sync/SyncQueue.swift")
        #expect(viewModel.scrollTarget == row(viewModel, newLine: 1))
        // Gone to: in hand, though the file has no other.
        #expect(viewModel.findingInHand?.finding.id == "F1")
        await viewModel.stepItem(forward: true)
        #expect(viewModel.itemShown == "c1")
        // Around the end, past the one whose file is not in the range.
        await viewModel.stepItem(forward: true)
        #expect(viewModel.itemShown == "F2")
        #expect(viewModel.selected?.path == "Sources/Sync/SyncEngine.swift")
        await viewModel.stepItem(forward: false)
        #expect(viewModel.itemShown == "c1")

        // A finding kept while it is the one shown: the list goes on
        // from the comment it became.
        await viewModel.stepItem(forward: true)
        #expect(viewModel.itemShown == "F2")
        await viewModel.keep(source.review.findings[1])
        #expect(viewModel.itemShown == "c3")
        #expect(viewModel.reviewItems.map(\.id) == ["c3", "F1", "c1", "F9"])
    }

    /// A review of an earlier branch says so, a finding whose lines
    /// changed is marked, a failure shows the agent's words, and the
    /// last review stays while another is asked.
    @Test func aStaleOrFailedReviewSaysSo() async {
        let source = sample()
        source.answerReview([FakeChanges.finding("F1", "Sources/Sync/SyncEngine.swift", 4)], stale: true)
        source.outdatedFindings = ["F1"]
        let viewModel = await model(source)
        guard case .stale = viewModel.reviewState else {
            Issue.record("not stale: \(String(describing: viewModel.reviewState))")
            return
        }
        #expect(viewModel.cards(underRow: row(viewModel, newLine: 4))?.findings.first?.outdated == true)

        // Asked again: the last findings stay until the answer.
        await viewModel.reviewWithAgent()
        #expect(viewModel.reviewIsAsked)
        #expect(viewModel.pendingFindingCount == 1)

        source.answerReview([], failed: "The range could not be read.")
        await viewModel.refreshAgentReview()
        guard case .failed(let answer) = viewModel.reviewState else {
            Issue.record("not failed: \(String(describing: viewModel.reviewState))")
            return
        }
        #expect(answer.text == "The range could not be read.")
        #expect(viewModel.pendingFindingCount == 0)

        // An ask that cannot be kept says why.
        source.failure = ScryError.Failed(message: "The ask could not be kept: disk full")
        await viewModel.reviewWithAgent()
        #expect(viewModel.reviewError == "The ask could not be kept: disk full")
    }

    /// A noise file with a pending finding is never hidden, and says
    /// why it stays; dismissed, it is hidden again.
    @Test func aFileWithAFindingIsNeverHiddenAsNoise() async {
        let source = sample()
        source.answerReview([FakeChanges.finding("F1", "Podfile.lock", 1)])
        let viewModel = await model(source)
        viewModel.toggleNoise()
        #expect(viewModel.listed.map(\.name) == ["SyncEngine.swift", "SyncQueue.swift", "Podfile.lock"])
        #expect(viewModel.noiseReason(viewModel.files[2]) == "lock file · kept: it has a finding")
        await viewModel.dismiss(source.review.findings[0])
        #expect(viewModel.listed.map(\.name) == ["SyncEngine.swift", "SyncQueue.swift"])
    }

    /// Outside a review, or with Explain off in Settings, there is no
    /// agent review.
    @Test func thereIsNoAgentReviewOutsideAReview() async {
        let source = sample()
        source.keepsCommentsHere = false
        let viewModel = await model(source)
        #expect(!viewModel.canReviewWithAgent)
        #expect(viewModel.reviewState == nil)
        await viewModel.reviewWithAgent()
        #expect(source.reviewAsks.isEmpty)

        let off = UserDefaults.isolated
        off.set(false, forKey: InspectorViewModel.explainKey)
        let other = sample()
        let quiet = await model(other, defaults: off)
        #expect(!quiet.canReviewWithAgent && quiet.reviewState == nil)
        #expect(quiet.canComment)
    }

    /// ⇧⌥⌘↓ and ⇧⌥⌘↑ walk the list; without shift the keys are the next
    /// and previous change's, and are left to them.
    @Test func theStepKeysCountEveryModifier() {
        typealias Keys = ItemStepKeys.MonitorView
        #expect(Keys.direction(keyCode: 125, modifiers: [.shift, .option, .command, .numericPad, .function]) == true)
        #expect(Keys.direction(keyCode: 126, modifiers: [.shift, .option, .command]) == false)
        #expect(Keys.direction(keyCode: 125, modifiers: [.option, .command]) == nil)
        #expect(Keys.direction(keyCode: 125, modifiers: [.shift, .option, .command, .control]) == nil)
        #expect(Keys.direction(keyCode: 124, modifiers: [.shift, .option, .command]) == nil)
    }
}
