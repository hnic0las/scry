import Foundation
import Testing
@testable import Scry

/// What the sheet reads in a test: a queue and pages in memory.
final class FakePulls: @unchecked Sendable {
    var queue: PullQueue
    var pages: [UInt32: PullPage] = [:]
    var failure: ScryError?
    private(set) var pagesAsked: [UInt32] = []
    private(set) var queuesAsked = 0

    init(rows: [PullRow], total: UInt32? = nil) {
        queue = PullQueue(repository: "acme/app", viewer: "me", pulls: rows, total: total ?? UInt32(rows.count))
        for row in rows { pages[row.number] = Self.page(row) }
    }

    static func row(
        _ number: UInt32, _ title: String, by author: String, why: PullWhy, draft: Bool = false
    ) -> PullRow {
        PullRow(
            number: number, title: title, author: author, draft: draft, age: "3 d", base: "main",
            head: "feature/\(number)", added: 12, removed: 3, files: 2, commits: 2, decision: .required,
            checks: .passed, why: why
        )
    }

    static func page(_ row: PullRow, threads: UInt32 = 0, open: UInt32 = 0) -> PullPage {
        PullPage(
            row: row, state: .open, body: "What it does.", url: "https://github.com/acme/app/pull/\(row.number)",
            labels: [], reviewers: [], checks: [], remarks: [], threads: threads, openThreads: open
        )
    }

    var reader: PullRequestsViewModel.Reader {
        PullRequestsViewModel.Reader(
            queue: { [self] _ in
                queuesAsked += 1
                if let failure { throw failure }
                return queue
            },
            page: { [self] _, number in
                pagesAsked.append(number)
                guard let page = pages[number] else {
                    throw ScryError.Refused(message: "Pull request #\(number) was not found in acme/app.")
                }
                return page
            }
        )
    }
}

/// The sheet of a repository's pull requests: the queue's groups, the
/// page of the one selected, and what Review does.
@MainActor
struct PullRequestsTests {
    private func sample() -> FakePulls {
        FakePulls(rows: [
            FakePulls.row(428, "Migrate settings storage", by: "sam", why: .reviewRequested),
            FakePulls.row(433, "Fix crash on an empty project", by: "priya", why: .reviewRequested),
            FakePulls.row(431, "Retry failed uploads", by: "me", why: .mine, draft: true),
            FakePulls.row(425, "Bump NetworkKit", by: "dependabot", why: .other),
        ])
    }

    /// Opening the sheet reads the queue, grouped by why each pull
    /// request concerns the user, and the page of the first one.
    @Test func theQueueIsGroupedAndTheFirstPullRequestShown() async {
        let pulls = sample()
        let viewModel = PullRequestsViewModel(root: "/r/app", reader: pulls.reader) { _ in nil }
        #expect(viewModel.repository == "app")

        await viewModel.load()

        #expect(viewModel.repository == "acme/app")
        #expect(viewModel.sections.map(\.title) == ["Needs my review", "My pull requests", "Others"])
        #expect(viewModel.sections.map { $0.rows.map(\.number) } == [[428, 433], [431], [425]])
        #expect(viewModel.selection == 428)
        #expect(viewModel.page?.row.number == 428)
        #expect(viewModel.canOpen && viewModel.moreText == nil)
    }

    /// The filter narrows the list by title, author or number, and an
    /// empty group is left out.
    @Test func theFilterNarrowsTheList() async {
        let pulls = sample()
        let viewModel = PullRequestsViewModel(root: "/r/app", reader: pulls.reader) { _ in nil }
        await viewModel.load()

        viewModel.filter = "Priya"
        #expect(viewModel.sections.map { $0.rows.map(\.number) } == [[433]])
        viewModel.filter = "#43"
        #expect(viewModel.sections.map { $0.rows.map(\.number) } == [[433], [431]])
        viewModel.filter = "retry uploads"
        #expect(viewModel.sections.map(\.title) == ["My pull requests"])
        viewModel.filter = "nothing like it"
        #expect(viewModel.sections.isEmpty && viewModel.numberAsked == nil)
    }

    /// A number that is not listed (not among the last changed, merged
    /// or closed) can be read all the same.
    @Test func aNumberNotListedCanBeRead() async {
        let pulls = sample()
        let merged = FakePulls.row(419, "Localise onboarding in German", by: "alex", why: .other)
        pulls.pages[419] = FakePulls.page(merged)
        let viewModel = PullRequestsViewModel(root: "/r/app", reader: pulls.reader) { _ in nil }
        await viewModel.load()

        viewModel.filter = "#428"
        #expect(viewModel.numberAsked == nil)
        viewModel.filter = " 419 "
        #expect(viewModel.sections.isEmpty && viewModel.numberAsked == 419)

        await viewModel.select(419)
        #expect(viewModel.selectedRow?.title == "Localise onboarding in German")
        #expect(viewModel.canOpen)
    }

    /// Another row shows its page; one that cannot be read says why and
    /// can still be opened.
    @Test func aPullRequestIsReadWhenSelected() async {
        let pulls = sample()
        pulls.pages[431] = FakePulls.page(pulls.queue.pulls[2], threads: 3, open: 2)
        pulls.pages[425] = nil
        let viewModel = PullRequestsViewModel(root: "/r/app", reader: pulls.reader) { _ in nil }
        await viewModel.load()

        await viewModel.select(431)
        #expect(viewModel.page?.row.number == 431)
        #expect(viewModel.page.flatMap(PullRequestsViewModel.threads) == "3 threads, 2 open")
        // The same row again asks nothing.
        await viewModel.select(431)
        #expect(pulls.pagesAsked == [428, 431])

        await viewModel.select(425)
        #expect(viewModel.page == nil)
        #expect(viewModel.pageError == "Pull request #425 was not found in acme/app.")
        // The queue's row still heads the page.
        #expect(viewModel.selectedRow?.number == 425)
    }

