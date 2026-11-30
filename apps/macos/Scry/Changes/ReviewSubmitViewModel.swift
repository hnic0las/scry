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

    @ObservationIgnored private let source: ChangesSource
    /// Called with the review's page once GitHub took it.
    @ObservationIgnored private let posted: (String) async -> Void

    init(pull: ReviewedPull, source: ChangesSource, posted: @escaping (String) async -> Void) {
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
        let lines = going.count { $0.onLines }
        let inText = going.count - lines
        var parts: [String] = []
        if lines > 0 { parts.append(lines == 1 ? "1 comment on lines" : "\(lines) comments on lines") }
        if inText > 0 { parts.append(inText == 1 ? "1 in the text" : "\(inText) in the text") }
        let text = body.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? "" : " with your text"
        let comments = parts.isEmpty ? "" : (text.isEmpty ? " with " : ", ") + parts.joined(separator: " and ")
        return "\(Self.title(verdict))\(text)\(comments)."
    }

    /// An approval can be empty; a comment or a request for changes
    /// says something.
    var canPost: Bool {
        guard !sending, !loading else { return false }
        return verdict == .approve || !going.isEmpty
            || !body.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    /// Posts the review. The sheet's owner closes it once GitHub took
    /// it; otherwise why it did not is said here.
    func post() async {
        guard canPost else { return }
        sending = true
        error = nil
        let (source, verdict, body) = (source, verdict, body)
        let ids = going.map(\.comment.id)
        let result = await Task.detached {
            Result { try source.submitReview(verdict: verdict, body: body, comments: ids) }
        }.value
        switch result {
        case .success(let url): await posted(url)
        case .failure(let failure): error = failure.message
        }
        sending = false
    }
}
