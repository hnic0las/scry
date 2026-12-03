import Foundation
import Observation

/// What belongs to a review whatever range or file is on screen: its
/// comments, the agent's review and its findings, the pull request's
/// threads, what was asked of the agent about comments, what is being
/// posted, and how the user narrowed the lists. One per review, kept
/// by the `BranchReviewModel`, so another range, Back or a reading of
/// the review again finds it as it was left. A window outside a review
/// has its own.
///
/// It reads through the change on screen: every range of a review
/// gives the same comments, findings and threads.
@MainActor
@Observable
final class ReviewSessionModel {
    /// The change the review is read through: the range last shown.
    @ObservationIgnored private(set) var source: ChangesSource?
    @ObservationIgnored let defaults: UserDefaults
    @ObservationIgnored private let now: () -> Date

    // MARK: How the user narrowed the lists

    /// What the list of files is narrowed to: part of a file's path.
    var filterText = ""
    /// What the inspector's list is narrowed to.
    var itemFilter = ChangesViewModel.ItemFilter.all
    /// The dismissed findings are back in the code and the list, dimmed.
    var showsDismissedFindings = false
    /// The resolved threads the user unfolded, by id.
    private(set) var unfoldedThreads: Set<String> = []
    /// The comment, finding or thread last gone to, which the next one
    /// follows.
    var itemShown: String?

    /// Goes up when the Range section must take the focus: ⌥⌘K, or the
    /// arrow keys in it, whose next range is another view.
    private(set) var rangeFocusRequest = 0
    /// The request the Range section on screen took.
    @ObservationIgnored private var rangeFocusTaken = 0

    // MARK: What the review holds

    /// Comments can be written: the change is a range of a review.
    private(set) var keepsComments = false
    /// Every comment of the review, in the order they were written.
    private(set) var comments: [LineComment] = []
    /// Where the agent's review of the branch stands, as last read.
    private(set) var agentReview: AgentReview?
    /// When `agentReview` was read: the waiting time counts from it.
    private(set) var reviewNow = Date()
    /// Why the last ask of a review, or what was done with a finding,
    /// failed.
    private(set) var reviewError: String?
    /// The threads of the pull request the review reads, as GitHub had
    /// them when it was last read.
    private(set) var threads: [ReviewThread] = []

    /// What was asked of the agent about comments, by thread or comment.
    private(set) var advice: [String: CommentAdvice] = [:]
    /// A Claude Code session watches the repository, as last read.
    private(set) var adviceWatching = false
    /// When `advice` was read: the waiting time counts from it.
    private(set) var adviceNow = Date()
    /// Why the last ask about a comment was not taken, by comment.
    private(set) var adviceError: (subject: String, message: String)?

    // MARK: What is posted

    /// The sheet that posts a review, while it is shown.
    var submit: ReviewSubmitViewModel?
    /// The reply being written in a thread.
    var reply: ChangesViewModel.ReplyDraft?
    /// The thread a reply or a resolution is being sent for.
    private(set) var threadSending: String?
    /// The reply being sent: it shows at once as its thread's last
    /// comment, greyed, until GitHub answers.
    private(set) var replySending: ChangesViewModel.ReplyDraft?
    /// Why the last one was not taken, by thread.
    private(set) var threadError: (thread: String, message: String)?
    /// What the user must know after a post GitHub took: the pull
    /// request could not be read again. Shown until it is.
    private(set) var postedNote: String?

    init(defaults: UserDefaults = .standard, now: @escaping () -> Date = Date.init) {
        self.defaults = defaults
        self.now = now
    }

    /// The change on screen is read through from now on.
    func attach(_ source: ChangesSource) {
        self.source = source
    }

    /// What the change read says of the review as a whole.
    func take(comments: [LineComment]?, threads: [ReviewThread]) {
        keepsComments = comments != nil
        if let comments, comments != self.comments { self.comments = comments }
        take(threads: threads)
    }

    /// The pull request's threads, read again.
    func take(threads: [ReviewThread]) {
        if threads != self.threads { self.threads = threads }
    }

    /// The agent can be asked: this is a range of a branch's review,
    /// with Explain on in Settings.
    var canAskAgent: Bool {
        keepsComments && InspectorViewModel.explainEnabled(in: defaults)
    }

    // MARK: The Range section's focus

    /// The keyboard goes to the Range section, in this view or in the
    /// next range's.
    func focusRange() {
        rangeFocusRequest += 1
    }

    /// Whether the Range section just shown takes the focus: once per
    /// request, so a range chosen with the mouse later does not.
    func takeRangeFocus() -> Bool {
        guard rangeFocusTaken < rangeFocusRequest else { return false }
        rangeFocusTaken = rangeFocusRequest
        return true
    }

    // MARK: Comments

    /// Reads the review's comments again.
    func readComments() async {
        guard let source else { return }
        let read = await Task.detached { source.reviewComments() }.value
        if read != comments { comments = read }
    }

    /// How many comments not done each file has, by path.
    var openComments: [String: Int] {
        Dictionary(comments.filter { !$0.done }.map { ($0.path, 1) }, uniquingKeysWith: +)
    }

