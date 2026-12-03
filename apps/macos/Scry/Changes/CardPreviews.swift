import SwiftUI

/// What shows under the code in a review, alone: a finding, a comment,
/// a thread, the composer, and the switch that hides noise. Each takes
/// plain values, so each is drawn here without a review.
@MainActor
enum PreviewCards {
    static let now = UInt64(Date().timeIntervalSince1970 * 1000)

    static let comment = LineComment(
        id: "c1", path: "Sources/Sync/SyncEngine.swift", oldSide: false, first: 14, last: 16,
        on: ["    func flush() async {"], text: "Should this **retry** on a timeout, as `upload` does?",
        created: now - 12 * 60_000, edited: nil, done: false
    )

    static let thread = ReviewThread(
        id: "T1", path: "Sources/Sync/SyncEngine.swift", oldSide: false, first: 20, last: 20,
        on: ["        outbox.removeAll()"], resolved: false, canReply: true, canResolve: true,
        comments: [
            ThreadComment(author: "priya", text: "This drops what was not sent yet.", age: "2 h", url: "https://github.com"),
            ThreadComment(author: "", text: "On purpose: Cancel All is asked by the user.", age: "1 h", url: "", mine: true),
        ]
    )

    static let markdownThread = ReviewThread(
        id: "T2", path: "Sources/Sync/SyncEngine.swift", oldSide: false, first: 20, last: 20,
        on: ["        outbox.removeAll()"], resolved: false, canReply: true, canResolve: true,
        comments: [
            ThreadComment(author: "priya", text: """
            ### Dropped items
            This drops what was **not sent** yet, see #42 and @sam's note at https://example.com/notes.

            > [!WARNING]
            > A crash here loses the *whole* outbox.

            - [x] keep the batch
            - [ ] retry on a timeout
              1. once
              2. then ~~never~~ give up

            ```swift
            // Keep what failed for the next flush.
            let failed = outbox.filter { !$0.sent }
            ```

            ```suggestion
                    outbox.removeAll { $0.sent }
            ```

            | Case | Kept |
            |:--|--:|
            | sent | `0` |
            | failed | **all** |

            <details><summary>Logs</summary>

            ![the crash](https://example.com/crash.png)
            </details>
            """, age: "2 h", url: "https://github.com/octo/sync/pull/7#discussion_r1"),
        ]
    )

    static let finding = ReviewFinding(
        id: "F1", path: "Sources/Sync/SyncEngine.swift", oldSide: false, first: 8, last: 9,
        on: [], severity: .medium, text: "`flush` stops at the first item that fails: the rest of the batch waits for the next flush.",
        state: .pending, earlier: false
    )

    /// A session where the agent gave its opinion on the comment and is
    /// writing a plan for the thread.
    static func session() -> ReviewSessionModel {
        let session = ReviewSessionModel()
        session.showNow(advice: ReviewAdvice(available: true, watching: true, items: [
            CommentAdvice(
                subject: "c1",
                opinion: AdviceState(askedAt: nil, answer: AdviceAnswer(
                    byName: "Claude Code", at: now - 3 * 60_000,
                    text: "Yes: a timeout here is as likely as in `upload`.", failed: false,
                    verdict: .agree, standing: nil
                )),
                plan: nil
            ),
        ]))
        return session
    }
}

#Preview("A finding", traits: .fixedLayout(width: 640, height: 200)) {
    FindingCard(
        placed: PlacedFinding(finding: PreviewCards.finding, first: 8, last: 9, outdated: false),
        by: "claude-code", inHand: true, canKeep: true, keep: {}, dismiss: {}, restore: {}
    )
    .padding(12)
    .background(Theme.Surfaces.sidebar)
}

#Preview("A comment, with an opinion", traits: .fixedLayout(width: 640, height: 300)) {
    CommentCard(
        placed: PlacedComment(comment: PreviewCards.comment, first: 15, last: 17, outdated: false),
        age: "12 min ago", inHand: true, canEdit: true, session: PreviewCards.session(),
        edit: {}, delete: {}, setDone: { _ in }
    )
    .padding(12)
    .background(Theme.Surfaces.sidebar)
}