    /// The sheet opened from a review stays on its pull request, and
    /// reading the queue again keeps the selection.
    @Test func theSelectionIsKeptWhenTheQueueIsReadAgain() async {
        let pulls = sample()
        let viewModel = PullRequestsViewModel(root: "/r/app", selection: 431, reader: pulls.reader) { _ in nil }
        await viewModel.load()
        #expect(viewModel.selection == 431)

        pulls.queue.pulls.removeAll { $0.number == 431 }
        await viewModel.load()
        #expect(pulls.queuesAsked == 2)
        #expect(viewModel.selection == 428)
    }

    /// Review opens the selected pull request; what stops it is said in
    /// the sheet, which stays.
    @Test func reviewOpensTheSelectedPullRequestOrSaysWhy() async {
        let pulls = sample()
        var asked: [UInt32] = []
        var failure: String? = "git could not fetch pull request #428 from origin: no network"
        let viewModel = PullRequestsViewModel(root: "/r/app", reader: pulls.reader) { number in
            asked.append(number)
            return failure
        }
        await viewModel.load()

        await viewModel.confirm()
        #expect(asked == [428])
        #expect(viewModel.openError == failure)
        #expect(!viewModel.opening)

        failure = nil
        await viewModel.confirm()
        #expect(asked == [428, 428])
        #expect(viewModel.openError == nil)
    }

    /// A repository that is not on GitHub, or `gh` missing, shows why
    /// and nothing to open.
    @Test func whatStopsTheQueueIsSaid() async {
        let pulls = sample()
        pulls.failure = ScryError.Refused(message: "This repository has no remote on GitHub.")
        let viewModel = PullRequestsViewModel(root: "/r/app", reader: pulls.reader) { _ in nil }

        await viewModel.load()

        #expect(viewModel.error == "This repository has no remote on GitHub.")
        #expect(viewModel.queue == nil && !viewModel.canOpen && viewModel.sections.isEmpty)

        // Refresh, once signed in.
        pulls.failure = nil
        await viewModel.load()
        #expect(viewModel.error == nil && viewModel.selection == 428)
    }

    @Test func theWordsOfAPullRequest() {
        let row = FakePulls.row(7, "Greet by name", by: "sam", why: .other)
        #expect(PullRequestsViewModel.sentence(row) == "sam wants to merge 2 commits into main from feature/7")
        #expect(PullRequestsViewModel.threads(FakePulls.page(row)) == nil)
        #expect(PullRequestsViewModel.threads(FakePulls.page(row, threads: 1)) == "1 thread, resolved")
        let checks = [
            PullCheck(name: "build", state: .passed, url: ""), PullCheck(name: "test", state: .failed, url: ""),
            PullCheck(name: "lint", state: .pending, url: ""), PullCheck(name: "docs", state: .passed, url: ""),
        ]
        #expect(PullRequestsViewModel.checks(checks) == "1 failed, 1 running, 2 passed")
        let more = FakePulls(rows: [row], total: 73)
        let viewModel = PullRequestsViewModel(root: "/r/app", reader: more.reader) { _ in nil }
        #expect(viewModel.moreText == nil)
    }