    var mineCount: Int { comments.count { !$0.done } }
    var doneCommentCount: Int { comments.count { $0.done } }

    // MARK: Threads

    /// How many threads not resolved each file has, by path.
    var openThreads: [String: Int] {
        Dictionary(threads.filter { !$0.resolved }.map { ($0.path, 1) }, uniquingKeysWith: +)
    }

    var openThreadCount: Int { threads.count { !$0.resolved } }

    /// The threads the user started, in Scry or on GitHub, that are not
    /// resolved: they are theirs as their private comments are.
    var myOpenThreadCount: Int { threads.count { !$0.resolved && $0.comments.first?.mine == true } }

    /// A resolved thread shows as one line until it is unfolded.
    func isFolded(_ thread: ReviewThread) -> Bool {
        thread.resolved && !unfoldedThreads.contains(thread.id)
    }

    func toggleFold(_ thread: ReviewThread) {
        if !unfoldedThreads.insert(thread.id).inserted { unfoldedThreads.remove(thread.id) }
    }

    /// `placed` with its thread as it is now: a reply or a resolution
    /// changes it in place, whatever range placed it. `nil` once GitHub
    /// no longer has it.
    func current(_ placed: PlacedThread) -> PlacedThread? {
        guard let thread = threads.first(where: { $0.id == placed.thread.id }) else { return nil }
        var placed = placed
        placed.thread = thread
        return placed
    }

    func unfold(_ thread: ReviewThread) {
        if thread.resolved { unfoldedThreads.insert(thread.id) }
    }

    // MARK: The agent's review

    /// Reads where the agent's review stands again. Gives whether its
    /// findings changed.
    @discardableResult
    func refreshAgentReview() async -> Bool {
        guard canAskAgent, let source else {
            agentReview = nil
            return false
        }
        let read = await Task.detached { source.agentReview() }.value
        reviewNow = now()
        guard read != agentReview else { return false }
        let changed = read.findings != agentReview?.findings
        agentReview = read
        return changed
    }

    /// Asks the agent to review `range`, in the window's words.
    func askReview(range: String) async {
        guard canAskAgent, agentReview?.askedAt == nil, let source else { return }
        let result = await Task.detached { Result { _ = try source.askReview(range: range) } }.value
        take(result)
        await refreshAgentReview()
    }

    /// Does `action` with the review's findings, then reads them again.
    /// Gives what `action` gave, `nil` when it failed.
    @discardableResult
    func changeFindings<T: Sendable>(_ action: @escaping @Sendable (ChangesSource) throws -> T) async -> T? {
        guard let source else { return nil }
        let result = await Task.detached { Result { try action(source) } }.value
        take(result.map { _ in () })
        await refreshAgentReview()
        return try? result.get()
    }

    private func take(_ result: Result<Void, Error>) {
        switch result {
        case .success: reviewError = nil
        case .failure(let failure): reviewError = failure.message
        }
    }

    var pendingFindingCount: Int { agentReview?.findings.count { $0.state == .pending } ?? 0 }
    var dismissedFindingCount: Int { agentReview?.findings.count { $0.state == .dismissed } ?? 0 }

    /// How many pending findings each file has, by path.
    var pendingFindings: [String: Int] {
        Dictionary(
            (agentReview?.findings ?? []).filter { $0.state == .pending }.map { ($0.path, 1) },
            uniquingKeysWith: +
        )
    }

    /// Shows a review given at once, for previews.
    func showNow(agentReview: AgentReview) {
        self.agentReview = agentReview
    }

    // MARK: The agent on a comment

    /// How long an opinion waits before Scry says no answer came; a plan
    /// waits longer, since the session writes it when what it was doing
    /// can be paused. The core's own numbers: after that long, an ask is
    /// no longer told to a session.
    static let opinionPatience = TimeInterval(advicePatienceSeconds(plan: false))
    static let planPatience = TimeInterval(advicePatienceSeconds(plan: true))

    /// What shows under a comment for its opinion, or its plan.
    enum AdviceShown: Equatable {
        /// Asked, a session watching.
        case waiting(seconds: Int)
        /// Asked, nobody watching: the ask waits for a session.
        case noSession
        /// Asked long ago and nothing came: a session opened now would
        /// not be told of it.
        case noAnswer
        case answered(AdviceAnswer)
        /// Claude Code could not answer: the problem it met.
        case failed(AdviceAnswer)
    }

    /// Where the opinion on the comment `subject` stands, or with `plan`
    /// its plan; `nil` when none was asked.
    func adviceShown(_ subject: String, plan: Bool) -> AdviceShown? {
        guard let item = advice[subject], let state = plan ? item.plan : item.opinion else { return nil }
        if let asked = state.askedAt {
            let waited = max(adviceNow.timeIntervalSince1970 - Double(asked) / 1000, 0)
            let patience = plan ? Self.planPatience : Self.opinionPatience
            if waited >= patience { return .noAnswer }
            return adviceWatching ? .waiting(seconds: Int(waited)) : .noSession
        }
        guard let answer = state.answer else { return nil }
        return answer.failed ? .failed(answer) : .answered(answer)
    }