#Preview("A thread, a reply being written, dark", traits: .fixedLayout(width: 640, height: 340)) {
    ThreadCard(
        placed: PlacedThread(thread: PreviewCards.thread, first: 20, last: 20, outdated: false),
        folded: false, replying: true, reply: .constant("Then say so in the doc comment?"), canSendReply: true,
        canReply: true, canStartReply: true, canResolve: true, error: nil,
        session: ReviewSessionModel(), toggleFold: {}, startReply: {}, cancelReply: {}, sendReply: {},
        setResolved: { _ in }
    )
    .padding(12)
    .background(Theme.Surfaces.sidebar)
    .preferredColorScheme(.dark)
}

#Preview("A thread, a reply being sent", traits: .fixedLayout(width: 640, height: 300)) {
    ThreadCard(
        placed: PlacedThread(thread: PreviewCards.thread, first: 20, last: 20, outdated: false),
        folded: false, replying: false, reply: .constant(""), canSendReply: false,
        canReply: true, canStartReply: false, sendingReply: "Then say so in the doc comment?",
        canResolve: false, error: nil,
        session: ReviewSessionModel(), toggleFold: {}, startReply: {}, cancelReply: {}, sendReply: {},
        setResolved: { _ in }
    )
    .padding(12)
    .background(Theme.Surfaces.sidebar)
}

#Preview("A thread being resolved, dark", traits: .fixedLayout(width: 640, height: 240)) {
    ThreadCard(
        placed: PlacedThread(thread: PreviewCards.thread, first: 20, last: 20, outdated: false),
        folded: false, replying: false, reply: .constant(""), canSendReply: false,
        canReply: true, canStartReply: false, resolving: true, canResolve: false, error: nil,
        session: ReviewSessionModel(), toggleFold: {}, startReply: {}, cancelReply: {}, sendReply: {},
        setResolved: { _ in }
    )
    .padding(12)
    .background(Theme.Surfaces.sidebar)
    .preferredColorScheme(.dark)
}

#Preview("A thread in Markdown", traits: .fixedLayout(width: 640, height: 720)) {
    ThreadCard(
        placed: PlacedThread(thread: PreviewCards.markdownThread, first: 20, last: 20, outdated: false),
        folded: false, replying: false, reply: .constant(""), canSendReply: false,
        canReply: true, canStartReply: true, canResolve: true, error: nil,
        session: ReviewSessionModel(), toggleFold: {}, startReply: {}, cancelReply: {}, sendReply: {},
        setResolved: { _ in }
    )
    .padding(12)
    .background(Theme.Surfaces.sidebar)
}

#Preview("A thread in Markdown, dark", traits: .fixedLayout(width: 640, height: 720)) {
    ThreadCard(
        placed: PlacedThread(thread: PreviewCards.markdownThread, first: 20, last: 20, outdated: false),
        folded: false, replying: false, reply: .constant(""), canSendReply: false,
        canReply: true, canStartReply: true, canResolve: true, error: nil,
        session: ReviewSessionModel(), toggleFold: {}, startReply: {}, cancelReply: {}, sendReply: {},
        setResolved: { _ in }
    )
    .padding(12)
    .background(Theme.Surfaces.sidebar)
    .preferredColorScheme(.dark)
}

#Preview("The composer, lines changed later", traits: .fixedLayout(width: 640, height: 260)) {
    CommentComposer(
        text: .constant("Why not batch these?"), editing: false, lines: "lines 10–13 · new side",
        later: LaterLines(first: 10, count: 2, commit: 2, shortId: "a1b2c3d"), error: nil, canSave: true,
        showLater: { _ in }, cancel: {}, save: {}
    )
    .padding(12)
    .background(Theme.Surfaces.sidebar)
}

#Preview("Hide noise", traits: .fixedLayout(width: 284, height: 40)) {
    NoiseSwitch(hides: .constant(true), summary: "9 files")
        .padding(.horizontal, 12)
        .background(Theme.Surfaces.sidebar)
}
