import Foundation
import Observation

/// S23, the sheet that posts a review on a pull request: the verdict,
/// a text, and which of the user's private comments go with it. It shows
/// what will be posted before anything is; only Post sends.
@MainActor
@Observable
final class ReviewSubmitViewModel: Identifiable {
    let pull: ReviewedPull
    /// The user's comments not done, each with where it would land.
    private(set) var drafts: [DraftLanding] = []
    /// Those that go with the review, by id.
    private(set) var included: Set<String> = []
    var verdict = ReviewVerdict.comment
    /// The review's own text, Markdown.
    var body = ""
    /// The drafts are being read.
    private(set) var loading = true
    private(set) var sending = false
    private(set) var error: String?
    /// Every comment goes into the review's text, none on lines:
    /// offered once GitHub refused a review that had some on lines.
    var allInText = false

    @ObservationIgnored private let source: ChangesSource
    /// Called with the review once GitHub took it.
    @ObservationIgnored private let posted: (PostedReview) async -> Void

    init(pull: ReviewedPull, source: ChangesSource, posted: @escaping (PostedReview) async -> Void) {
        self.pull = pull
        self.source = source
        self.posted = posted
    }

    /// Nobody approves, or asks changes of, their own pull request.
    var verdicts: [ReviewVerdict] { pull.mine ? [.comment] : [.comment, .approve, .requestChanges] }

    static func title(_ verdict: ReviewVerdict) -> String {
        switch verdict {
        case .comment: "Comment"
        case .approve: "Approve"
        case .requestChanges: "Request Changes"
        }
    }

    func load() async {
        let source = source
        drafts = await Task.detached { source.reviewDrafts() }.value
        included = Set(drafts.map(\.comment.id))
        loading = false
    }

    func isIncluded(_ draft: DraftLanding) -> Bool { included.contains(draft.comment.id) }

    func toggle(_ draft: DraftLanding) {
        if !included.insert(draft.comment.id).inserted { included.remove(draft.comment.id) }
    }

    private var going: [DraftLanding] { drafts.filter(isIncluded) }

    /// "line 14", "lines 14–16", or that it goes into the text.
    static func landing(_ draft: DraftLanding) -> String {
        guard draft.onLines else { return "in the review’s text: its lines are not in the change GitHub shows" }
        return draft.first == draft.last ? "on line \(draft.first)" : "on lines \(draft.first)–\(draft.last)"
    }

    /// "greet.txt:3".
    static func label(_ draft: DraftLanding) -> String {
        let name = URL(fileURLWithPath: draft.comment.path).lastPathComponent
        let comment = draft.comment
        return comment.first == comment.last ? "\(name):\(comment.first)" : "\(name):\(comment.first)–\(comment.last)"
    }

    /// What Post will send, in words: "Approve, with 2 comments on
    /// lines and 1 in the text."
    var summary: String {
        let lines = allInText ? 0 : going.count { $0.onLines }
        let inText = going.count - lines
        var parts: [String] = []
        if lines > 0 { parts.append(lines == 1 ? "1 comment on lines" : "\(lines) comments on lines") }
        if inText > 0 { parts.append(inText == 1 ? "1 in the text" : "\(inText) in the text") }
        let text = body.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? "" : " with your text"
        let comments = parts.isEmpty ? "" : (text.isEmpty ? " with " : ", ") + parts.joined(separator: " and ")
        return "\(Self.title(verdict))\(text)\(comments)."
    }

    /// GitHub refused a review with comments on lines: the sheet offers
    /// to put them all in its text.
    private(set) var offersInText = false
    /// GitHub took the review, and something must be said before the
    /// sheet closes: comments it carried are still among the drafts.
    private(set) var afterPosting: String?
    @ObservationIgnored private var review: PostedReview?
    /// GitHub took the review: nothing more is posted from this sheet.
    var taken: Bool { review != nil }

    /// "2 comments it carried are still among your drafts…": they are
    /// on GitHub, and would be posted a second time.
    static func leftNote(_ left: UInt32) -> String {
        let which = left == 1 ? "1 comment it carried is" : "\(left) comments it carried are"
        return "The review is on GitHub. \(which) still among your drafts: Scry could not remove them. Delete them, or mark them done, so they are not posted twice."
    }

    /// Close, once GitHub took the review.
    func close() async {
        guard let review else { return }
        await posted(review)
    }

    /// An approval can be empty; a comment or a request for changes
    /// says something.
    var canPost: Bool {
        guard !sending, !loading, !taken else { return false }
        return verdict == .approve || !going.isEmpty
            || !body.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    /// Posts the review. The sheet's owner closes it once GitHub took
    /// it; otherwise why it did not is said here.
    func post() async {
        guard canPost else { return }
        sending = true
        error = nil
        let (source, verdict, body, inText) = (source, verdict, body, allInText)
        let ids = going.map(\.comment.id)
        let onLines = !inText && going.contains { $0.onLines }
        let result = await Task.detached {
            Result { try source.submitReview(verdict: verdict, body: body, comments: ids, inText: inText) }
        }.value
        switch result {
        case .success(let review):
            if review.left > 0 {
                self.review = review
                afterPosting = Self.leftNote(review.left)
            } else {
                await posted(review)
            }
        case .failure(let failure):
            error = failure.message
            if onLines { offersInText = true }
        }
        sending = false
    }
}