    /// The last answer, kept under a newer ask while it waits.
    func adviceEarlier(_ subject: String, plan: Bool) -> AdviceAnswer? {
        guard let item = advice[subject], let state = plan ? item.plan : item.opinion,
              state.askedAt != nil, let answer = state.answer, !answer.failed
        else { return nil }
        return answer
    }

    /// An opinion, or a plan, is asked about the comment and not
    /// answered yet.
    func adviceIsAsked(_ subject: String, plan: Bool) -> Bool {
        guard let item = advice[subject] else { return false }
        return (plan ? item.plan : item.opinion)?.askedAt != nil
    }

    /// How many plans wait for the user in their Claude Code session.
    var proposedPlanCount: Int {
        advice.values.count { $0.plan?.askedAt == nil && $0.plan?.answer?.standing == .proposed }
    }

    /// "A plan waits for you in Claude Code", for the status bar.
    var planNote: String? {
        switch proposedPlanCount {
        case 0: nil
        case 1: "A plan waits for you in Claude Code"
        case let count: "\(count) plans wait for you in Claude Code"
        }
    }

    /// Ask Opinion, on a thread or a private comment: what the agent
    /// thinks of the remark, for the user alone.
    func askOpinion(_ subject: String) async {
        await changeAdvice(subject) { _ = try $0.askAdvice(subject: subject, plan: false) }
    }

    /// Plan Fix: a plan to fix what the comment asks, which the user
    /// approves in their Claude Code session.
    func askPlan(_ subject: String) async {
        await changeAdvice(subject) { _ = try $0.askAdvice(subject: subject, plan: true) }
    }

    func cancelAdvice(_ subject: String, plan: Bool) async {
        await changeAdvice(subject) { try $0.cancelAdvice(subject: subject, plan: plan) }
    }

    /// Remove, on an opinion or a plan.
    func forgetAdvice(_ subject: String, plan: Bool) async {
        await changeAdvice(subject) { try $0.forgetAdvice(subject: subject, plan: plan) }
    }

    /// Reads where the opinions and plans stand again.
    func refreshAdvice() async {
        guard canAskAgent, let source else {
            if !advice.isEmpty { advice = [:] }
            return
        }
        let read = await Task.detached { source.advice() }.value
        adviceNow = now()
        if read.watching != adviceWatching { adviceWatching = read.watching }
        let items = Dictionary(read.items.map { ($0.subject, $0) }, uniquingKeysWith: { _, last in last })
        if items != advice { advice = items }
    }

    /// Asks, cancels or forgets an opinion or a plan on `subject`, off
    /// the main thread, then reads where they stand again.
    private func changeAdvice(_ subject: String, _ action: @escaping @Sendable (ChangesSource) throws -> Void) async {
        guard canAskAgent, let source else { return }
        let result = await Task.detached { Result { try action(source) } }.value
        switch result {
        case .success: adviceError = nil
        case .failure(let failure): adviceError = (subject, failure.message)
        }
        await refreshAdvice()
    }

    /// Shows opinions and plans given at once, for previews and tests.
    func showNow(advice: ReviewAdvice) {
        self.advice = Dictionary(advice.items.map { ($0.subject, $0) }, uniquingKeysWith: { _, last in last })
        adviceWatching = advice.watching
    }

    // MARK: Writing to GitHub

    /// Sends a reply or a resolution for `thread`; the thread GitHub
    /// answers with takes its place. Gives whether GitHub took it; why
    /// not shows on the thread.
    func send(for thread: String, _ work: @escaping @Sendable (ChangesSource) throws -> ReviewThread) async -> Bool {
        guard let source, threadSending == nil else { return false }
        threadSending = thread
        threadError = nil
        let result = await Task.detached { Result { try work(source) } }.value
        threadSending = nil
        switch result {
        case .success(let changed):
            if let at = threads.firstIndex(where: { $0.id == changed.id }), threads[at] != changed {
                threads[at] = changed
            }
            return true
        case .failure(let failure):
            threadError = (thread, failure.message)
            return false
        }
    }

    /// Post Reply: the field goes and the reply shows at once in its
    /// thread, greyed, while it is sent; GitHub's answer replaces it.
    /// When GitHub does not take it, the text is back in the field,
    /// with why.
    func sendReply(_ draft: ChangesViewModel.ReplyDraft) async {
        guard threadSending == nil else { return }
        reply = nil
        replySending = draft
        let took = await send(for: draft.thread) { try $0.replyThread(id: draft.thread, text: draft.text) }
        replySending = nil
        if !took, reply == nil { reply = draft }
    }

    /// GitHub took a post: `read` is whether the pull request could be
    /// read again; when not, `took` says what GitHub has and the screen
    /// has not.
    func posted(took: String, read: Bool, writing: Bool) {
        if read {
            postedNote = nil
        } else {
            postedNote = "\(took) Scry could not read the pull request again, so it does not show here yet"
                + (writing ? ": it will once the comment you are writing is saved or dropped." : ". Read Again asks GitHub once more.")
        }
    }

    /// The pull request was read again.
    func readAgain() {
        postedNote = nil
    }
}