    /// What bots write in HTML reads as text; Markdown and code stay.
    @Test @MainActor func aDescriptionReadsWithoutItsHTML() {
        let body = """
        <!-- template -->
        Bumps [go-tuf](https://github.com/x/go-tuf) from 2.4.2 to 2.5.0.\r
        <details>
        <summary>Release notes</summary>
        <ul>
        <li><strong>Go 1.27 minimum</strong> (up from Go 1.25).</li>
        <li><code>Sign</code> rejects a &lt;nil&gt; key &amp; more</li>
        </ul>
        </details>



        Uses `Array<Int>` still.
        [//]: # (dependabot-automerge-start)
        """
        let read = MarkdownText.flat(body)
        #expect(String(read.characters) == """
        Bumps go-tuf from 2.4.2 to 2.5.0.
        Release notes
        • Go 1.27 minimum (up from Go 1.25).
        • Sign rejects a <nil> key & more
        Uses Array<Int> still.
        """)
        // The link and the code keep what they are.
        let link = read.runs.first { $0.link != nil }
        #expect(link.map { String(read[$0.range].characters) } == "go-tuf")
        #expect(link?.link == URL(string: "https://github.com/x/go-tuf"))
        #expect(read.runs.contains { $0.inlinePresentationIntent == .code && String(read[$0.range].characters) == "Array<Int>" })
    }

    /// GitHub lists the fifty changed last: the sheet says how many
    /// more are open.
    @Test func aLongQueueSaysWhatItLeavesOut() async {
        let pulls = FakePulls(rows: [FakePulls.row(7, "Greet by name", by: "sam", why: .other)], total: 73)
        let viewModel = PullRequestsViewModel(root: "/r/app", reader: pulls.reader) { _ in nil }
        await viewModel.load()
        #expect(viewModel.moreText == "Showing the 1 changed last of 73 open.")
    }

    // MARK: Threads in the code

    private func thread(
        _ id: String, _ path: String, lines: ClosedRange<UInt32>, resolved: Bool = false, replies: Int = 0
    ) -> ReviewThread {
        ReviewThread(
            id: id, path: path, oldSide: false, first: lines.lowerBound, last: lines.upperBound,
            on: lines.map { "line \($0)" }, resolved: resolved, canReply: true, canResolve: true,
            comments: (0...replies).map {
                ThreadComment(author: $0 == 0 ? "alex" : "sam", text: "Said \($0)", age: "2 d", url: "https://t/\(id)")
            }
        )
    }

    private func changes(_ threads: [ReviewThread]) async -> (ChangesViewModel, FakeChanges) {
        let source = FakeChanges(files: [
            FakeChanges.file(0, "Sources/Sync/SyncEngine.swift", group: nil),
            FakeChanges.file(1, "Sources/Sync/SyncQueue.swift", group: nil),
        ])
        source.grouped = false
        source.keepsCommentsHere = true
        for index in 0..<2 { source.diffs[UInt32(index)] = FakeChanges.added(lines: 6, addedAt: [2]) }
        source.threads = threads
        let viewModel = ChangesViewModel(source: source, defaults: .isolated)
        viewModel.pollsExplanations = false
        await viewModel.load()
        return (viewModel, source)
    }

    private func row(_ viewModel: ChangesViewModel, newLine line: UInt32) -> Int {
        viewModel.diff?.unified.firstIndex { $0.new == line } ?? -1
    }

    /// A pull request's threads show under their last line, after the
    /// user's own comments; they count in the file list and the
    /// inspector, where the resolved ones wait behind their chip.
    @Test func threadsShowUnderTheirLines() async {
        let (viewModel, source) = await changes([
            thread("T1", "Sources/Sync/SyncEngine.swift", lines: 3...4, replies: 2),
            thread("T2", "Sources/Sync/SyncEngine.swift", lines: 5...5, resolved: true),
            thread("T3", "Sources/Sync/SyncQueue.swift", lines: 1...1),
            thread("T4", "Sources/Gone.swift", lines: 1...1),
        ])
        _ = try? source.addComment(index: 0, oldSide: false, first: 4, last: 4, text: "Mine")
        await viewModel.load()

        #expect(viewModel.fileThreads.map(\.thread.id) == ["T1", "T2"])
        let cards = viewModel.cards(underRow: row(viewModel, newLine: 4))
        #expect(cards?.threads.map(\.thread.id) == ["T1"])
        #expect(cards?.comments.map(\.comment.id) == ["c1"])
        #expect(viewModel.cards(underRow: row(viewModel, newLine: 3)) == nil)
        #expect(viewModel.openThreads == [
            "Sources/Sync/SyncEngine.swift": 1, "Sources/Sync/SyncQueue.swift": 1, "Sources/Gone.swift": 1,
        ])
        #expect(viewModel.openThreadCount == 3)

        // What waits: the comment, and the threads not resolved.
        #expect(viewModel.reviewItems.map(\.id) == ["T1", "c1", "T3", "T4"])
        #expect(viewModel.reviewItems.map(\.state) == ["2 replies", "draft", "open", "not in this range"])
        viewModel.itemFilter = .mine
        #expect(viewModel.reviewItems.map(\.id) == ["c1"])
        #expect(viewModel.myOpenThreadCount == 0)
        viewModel.itemFilter = .threads
        #expect(viewModel.reviewItems.map(\.id) == ["T1", "T2", "T3", "T4"])
        #expect(viewModel.reviewItems[1].state == "resolved")
    }

    /// A thread the user started on GitHub, outside Scry, is theirs:
    /// it is listed under Mine with their private comments.
    @Test func aThreadStartedOnGitHubIsTheUsers() async {
        var mine = thread("T1", "Sources/Sync/SyncEngine.swift", lines: 3...3)
        mine.comments[0].mine = true
        mine.comments[0].pending = true
        var answered = thread("T2", "Sources/Sync/SyncQueue.swift", lines: 2...2, replies: 1)
        answered.comments[1].mine = true
        let (viewModel, _) = await changes([mine, answered])

        #expect(viewModel.myOpenThreadCount == 1)
        viewModel.itemFilter = .mine
        // A reply does not make someone else's thread the user's.
        #expect(viewModel.reviewItems.map(\.id) == ["T1"])
    }

    private final class Ticks: @unchecked Sendable {
        var seconds: TimeInterval = 1_000
    }

    /// Ask Claude on a thread: its opinion waits, comes with a verdict,
    /// and stays while it is asked again; then a plan, which waits for
    /// the user in their session and says where it stands.
    @Test func anOpinionThenAPlanAreAskedAboutAThread() async {
        let source = FakeChanges(files: [FakeChanges.file(0, "Sources/Sync/SyncEngine.swift", group: nil)])
        source.grouped = false
        source.keepsCommentsHere = true
        source.diffs[0] = FakeChanges.added(lines: 6, addedAt: [2])
        source.threads = [thread("T1", "Sources/Sync/SyncEngine.swift", lines: 3...3)]
        source.askTime = 1_000_000
        let clock = Ticks()
        let viewModel = ChangesViewModel(
            source: source, defaults: .isolated, now: { Date(timeIntervalSince1970: clock.seconds) }
        )
        viewModel.pollsExplanations = false
        await viewModel.load()
        await viewModel.refreshAdvice()
        #expect(viewModel.canAskAdvice)
        #expect(viewModel.adviceShown("T1", plan: false) == nil)

        await viewModel.askOpinion("T1")
        #expect(source.adviceAsks.map(\.subject) == ["T1"])
        #expect(viewModel.adviceShown("T1", plan: false) == .waiting(seconds: 0))
        #expect(viewModel.adviceIsAsked("T1", plan: false) && !viewModel.adviceIsAsked("T1", plan: true))
        clock.seconds += 42
        await viewModel.refreshAdvice()
        #expect(viewModel.adviceShown("T1", plan: false) == .waiting(seconds: 42))
        // Nobody watching: the ask is queued; watched too long: no answer.
        source.advised.watching = false
        await viewModel.refreshAdvice()
        #expect(viewModel.adviceShown("T1", plan: false) == .noSession)
        // Ten minutes for an opinion and thirty for a plan, as long as
        // the ask is told to a session: after that no answer comes, with
        // a session watching or not.
        #expect(ChangesViewModel.opinionPatience == 600 && ChangesViewModel.planPatience == 1_800)
        clock.seconds += ChangesViewModel.opinionPatience - 43
        await viewModel.refreshAdvice()
        #expect(viewModel.adviceShown("T1", plan: false) == .noSession)
        clock.seconds += 1
        await viewModel.refreshAdvice()
        #expect(viewModel.adviceShown("T1", plan: false) == .noAnswer)
        source.advised.watching = true
        await viewModel.refreshAdvice()
        #expect(viewModel.adviceShown("T1", plan: false) == .noAnswer)

        source.answerAdvice("T1", plan: false, text: "It holds in part.", verdict: .partly)
        await viewModel.refreshAdvice()
        guard case .answered(let opinion) = viewModel.adviceShown("T1", plan: false) else {
            Issue.record("no opinion")
            return
        }
        #expect(opinion.verdict == .partly)
        #expect(AdviceBlock.word(opinion) == "Agrees in part")
        #expect(AdviceBlock.note(plan: false, standing: nil) == "Only you see it")
        // Asked again, the last opinion stays under the wait.
        await viewModel.askOpinion("T1")
        #expect(viewModel.adviceEarlier("T1", plan: false)?.text == "It holds in part.")
        await viewModel.cancelAdvice("T1", plan: false)
        #expect(viewModel.adviceShown("T1", plan: false) == .answered(opinion))

        // The plan.
        source.askTime = UInt64(clock.seconds * 1000)
        await viewModel.askPlan("T1")
        #expect(source.adviceAsks.last?.plan == true)
        #expect(viewModel.adviceShown("T1", plan: true) == .waiting(seconds: 0))
        #expect(viewModel.planNote == nil)
        source.answerAdvice("T1", plan: true, text: "1. Move it.", standing: .proposed)
        await viewModel.refreshAdvice()
        guard case .answered(let plan) = viewModel.adviceShown("T1", plan: true) else {
            Issue.record("no plan")
            return
        }
        #expect(AdviceBlock.word(plan) == "Waits for you")
        #expect(viewModel.planNote == "A plan waits for you in Claude Code")
        source.answerAdvice("T1", plan: true, text: "1. Move it.", standing: .done)
        await viewModel.refreshAdvice()
        #expect(viewModel.planNote == nil)
        #expect(AdviceBlock.note(plan: true, standing: .done) == "Carried out in Claude Code.")

        // Removed, each apart.
        await viewModel.forgetAdvice("T1", plan: true)
        #expect(viewModel.adviceShown("T1", plan: true) == nil)
        #expect(viewModel.adviceShown("T1", plan: false) != nil)

        // A refusal shows under the comment it is about.
        source.refusal = ScryError.Refused(message: "This comment is no longer in the review.")
        await viewModel.askPlan("T1")
        #expect(viewModel.adviceError?.subject == "T1")
        #expect(viewModel.adviceError?.message == "This comment is no longer in the review.")

        // With Explain off in Settings, nothing is asked or shown.
        let defaults = UserDefaults.isolated
        defaults.set(false, forKey: InspectorViewModel.explainKey)
        let quiet = ChangesViewModel(source: source, defaults: defaults)
        quiet.pollsExplanations = false
        await quiet.load()
        await quiet.refreshAdvice()
        #expect(!quiet.canAskAdvice && quiet.advice.isEmpty)
    }

    /// A resolved thread is one line until it is unfolded, by Show or
    /// by going to it from the inspector.
    @Test func aResolvedThreadIsFoldedUntilAsked() async {
        let (viewModel, _) = await changes([
            thread("T1", "Sources/Sync/SyncEngine.swift", lines: 3...3),
            thread("T2", "Sources/Sync/SyncQueue.swift", lines: 2...2, resolved: true),
        ])
        let (open, resolved) = (viewModel.reviewThreads[0], viewModel.reviewThreads[1])
        #expect(!viewModel.isFolded(open) && viewModel.isFolded(resolved))

        viewModel.toggleFold(resolved)
        #expect(!viewModel.isFolded(resolved))
        viewModel.toggleFold(resolved)
        #expect(viewModel.isFolded(resolved))

        // From the inspector: its file opens, and it shows whole.
        await viewModel.show(resolved)
        #expect(viewModel.selected?.path == "Sources/Sync/SyncQueue.swift")
        #expect(viewModel.fileThreads.map(\.thread.id) == ["T2"])
        #expect(!viewModel.isFolded(resolved))
        #expect(viewModel.itemShown == "T2")
    }

    /// A change that is no pull request has no thread, and nothing
    /// under its rows.
    @Test func outsideAPullRequestNothingShows() async {
        let (viewModel, _) = await changes([])
        #expect(viewModel.reviewThreads.isEmpty && viewModel.fileThreads.isEmpty)
        #expect(viewModel.cards(underRow: row(viewModel, newLine: 2)) == nil)
        #expect(viewModel.reviewItems.isEmpty)
    }

    // MARK: Writing to GitHub

    private func reviewed(mine: Bool = false, pending: PendingReview? = nil) -> ReviewedPull {
        ReviewedPull(
            number: 7, title: "Greet by name", url: "https://github.com/acme/app/pull/7", threads: 0,
            openThreads: 0, viewer: "me", mine: mine, pending: pending
        )
    }

    /// Submit Review… shows the comments not done, each with where it
    /// lands, all included; Post sends the verdict, the text and those
    /// left in, which then are threads and no longer drafts.
    @Test func aReviewIsPostedWithTheCommentsLeftIn() async throws {
        let (viewModel, source) = await changes([])
        viewModel.pullForTests = reviewed()
        for (line, text) in [(2, "On the lines"), (4, "In the text"), (5, "Not this one"), (6, "Done")] {
            _ = try? source.addComment(index: 0, oldSide: false, first: UInt32(line), last: UInt32(line), text: text)
        }
        try? source.setCommentDone(id: "c4", done: true)
        source.inText = ["c2"]
        source.threadsAfterReview = [
            thread("T-c1", "Sources/Sync/SyncEngine.swift", lines: 2...2),
            thread("T-c2", "Sources/Sync/SyncEngine.swift", lines: 4...4),
        ]
        await viewModel.load()

        viewModel.startSubmit()
        let submit = try #require(viewModel.submit)
        await submit.load()
        #expect(submit.drafts.map(\.comment.id) == ["c1", "c2", "c3"])
        #expect(submit.included == ["c1", "c2", "c3"])
        #expect(submit.verdicts == [.comment, .approve, .requestChanges])
        #expect(ReviewSubmitViewModel.landing(submit.drafts[0]) == "on line 2")
        #expect(ReviewSubmitViewModel.landing(submit.drafts[1]).hasPrefix("in the review’s text"))
        #expect(ReviewSubmitViewModel.label(submit.drafts[0]) == "SyncEngine.swift:2")

        submit.toggle(submit.drafts[2])
        submit.verdict = .requestChanges
        submit.body = "Two things."
        #expect(submit.summary == "Request Changes with your text, 1 comment on lines and 1 in the text.")
        #expect(submit.canPost)

        await submit.post()

        #expect(source.reviewsPosted.count == 1)
        #expect(source.reviewsPosted[0].verdict == .requestChanges)
        #expect(source.reviewsPosted[0].body == "Two things.")
        #expect(source.reviewsPosted[0].comments == ["c1", "c2"])
        #expect(!source.reviewsPosted[0].inText)
        // The sheet is gone, and what GitHub now has was read again.
        #expect(viewModel.submit == nil)
        #expect(viewModel.reviewComments.map(\.id) == ["c3", "c4"])
        #expect(viewModel.reviewThreads.map(\.id) == ["T-c1", "T-c2"])
    }

    /// An approval may say nothing; a comment must. What GitHub refuses
    /// is said in the sheet, which stays with everything in it.
    @Test func whatCannotBePostedStaysInTheSheet() async throws {
        let (viewModel, source) = await changes([])
        viewModel.pullForTests = reviewed()
        viewModel.startSubmit()
        let submit = try #require(viewModel.submit)
        await submit.load()

        #expect(!submit.canPost)
        #expect(submit.summary == "Comment.")
        submit.verdict = .approve
        #expect(submit.canPost)

        source.refusal = ScryError.Refused(message: "GitHub could not be read: no network")
        await submit.post()
        #expect(submit.error == "GitHub could not be read: no network")
        #expect(viewModel.submit === submit && !submit.sending)
        #expect(source.reviewsPosted.isEmpty)

        viewModel.cancelSubmit()
        #expect(viewModel.submit == nil)
    }

    /// While a review is being posted, Cancel does nothing and no second
    /// sheet opens: the same drafts are not posted twice.
    @Test func aReviewBeingPostedIsNotPostedTwice() async throws {
        let (viewModel, source) = await changes([])
        viewModel.pullForTests = reviewed()
        _ = try? source.addComment(index: 0, oldSide: false, first: 2, last: 2, text: "Once")
        await viewModel.load()
        viewModel.startSubmit()
        let submit = try #require(viewModel.submit)
        await submit.load()

        let held = DispatchSemaphore(value: 0)
        source.posting = held
        let post = Task { await submit.post() }
        while !submit.sending { await Task.yield() }
        viewModel.cancelSubmit()
        #expect(viewModel.submit === submit)
        viewModel.startSubmit()
        #expect(viewModel.submit === submit)
        // A second Post while the first is on its way is not sent.
        await submit.post()
        source.posting = nil
        held.signal()
        await post.value

        #expect(source.reviewsPosted.count == 1)
        #expect(viewModel.submit == nil)

        // With the sheet open and nothing sent, Submit Review… opens no
        // other.
        viewModel.startSubmit()
        let open = viewModel.submit
        viewModel.startSubmit()
        #expect(viewModel.submit === open)
    }

    /// GitHub refuses a whole review for one comment whose lines it
    /// does not find: the sheet then offers to put them all in the text.
    @Test func aRefusedReviewCanGoWithItsCommentsInItsText() async throws {
        let (viewModel, source) = await changes([])
        viewModel.pullForTests = reviewed()
        for line in [2, 4] {
            _ = try? source.addComment(index: 0, oldSide: false, first: UInt32(line), last: UInt32(line), text: "x")
        }
        await viewModel.load()
        viewModel.startSubmit()
        let submit = try #require(viewModel.submit)
        await submit.load()
        #expect(!submit.offersInText)

        source.refusal = ScryError.Refused(message: "GitHub did not take the review: Line could not be resolved")
        await submit.post()
        #expect(submit.offersInText && !submit.allInText)
        #expect(submit.summary == "Comment with 2 comments on lines.")

        submit.allInText = true
        #expect(submit.summary == "Comment with 2 in the text.")
        source.refusal = nil
        await submit.post()
        #expect(source.reviewsPosted.map(\.inText) == [true])
        #expect(viewModel.submit == nil)
    }

    /// A refusal of a review with no comment on lines offers nothing.
    @Test func aRefusedReviewWithNothingOnLinesOffersNothing() async throws {
        let (viewModel, source) = await changes([])
        viewModel.pullForTests = reviewed()
        _ = try? source.addComment(index: 0, oldSide: false, first: 2, last: 2, text: "x")
        source.inText = ["c1"]
        await viewModel.load()
        viewModel.startSubmit()
        let submit = try #require(viewModel.submit)
        await submit.load()
        source.refusal = ScryError.Refused(message: "no network")
        await submit.post()
        #expect(submit.error == "no network" && !submit.offersInText)
    }

    /// A posted comment Scry could not remove from the drafts is said
    /// before the sheet closes: posted again, it would be there twice.
    @Test func aPostedCommentLeftAmongTheDraftsIsSaid() async throws {
        let (viewModel, source) = await changes([])
        viewModel.pullForTests = reviewed()
        _ = try? source.addComment(index: 0, oldSide: false, first: 2, last: 2, text: "x")
        await viewModel.load()
        viewModel.startSubmit()
        let submit = try #require(viewModel.submit)
        await submit.load()
        source.leftAfterReview = 1

        await submit.post()
        #expect(viewModel.submit === submit && submit.taken && !submit.canPost)
        #expect(submit.afterPosting == "The review is on GitHub. 1 comment it carried is still among your drafts: Scry could not remove them. Delete them, or mark them done, so they are not posted twice.")
        #expect(ReviewSubmitViewModel.leftNote(3).contains("3 comments it carried are still"))
        await submit.post()
        #expect(source.reviewsPosted.count == 1)

        await submit.close()
        #expect(viewModel.submit == nil)
    }

    /// A review of the user's that waits on GitHub, not submitted: Scry
    /// says so, and neither a review nor a reply is written.
    @Test func aReviewWaitingOnGitHubStopsPosting() async {
        let (viewModel, _) = await changes([thread("T1", "Sources/Sync/SyncEngine.swift", lines: 3...3)])
        let waiting = PendingReview(url: "https://github.com/acme/app/pull/7#pullrequestreview-9", comments: 2)
        viewModel.pullForTests = reviewed(pending: waiting)
        let open = viewModel.reviewThreads[0]

        viewModel.startSubmit()
        #expect(viewModel.submit == nil)
        #expect(open.canReply && !viewModel.canReply(open))
        viewModel.startReply(open)
        #expect(viewModel.reply == nil)
        #expect(ChangesViewModel.pendingNote(waiting).hasPrefix("A review of yours waits on GitHub, not submitted, with 2 comments. "))
        #expect(ChangesViewModel.pendingNote(PendingReview(url: "", comments: 1)).contains("submitted, with 1 comment. "))
        #expect(ChangesViewModel.pendingNote(PendingReview(url: "", comments: 0)).contains("not submitted. Submit"))

        viewModel.pullForTests = reviewed()
        #expect(viewModel.canReply(open))
        viewModel.startReply(open)
        #expect(viewModel.reply?.thread == "T1")
    }

    /// A review GitHub took while the pull request could not be read
    /// again: Scry says the review is there, and reads again in place
    /// when asked. A branch that moved reads the whole review again,
    /// held while a comment is being written.
    @Test func aPostTheScreenDoesNotShowYetIsSaid() async throws {
        let source = FakeChanges(files: [FakeChanges.file(0, "Sources/Sync/SyncEngine.swift", group: nil)])
        source.grouped = false
        source.keepsCommentsHere = true
        source.diffs[0] = FakeChanges.added(lines: 6, addedAt: [2])
        source.threads = [thread("T1", "Sources/Sync/SyncEngine.swift", lines: 3...3)]
        let branch = FakeReview()
        branch.pull = reviewed()
        let review = BranchReviewModel(source: branch, defaults: .isolated)
        var (reads, readable) = (0, true)
        review.reload = {
            reads += 1
            return readable
        }
        let viewModel = ChangesViewModel(source: source, defaults: .isolated, review: review)
        viewModel.pollsExplanations = false
        await viewModel.load()

        source.readRefusal = ScryError.Refused(message: "GitHub could not be read: no network")
        source.threadsAfterReview = [thread("T2", "Sources/Sync/SyncEngine.swift", lines: 4...4)]
        try await post(viewModel)
        #expect(viewModel.postedNote == "The review is on GitHub. Scry could not read the pull request again, so it does not show here yet. Read Again asks GitHub once more.")
        #expect(viewModel.reviewThreads.count == 1)
        // Still not readable: the note stays, and why shows.
        await viewModel.readPullAgain()
        #expect(source.pullReads == 2 && viewModel.postedNote != nil)
        #expect(review.readError == "GitHub could not be read: no network")
        // Read again in place: nothing fetched, nothing rebuilt.
        source.readRefusal = nil
        await viewModel.readPullAgain()
        #expect(viewModel.postedNote == nil && review.readError == nil)
        #expect(viewModel.reviewThreads.map(\.id) == ["T1", "T2"])
        #expect(viewModel.fileThreads.map(\.thread.id) == ["T1", "T2"])
        #expect(reads == 0)

        // A branch that moved: the whole review is read again.
        source.pullReading = .moved
        await viewModel.readPullAgain()
        #expect(reads == 1)
        // Not while a comment is written: held, and read once it is over.
        readable = false
        viewModel.pressLine(row: 0)
        viewModel.releaseLine()
        viewModel.commentSelection()
        #expect(viewModel.composer != nil)
        await viewModel.readPullAgain()
        #expect(reads == 2 && review.readError == nil)
        readable = true
        await review.reloadIfHeld()
        #expect(reads == 3)
    }

    /// Posts a review through the sheet.
    private func post(_ viewModel: ChangesViewModel) async throws {
        viewModel.startSubmit()
        let submit = try #require(viewModel.submit)
        submit.body = "Read."
        await submit.load()
        await submit.post()
        #expect(viewModel.submit == nil)
    }

    /// On their own pull request the user only comments; a local
    /// branch's review has nothing to submit.
    @Test func onlyAPullRequestOfSomeoneElseTakesAVerdict() async {
        let (viewModel, _) = await changes([])
        viewModel.startSubmit()
        #expect(viewModel.submit == nil)

        viewModel.pullForTests = reviewed(mine: true)
        viewModel.startSubmit()
        #expect(viewModel.submit?.verdicts == [.comment])
    }

    /// Reply writes in the thread's card and Post Reply sends it: the
    /// reply shows at once, greyed, and GitHub's answer takes its place.
    /// Resolve folds the thread as GitHub answers. Nothing is read again.
    @Test func aThreadIsRepliedToAndResolved() async {
        let (viewModel, source) = await changes([thread("T1", "Sources/Sync/SyncEngine.swift", lines: 3...3)])
        viewModel.pullForTests = reviewed()
        let open = viewModel.reviewThreads[0]

        viewModel.startReply(open)
        #expect(viewModel.reply?.thread == "T1" && !viewModel.canSendReply)
        viewModel.reply?.text = "Done in the last push."
        #expect(viewModel.canSendReply)
        let held = DispatchSemaphore(value: 0)
        source.sending = held
        let send = Task { await viewModel.sendReply() }
        while viewModel.replySending == nil { await Task.yield() }
        // On its way: the field is gone, the reply shows in the thread.
        #expect(viewModel.reply == nil && viewModel.replySending?.text == "Done in the last push.")
        #expect(viewModel.threadSending == "T1" && viewModel.reviewThreads[0].comments.count == 1)
        source.sending = nil
        held.signal()
        await send.value

        #expect(source.repliesPosted.map(\.text) == ["Done in the last push."])
        #expect(viewModel.reply == nil && viewModel.replySending == nil && viewModel.threadSending == nil)
        #expect(viewModel.reviewThreads[0].comments.last?.mine == true)
        #expect(shownThreads(viewModel).first?.comments.count == 2)

        await viewModel.setResolved(viewModel.reviewThreads[0], true)
        #expect(viewModel.reviewThreads[0].resolved)
        #expect(shownThreads(viewModel).first?.resolved == true)
        #expect(viewModel.isFolded(viewModel.reviewThreads[0]))
        #expect(viewModel.openThreadCount == 0)
        #expect(source.pullReads == 0)
    }

    /// The threads the diff on screen shows under its rows.
    private func shownThreads(_ viewModel: ChangesViewModel) -> [ReviewThread] {
        (0..<20).compactMap { viewModel.cards(underRow: $0) }.flatMap(\.threads).map(\.thread)
    }

    /// A reply GitHub refuses stays in its field, with why; a thread
    /// the user may not touch offers nothing.
    @Test func aReplyThatIsRefusedIsKept() async {
        var locked = thread("T2", "Sources/Sync/SyncEngine.swift", lines: 4...4)
        locked.canReply = false
        locked.canResolve = false
        let (viewModel, source) = await changes([thread("T1", "Sources/Sync/SyncEngine.swift", lines: 3...3), locked])
        source.refusal = ScryError.Refused(message: "GitHub could not be read: no network")

        viewModel.startReply(viewModel.reviewThreads[0])
        viewModel.reply?.text = "Half a thought"
        await viewModel.sendReply()
        #expect(viewModel.reply?.text == "Half a thought" && viewModel.replySending == nil)
        #expect(viewModel.reviewThreads[0].comments.count == 1)
        #expect(viewModel.threadError?.thread == "T1")
        #expect(viewModel.threadError?.message == "GitHub could not be read: no network")
        viewModel.cancelReply()

        viewModel.startReply(viewModel.reviewThreads[1])
        #expect(viewModel.reply == nil)
        await viewModel.setResolved(viewModel.reviewThreads[1], true)
        #expect(!source.threads[1].resolved)
    }

    // MARK: The window

    /// Review, in the sheet, shows the pull request's review and closes
    /// the sheet; Change… opens it again on that pull request.
    @Test func theWindowOpensAPullRequestsReview() async {
        let root = RootViewModel(defaults: .isolated)
        let source = FakeReview()
        source.pull = ReviewedPull(
            number: 431, title: "Retry failed uploads", url: "https://github.com/acme/app/pull/431", threads: 2,
            openThreads: 1
        )
        root.showPullRequests(root: "/r")
        #expect(root.pullRequests?.selection == nil)

        let failure = await root.openPull(root: "/r", number: 431) { _, _ in source }

        #expect(failure == nil)
        #expect(root.changes?.review?.info.pull?.number == 431)

        root.changes?.review?.change()
        #expect(root.pullRequests?.selection == 431)
        #expect(root.reviewStart == nil)
        root.closePullRequests()
        #expect(root.pullRequests == nil)
    }

    /// Cancel while a pull request opens: the window goes back, and the
    /// review is not shown when its fetch ends.
    @Test func aPullRequestOpeningCanBeCancelled() async {
        let root = RootViewModel(defaults: .isolated)
        let source = FakeReview()
        source.pull = ReviewedPull(
            number: 431, title: "Retry failed uploads", url: "https://github.com/acme/app/pull/431", threads: 0,
            openThreads: 0
        )
        let held = DispatchSemaphore(value: 0)
        let opening = Task { await root.openPull(root: "/r", number: 431) { _, _ in
            held.wait()
            return source
        } }
        while !root.openingPull { await Task.yield() }
        #expect(root.opening == "#431")

        root.cancelOpening()
        #expect(root.opening == nil && !root.openingPull)
        // Another may open meanwhile.
        let other = await root.openPull(root: "/r", number: 9) { _, number in
            throw ScryError.Refused(message: "Pull request #\(number) was not found in acme/app.")
        }
        #expect(other == "Pull request #9 was not found in acme/app.")
        held.signal()
        #expect(await opening.value == "Cancelled.")
        #expect(root.changes == nil && root.opening == nil)

        // Closing the sheet leaves it too; opening a file cannot be.
        root.cancelOpening()
        #expect(root.opening == nil)
    }

    /// What GitHub left out of the queue is said under it.
    @Test func whatGitHubLeftOutOfTheQueueIsSaid() async {
        let pulls = FakePulls(rows: [FakePulls.row(1, "One", by: "sam", why: .other)], total: 73)
        pulls.queue.notices = ["GitHub left part of it out: Checks are hidden"]
        let viewModel = PullRequestsViewModel(root: "/r", reader: pulls.reader) { _ in nil }
        await viewModel.load()
        #expect(viewModel.moreText == "Showing the 1 changed last of 73 open.\nGitHub left part of it out: Checks are hidden")
        pulls.queue.total = 1
        await viewModel.load()
        #expect(viewModel.moreText == "GitHub left part of it out: Checks are hidden")
        pulls.queue.notices = []
        await viewModel.load()
        #expect(viewModel.moreText == nil)
    }

    /// What stops a pull request from opening is given back, and the
    /// window stays as it was.
    @Test func aPullRequestThatCannotBeFetchedSaysWhy() async {
        let root = RootViewModel(defaults: .isolated)

        let failure = await root.openPull(root: "/r", number: 9) { _, number in
            throw ScryError.Refused(message: "Pull request #\(number) was not found in acme/app.")
        }

        #expect(failure == "Pull request #9 was not found in acme/app.")
        #expect(root.changes == nil && root.openError == nil)
    }

    /// ⌘↩ is Save in the composer and Post Reply in a thread: the two
    /// are never open at once.
    @Test func aCommentAndAReplyAreNeverWrittenAtOnce() async {
        let (viewModel, _) = await changes([thread("T1", "Sources/Sync/SyncEngine.swift", lines: 3...3)])
        viewModel.startReply(viewModel.reviewThreads[0])
        #expect(viewModel.reply != nil)
        viewModel.pressLine(row: row(viewModel, newLine: 2))
        viewModel.releaseLine()
        viewModel.commentSelection()
        #expect(viewModel.composer == nil)

        viewModel.cancelReply()
        viewModel.commentSelection()
        #expect(viewModel.composer != nil)
        viewModel.startReply(viewModel.reviewThreads[0])
        #expect(viewModel.reply == nil)
    }

    /// A noise file with a thread not resolved is not hidden: the
    /// thread is to deal with.
    @Test func aNoiseFileWithAnOpenThreadStaysInTheList() async {
        let source = FakeChanges(files: [
            FakeChanges.file(0, "Sources/Sync/SyncEngine.swift", group: nil),
            FakeChanges.file(1, "Podfile.lock", group: nil, noise: (.lock, "lock file: known name")),
        ])
        source.grouped = false
        source.keepsCommentsHere = true
        source.threads = [thread("T1", "Podfile.lock", lines: 1...1)]
        let viewModel = ChangesViewModel(source: source, defaults: .isolated)
        viewModel.pollsExplanations = false
        await viewModel.load()
        viewModel.hidesNoise = true
        #expect(viewModel.visibleFiles.map(\.path) == ["Sources/Sync/SyncEngine.swift", "Podfile.lock"])
        #expect(viewModel.noiseReason(viewModel.files[1]) == "lock file · kept: it has a thread")
    }
}

