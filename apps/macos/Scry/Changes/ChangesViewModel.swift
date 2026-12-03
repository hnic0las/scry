import Foundation
import Observation

/// What the Changes window reads: the core's `ChangeSet`, or a test's own.
protocol ChangesSource: Sendable {
    func header() -> ChangesHeader
    /// The files that differ, read again.
    func files() throws -> [ChangesFile]
    /// The diff of the file at `index` of the last list.
    func fileDiff(index: UInt32, allMarks: Bool) throws -> FileDiffInfo
    /// Marks the file at `index` of the last list viewed, or not.
    func setViewed(index: UInt32, viewed: Bool) throws
    /// The sizes and the last commit of the file at `index`.
    func fileFacts(index: UInt32) -> FileFacts
    /// The blame of the new side of the file at `index` of the last list,
    /// not read yet.
    func blameSource(index: UInt32) throws -> BlameSource
    /// Where Explain stands on the lines of the file at `index`.
    func lineExplanations(index: UInt32) -> LineExplanations
    /// Asks about lines `first...last` of the file at `index`; gives the
    /// ask's id.
    func askLines(index: UInt32, first: UInt32, last: UInt32) throws -> String
    func cancelLines(index: UInt32, id: String) throws
    func forgetLines(index: UInt32, id: String) throws
    /// In a review's range: the lines the file at `index` adds or changes
    /// that a later commit of the branch changes again.
    func changedLater(index: UInt32) -> [LaterLines]
    /// Noise rules can be kept for this change: it is read from a
    /// repository.
    func keepsNoiseRules() -> Bool
    /// The user's rules, each with how many files of the last list it
    /// names.
    func noiseRules() -> [NoiseRule]
    /// The files of the last list `pattern` names, by path.
    func noiseMatches(pattern: String) -> [String]
    /// The patterns to offer for the file at `path`.
    func noiseProposals(path: String) -> NoiseProposals
    func addNoiseRule(pattern: String) throws
    func removeNoiseRule(pattern: String) throws
    /// Comments can be written on this change: it is a range of a
    /// branch's review.
    func keepsComments() -> Bool
    /// Every comment of the review, in the order they were written.
    func reviewComments() -> [LineComment]
    /// The comments on the file at `index`, each where it shows.
    func fileComments(index: UInt32) -> [PlacedComment]
    func addComment(index: UInt32, oldSide: Bool, first: UInt32, last: UInt32, text: String) throws -> String
    func editComment(id: String, text: String) throws
    func deleteComment(id: String) throws
    func setCommentDone(id: String, done: Bool) throws
    /// Where the agent's review of the branch stands.
    func agentReview() -> AgentReview
    /// The agent's findings on the file at `index`, each where it shows.
    func fileFindings(index: UInt32) -> [PlacedFinding]
    /// Asks the agent to review this range, `range` in the window's
    /// words; gives the ask's id.
    func askReview(range: String) throws -> String
    func cancelReview() throws
    /// Keeps a finding as a comment of the user's; gives the comment's id.
    func keepFinding(id: String) throws -> String
    func dismissFindings(ids: [String]) throws
    func restoreFinding(id: String) throws
    /// The threads of the pull request this change is a range of, as
    /// GitHub has them; empty outside one.
    func reviewThreads() -> [ReviewThread]
    /// The threads on the file at `index`, each where it shows.
    func fileThreads(index: UInt32) -> [PlacedThread]
    /// The user's comments not done, each with where a review would
    /// post it; empty outside a pull request.
    func reviewDrafts() -> [DraftLanding]
    /// Posts a review on GitHub; with `inText` its comments all go
    /// into its text, none on lines.
    func submitReview(verdict: ReviewVerdict, body: String, comments: [String], inText: Bool) throws -> PostedReview
    /// Posts a reply in a thread on GitHub; gives the thread with it.
    func replyThread(id: String, text: String) throws -> ReviewThread
    /// Resolves a thread on GitHub, or opens it again; gives the thread
    /// as GitHub answered.
    func resolveThread(id: String, resolved: Bool) throws -> ReviewThread
    /// Asks GitHub again for the pull request's threads, the review not
    /// submitted and the last review, in place; or says a branch moved.
    func readPullAgain() throws -> PullReading
    /// Where the opinions and plans asked about comments stand.
    func advice() -> ReviewAdvice
    /// Asks the agent about the comment `subject`, a thread's id or a
    /// private comment's: its opinion, or with `plan` a plan to fix what
    /// it asks. Gives the ask's id.
    func askAdvice(subject: String, plan: Bool) throws -> String
    func cancelAdvice(subject: String, plan: Bool) throws
    func forgetAdvice(subject: String, plan: Bool) throws
}

extension ChangesSource {
    func changedLater(index: UInt32) -> [LaterLines] { [] }

    func keepsNoiseRules() -> Bool { false }
    func noiseRules() -> [NoiseRule] { [] }
    func noiseMatches(pattern: String) -> [String] { [] }

    func noiseProposals(path: String) -> NoiseProposals {
        NoiseProposals(first: path, file: path, folder: nil, kind: nil, extension: nil)
    }

    func addNoiseRule(pattern: String) throws {}
    func removeNoiseRule(pattern: String) throws {}

    func keepsComments() -> Bool { false }
    func reviewComments() -> [LineComment] { [] }
    func fileComments(index: UInt32) -> [PlacedComment] { [] }

    func addComment(index: UInt32, oldSide: Bool, first: UInt32, last: UInt32, text: String) throws -> String {
        throw ScryError.Refused(message: "Comments are written in the review of a branch.")
    }

    func editComment(id: String, text: String) throws {}
    func deleteComment(id: String) throws {}
    func setCommentDone(id: String, done: Bool) throws {}

    func agentReview() -> AgentReview {
        AgentReview(available: false, watching: false, askedAt: nil, askedRange: nil, answer: nil, findings: [])
    }

    func fileFindings(index: UInt32) -> [PlacedFinding] { [] }

    func askReview(range: String) throws -> String {
        throw ScryError.Refused(message: "The agent reviews a range of a branch's review.")
    }

    func cancelReview() throws {}

    func keepFinding(id: String) throws -> String {
        throw ScryError.Refused(message: "This finding is no longer in the review.")
    }

    func dismissFindings(ids: [String]) throws {}
    func restoreFinding(id: String) throws {}

    func reviewThreads() -> [ReviewThread] { [] }
    func fileThreads(index: UInt32) -> [PlacedThread] { [] }
    func reviewDrafts() -> [DraftLanding] { [] }

    func submitReview(
        verdict: ReviewVerdict, body: String, comments: [String], inText: Bool
    ) throws -> PostedReview {
        throw ScryError.Refused(message: "A review is posted on a pull request.")
    }

    func replyThread(id: String, text: String) throws -> ReviewThread {
        throw ScryError.Refused(message: "A reply is posted on a pull request.")
    }

    func resolveThread(id: String, resolved: Bool) throws -> ReviewThread {
        throw ScryError.Refused(message: "A thread is resolved on a pull request.")
    }

    func readPullAgain() throws -> PullReading {
        throw ScryError.Refused(message: "Only a pull request is read again from GitHub.")
    }

    func advice() -> ReviewAdvice {
        ReviewAdvice(available: false, watching: false, items: [])
    }

    func askAdvice(subject: String, plan: Bool) throws -> String {
        throw ScryError.Refused(message: "The agent is asked about a comment of a branch's review.")
    }

    func cancelAdvice(subject: String, plan: Bool) throws {}
    func forgetAdvice(subject: String, plan: Bool) throws {}

    func fileFacts(index: UInt32) -> FileFacts {
        FileFacts(oldSize: nil, newSize: nil, lastCommit: nil)
    }

    func lineExplanations(index: UInt32) -> LineExplanations {
        LineExplanations(available: false, watching: false, items: [])
    }

    func askLines(index: UInt32, first: UInt32, last: UInt32) throws -> String {
        throw ScryError.Refused(message: "Explain needs a text file in a git repository.")
    }

    func cancelLines(index: UInt32, id: String) throws {}
    func forgetLines(index: UInt32, id: String) throws {}
}

extension ChangeSet: ChangesSource {
    func blameSource(index: UInt32) throws -> BlameSource {
        try blame(index: index)
    }
}

/// S17, the Changes window: the files that differ between two versions of
/// a repository, and the selected one shown whole, unified or split. Read
/// only: nothing here writes to the repository.
@MainActor
@Observable
final class ChangesViewModel {
    /// How the file is shown.
    enum Layout: String, CaseIterable, Sendable {
        /// One column: in each block the removed lines, then the added ones.
        case unified
        /// The old side beside the new one.
        case split
    }

    /// What the file area shows.
    enum Content: Equatable {
        /// No file: the list is empty or still loading.
        case none
        case loading
        case text(TextDiffInfo)
        /// Sizes in bytes; `nil` for a side the file is not on.
        case binary(old: UInt64?, new: UInt64?)
        /// A repository inside the repository.
        case submodule
        /// Left with conflicts by a merge: the merge editor resolves it.
        case conflicted
        case failed(String)
    }

    /// A group of the list: staged, not staged, untracked; or the whole
    /// list, untitled, when the change has no groups.
    struct Section: Identifiable, Equatable {
        let title: String?
        /// `nil` for the whole list, which cannot be collapsed.
        let group: ChangeGroup?
        let files: [ChangesFile]
        /// Its files are hidden under its title.
        let collapsed: Bool
        /// What the list shows under the title: the files, under their
        /// folders when the list is by folder.
        let rows: [Row]
        var id: String { title ?? "" }
    }

    /// How the list shows its files: under their folders, or one after
    /// the other with the folder under each name.
    enum ListMode: String {
        case folders, flat
    }

    /// A folder of the list, or several in one row when each holds only
    /// the next.
    struct Folder: Equatable {
        /// The section's title and the path: the same folder can be in
        /// two groups.
        let key: String
        /// "ios/Sources/Views" when the first two hold nothing else.
        let name: String
        let path: String
        let depth: Int
        /// The files under it, however deep.
        let count: Int
        /// Their lines added and removed; binary files count for none.
        let added: Int
        let removed: Int
        let collapsed: Bool
    }

    /// A block of the open file, for the inspector's list.
    struct ChangeRow: Identifiable, Equatable {
        /// Its place among the file's blocks, from 0.
        let id: Int
        /// The number of its first line.
        let line: Int
        /// Its first line, without the indentation.
        let text: String
        let added: Int
        let removed: Int
    }

    /// A line of the inspector's "File": "Size", "1.4 KB → 1.9 KB".
    struct Fact: Identifiable, Equatable {
        let title: String
        let value: String
        /// More in the tooltip: the last commit's subject and author.
        var help: String?
        /// How its value reads: words, or ids in a fixed width.
        var kind = Kind.text
        var id: String { title }

        enum Kind: Equatable {
            case text
            /// May take two lines: a date with its age.
            case long
            /// Commit ids, in a fixed width.
            case ids
            /// The commit's own id, which can be copied.
            case commit
        }
    }

    enum Row: Identifiable, Equatable {
        case folder(Folder)
        case file(ChangesFile, depth: Int)

        var id: String {
            switch self {
            case let .folder(folder): "folder \(folder.key)"
            case let .file(file, _): "file \(file.index)"
            }
        }
    }

    /// Under `git difftool`, which opens its files one after the other:
    /// this window's file is number `place` of `total`.
    struct Queue: Equatable, Sendable {
        let place: Int
        let total: Int

        var isLast: Bool { place >= total }
    }

    /// A block of the file on the change map: where it starts and how
    /// tall it is, as shares of the file, and how much of it is removed.
    struct MapMark: Identifiable, Equatable {
        let id: Int
        let start: Double
        let length: Double
        /// The share of the block's lines that are removed, from 0 to 1.
        let removedShare: Double
        let current: Bool
    }

    /// Why a row of the list has a dot: what happened to its file while
    /// the window was open, until the file is shown.
    enum Arrival: Equatable {
        /// The file was not in the list.
        case new
        case changed
    }

    /// What the change is, as last read: a review read again can say
    /// it otherwise.
    private(set) var header: ChangesHeader
    /// The files that arrived or changed while the window was open, by
    /// path.
    private(set) var arrived: [String: Arrival] = [:]
    /// When the list last changed by itself.
    private(set) var updatedAt: Date?
    /// Why the last "Viewed" mark could not be written.
    private(set) var viewedError: String?
    /// Goes up when the file area must move to `placeTarget`, after the
    /// open file changed on disk.
    private(set) var placeRequest = 0
    /// Where the top of the file area must be, in rows from the file's
    /// first one.
    private(set) var placeTarget: Double = 0
    /// Where the top of the file area is, in rows: the view says so as it
    /// scrolls.
    @ObservationIgnored var topRow: Double = 0
    private(set) var files: [ChangesFile] = []
    /// The list is being read for the first time.
    private(set) var loadingFiles = true
    /// Why the list could not be read.
    private(set) var listError: String?
    private(set) var selected: ChangesFile?
    private(set) var content: Content = .none
    /// The block "next change" last went to, from 0.
    private(set) var currentChange = 0
    /// Goes up when the file area must scroll to the current block.
    private(set) var scrollRequest = 0
    /// "Last change · press again for the next file": the next press of
    /// next change leaves the file.
    private(set) var atFileEdge: FileEdge?
    /// The groups whose files are hidden under their title.
    private(set) var collapsed: Set<ChangeGroup> = []
    /// The folders whose files are hidden under their name, by key.
    private(set) var collapsedFolders: Set<String> = []
    var listMode: ListMode {
        didSet {
            guard listMode != oldValue else { return }
            defaults.set(listMode.rawValue, forKey: Self.listModeKey)
        }
    }

    /// The user wants the inspector beside the file: the window's choice.
    var inspectorShown: Bool {
        get { inspectorSwitch.isOn }
        set { inspectorSwitch.isOn = newValue }
    }

    let inspectorSwitch: InspectorSwitch

    /// The open file's sizes and last commit, once read.
    private(set) var facts: FileFacts?

    /// The file's place among those `git difftool` opens in turn.
    let queue: Queue?
    var layout: Layout {
        didSet {
            guard layout != oldValue else { return }
            defaults.set(layout.rawValue, forKey: Self.layoutKey)
            // The other layout has other rows.
            lineRow = selection.flatMap { row(ofLine: $0.lowerBound) }
            scrollRequest += 1
        }
    }

    enum FileEdge: Equatable {
        case first, last
    }

    static let layoutKey = "changesLayout"
    static let listModeKey = "changesListMode"

    @ObservationIgnored private var source: ChangesSource
    @ObservationIgnored private let defaults: UserDefaults
    /// Opens a conflicted file in the merge editor, by its path from the
    /// repository's root.
    @ObservationIgnored private let openConflicted: (String) -> Void
    /// Closes the window for git's next file, or with `true` for none.
    @ObservationIgnored private let leaveQueue: (Bool) -> Void
    /// The latest file asked: a slower, older answer is dropped.
    @ObservationIgnored private var request = 0
    /// The repository's changes on disk, as they settle.
    @ObservationIgnored private let watch: ((ChangesHeader) -> AsyncStream<Void>)?
    /// The open file was asked with its colours and word marks, though
    /// large.
    @ObservationIgnored private var allMarks = false
    @ObservationIgnored private let now: () -> Date
    /// Opens the history of a file of the list.
    @ObservationIgnored private let openHistory: ((ChangesFile) -> Void)?
    /// What to say when no file differs, in place of the usual words.
    @ObservationIgnored private let emptyText: String?
    /// Blame is shown, for the whole window.
    let blameSwitch: BlameSwitch
    /// The open file's blame, while blame is shown.
    private(set) var blame: BlameReading?
    @ObservationIgnored private var blameTask: Task<Void, Never>?
    /// Goes to what a commit did to a file, from a line of the blame.
    @ObservationIgnored private let openBlamed: ((BlameCommitInfo, ChangesFile) -> Void)?
    /// The lines selected in the gutter, from 1: of the new side, or of
    /// the old one in a deleted file.
    private(set) var selection: ClosedRange<Int>?
    /// The line a shift-click or a drag extends the selection from.
    @ObservationIgnored private var selectionAnchor: Int?
    /// The pointer is down on a line number.
    @ObservationIgnored private var pressing = false
    /// Where Explain stands on the open file's lines, as last read.
    private(set) var explanations: LineExplanations?
    /// When `explanations` was read: the waiting time counts from it.
    private(set) var explainNow = Date()
    /// Why the last ask or cancel failed.
    private(set) var explainError: String?
    /// The explanation shown whole in the inspector, by its id.
    private(set) var openExplanation: String?
    /// The long answers the user opened, by id.
    private(set) var expandedExplanations: Set<String> = []
    /// The row to scroll to for an explanation's lines, until a change is
    /// gone to.
    @ObservationIgnored private var lineRow: Int?
    /// No for a preview, which shows what it was given.
    @ObservationIgnored var pollsExplanations = true

    /// Shows the sheet that starts a review in this repository; `nil`
    /// where there is none to start: in a review, under `git difftool`.
    @ObservationIgnored let startReview: (() -> Void)?
    /// The review this change is a range of; `nil` outside a review.
    let review: BranchReviewModel?
    /// Which commits of the review are read here: the same commits,
    /// at their new place, once the review is read again.
    private(set) var range: BranchRange
    /// The files shown as viewed because every commit that touched them
    /// was: their mark is not this range's to remove.
    private(set) var derivedViewed: Set<String> = []
    /// The lines of the open file a later commit changes again.
    private(set) var later: [LaterLines] = []
    /// What the list is narrowed to: part of a file's path. The
    /// review's: it stays from range to range.
    var filterText: String {
        get { session.filterText }
        set { session.filterText = newValue }
    }
    /// Goes up when the filter field must take the focus.
    private(set) var filterFocusRequest = 0
    /// "Hide noise": the noise files leave the list for a group at its
    /// end. Remembered per repository, and per review.
    var hidesNoise = false {
        didSet {
            guard hidesNoise != oldValue else { return }
            var kept = defaults.dictionary(forKey: Self.hidesNoiseKey) as? [String: Bool] ?? [:]
            kept[noiseKey] = hidesNoise ? true : nil
            defaults.set(kept, forKey: Self.hidesNoiseKey)
            if !hidesNoise { openNoise = nil }
        }
    }
    /// The category of hidden files that shows its files: one at a time.
    private(set) var openNoise: NoiseCategory?
    /// The user's rules for this repository.
    private(set) var noiseRules: [NoiseRule] = []
    /// Rules can be kept: the change is read from a repository.
    private(set) var keepsNoiseRules = false
    /// The rule being written, in its popover.
    var ruleDraft: RuleDraft?
    private(set) var ruleError: String?

    static let hidesNoiseKey = "changesHidesNoise"

    /// What belongs to the review whatever the range: shared by every
    /// range of it, kept when it is read again.
    let session: ReviewSessionModel

    /// Comments can be written: the change is a range of a review.
    var keepsComments: Bool { session.keepsComments }
    /// Every comment of the review, in the order they were written.
    var reviewComments: [LineComment] { session.comments }
    /// The comments on the open file, each where it shows.
    private(set) var fileComments: [PlacedComment] = [] {
        didSet {
            commentsUnder = Dictionary(grouping: fileComments) {
                CommentPlace(oldSide: $0.comment.oldSide, line: Int($0.last))
            }
        }
    }
    /// The open file's comments by the line they show under.
    private(set) var commentsUnder: [CommentPlace: [PlacedComment]] = [:]
    /// The comment being written or edited.
    var composer: CommentDraft?
    /// The comment in the composer is being written to the store.
    private(set) var savingComment = false
    /// Esc was pressed with text typed: the window asks before dropping it.
    var asksToDiscardComment = false
    /// The comment Delete was asked on: the window asks first.
    var commentToDelete: LineComment?
    private(set) var commentError: String?
    /// The comment to show once its file is read.
    @ObservationIgnored private var commentToShow: String?

    /// Where the agent's review of the branch stands, as last read.
    var agentReview: AgentReview? { session.agentReview }
    /// The agent's findings on the open file, each where it shows.
    private(set) var fileFindings: [PlacedFinding] = [] {
        didSet { groupFindings() }
    }
    /// Those the code shows, by the line they show under: the pending
    /// ones, and the dismissed ones when asked.
    private(set) var findingsUnder: [CommentPlace: [PlacedFinding]] = [:]
    /// The dismissed findings are back in the code and the list, dimmed.
    var showsDismissedFindings: Bool {
        get { session.showsDismissedFindings }
        set {
            session.showsDismissedFindings = newValue
            groupFindings()
        }
    }
    /// What the inspector's list is narrowed to.
    var itemFilter: ItemFilter {
        get { session.itemFilter }
        set { session.itemFilter = newValue }
    }
    /// The comment or finding last gone to, which the next one follows.
    var itemShown: String? { session.itemShown }
    /// Why the last ask of a review, or what was done with a finding,
    /// failed.
    var reviewError: String? { session.reviewError }
    /// The finding to show once its file is read.
    @ObservationIgnored private var findingToShow: String?

    /// The threads of the pull request the review reads, as GitHub had
    /// them when it was last read.
    var reviewThreads: [ReviewThread] { session.threads }
    /// Those on the open file, each where it shows.
    private(set) var fileThreads: [PlacedThread] = [] {
        didSet {
            threadsUnder = Dictionary(grouping: fileThreads) {
                CommentPlace(oldSide: $0.thread.oldSide, line: Int($0.last))
            }
        }
    }
    private(set) var threadsUnder: [CommentPlace: [PlacedThread]] = [:]
    /// The thread to show once its file is read.
    @ObservationIgnored private var threadToShow: String?

    /// The pull request the review reads; `nil` for a local branch, and
    /// then nothing here posts anything.
    var pull: ReviewedPull? { review?.info.pull ?? pullForTests }
    /// A pull request with no review model around it, for tests.
    @ObservationIgnored var pullForTests: ReviewedPull?
    /// The sheet that posts a review, while it is shown.
    var submit: ReviewSubmitViewModel? { session.submit }
    /// The reply being written in a thread.
    struct ReplyDraft: Equatable {
        var thread: String
        var text = ""
    }

    var reply: ReplyDraft? {
        get { session.reply }
        set { session.reply = newValue }
    }
    /// The thread a reply or a resolution is being sent for.
    var threadSending: String? { session.threadSending }
    /// The reply being sent, shown greyed in its thread.
    var replySending: ReplyDraft? { session.replySending }
    /// Why the last one was not taken, by thread.
    var threadError: (thread: String, message: String)? { session.threadError }
    /// What the user must know after a post GitHub took: the pull
    /// request could not be read again. Shown until it is.
    var postedNote: String? { session.postedNote }

    /// What was asked of the agent about comments, by thread or comment:
    /// its opinion, and a plan to fix what the comment asks.
    var advice: [String: CommentAdvice] { session.advice }
    /// Why the last ask about a comment was not taken, by comment.
    var adviceError: (subject: String, message: String)? { session.adviceError }

    init(
        source: ChangesSource,
        defaults: UserDefaults = .standard,
        queue: Queue? = nil,
        watch: ((ChangesHeader) -> AsyncStream<Void>)? = nil,
        now: @escaping () -> Date = Date.init,
        emptyMessage: String? = nil,
        leaveQueue: @escaping (Bool) -> Void = { _ in },
        openConflicted: @escaping (String) -> Void = { _ in },
        openHistory: ((ChangesFile) -> Void)? = nil,
        blame: BlameSwitch = BlameSwitch(),
        inspector: InspectorSwitch? = nil,
        openBlamed: ((BlameCommitInfo, ChangesFile) -> Void)? = nil,
        startAt: String? = nil,
        review: BranchReviewModel? = nil,
        range: BranchRange = .all,
        startReview: (() -> Void)? = nil
    ) {
        self.startReview = startReview
        self.review = review
        session = review?.session ?? ReviewSessionModel(defaults: defaults, now: now)
        session.attach(source)
        self.range = range
        self.startAt = startAt
        inspectorSwitch = inspector ?? InspectorSwitch(defaults: defaults)
        self.openHistory = openHistory
        blameSwitch = blame
        self.openBlamed = openBlamed
        emptyText = emptyMessage
        self.watch = watch
        self.now = now
        self.source = source
        self.defaults = defaults
        self.queue = queue
        self.leaveQueue = leaveQueue
        self.openConflicted = openConflicted
        header = source.header()
        layout = defaults.string(forKey: Self.layoutKey).flatMap(Layout.init) ?? .unified
        listMode = defaults.string(forKey: Self.listModeKey).flatMap(ListMode.init) ?? .folders
        hidesNoise = (defaults.dictionary(forKey: Self.hidesNoiseKey) as? [String: Bool])?[noiseKey] ?? false
    }

    /// The file to show first, by its path, when the change was opened
    /// on one.
    @ObservationIgnored private var startAt: String?

    // MARK: The list

    /// Reads the files, again when called again, and keeps the selected
    /// file selected when it is still there; otherwise the first one.
    func load() async {
        let source = source
        do {
            let (read, rules, keeps, comments, threads) = try await Task.detached {
                (
                    try source.files(), source.noiseRules(), source.keepsNoiseRules(),
                    source.keepsComments() ? source.reviewComments() : nil, source.reviewThreads()
                )
            }.value
            // All changes shows as viewed what every commit marked; a
            // commit does not wait for the whole branch to be read.
            if range == .all { await review?.refreshProgress() } else { review?.refreshProgressSoon() }
            let files = derive(read)
            self.files = files
            noiseRules = rules
            keepsNoiseRules = keeps
            session.take(comments: comments, threads: threads)
            listError = nil
            arrived = [:]
            let kept = selected.flatMap { old in
                files.first { $0.path == old.path && $0.group == old.group }
            }
            loadingFiles = false
            // Read again, the file stays on the block it was on.
            let asked = startAt.flatMap { path in files.first { $0.path == path } }
            startAt = nil
            await select(kept ?? asked ?? listed.first, at: kept == nil ? 0 : currentChange)
        } catch {
            loadingFiles = false
            listError = error.message
        }
    }

    // MARK: The review read again

    /// The review was read again: this range reads it from now on, as
    /// `range`. Nothing is read until `reread`, or until it is shown.
    func retarget(source: ChangesSource, range: BranchRange) {
        self.source = source
        self.range = range
        header = source.header()
        session.attach(source)
    }

    /// Reads the change again where the reader is: the same file on the
    /// same line, the files that changed with a dot, the comments,
    /// findings and threads of the open file as they are now. Nothing
    /// shows "Opening…".
    func reread() async {
        let source = source
        let read = try? await Task.detached {
            (
                try source.files(), source.noiseRules(), source.keepsNoiseRules(),
                source.keepsComments() ? source.reviewComments() : nil, source.reviewThreads()
            )
        }.value
        guard let (files, rules, keeps, comments, threads) = read else {
            await load()
            return
        }
        session.take(comments: comments, threads: threads)
        keepsNoiseRules = keeps
        if range == .all { await review?.refreshProgress() }
        await take(files, rules: rules)
        guard let selected, diff != nil else { return }
        let asked = request
        if keepsComments { await readComments(of: selected, asked: asked) }
        if canReviewWithAgent { await readFindings(of: selected, asked: asked) }
        await readThreads(of: selected, asked: asked)
    }

    // MARK: Live refresh

    /// Reads the list again each time the repository changes on disk,
    /// until the window closes. Only the working copy and the index
    /// change under a window.
    func watch() async {
        guard header.live, let watch else { return }
        for await _ in watch(header) {
            await refresh()
        }
    }

    /// Reads the list again after a change on disk. The selected file
    /// stays selected and, when its content changed, is read again with
    /// the view kept on the same line. The other files that changed or
    /// arrived get a dot in the list. Says whether anything changed.
    @discardableResult
    func refresh() async -> Bool {
        let source = source
        guard
            let (read, rules) = try? await Task.detached(operation: { (try source.files(), source.noiseRules()) }).value
        else { return false }
        return await take(read, rules: rules)
    }

    /// Takes the list as read again: the selected file stays selected
    /// and is read again when its content changed; the others that
    /// changed or arrived get a dot. Says whether anything changed.
    @discardableResult
    private func take(_ read: [ChangesFile], rules: [NoiseRule]) async -> Bool {
        let fresh = derive(read)
        noiseRules = rules
        guard fresh != files else { return false }
        let before = Dictionary(files.map { ($0.path, $0.contentId) }, uniquingKeysWith: { first, _ in first })
        var arrived = arrived.filter { path, _ in fresh.contains { $0.path == path } }
        for file in fresh where before[file.path] != file.contentId {
            // A file that arrived stays "new" when it changes again.
            arrived[file.path] = before[file.path] == nil ? .new : arrived[file.path] ?? .changed
        }
        let old = selected
        let oldIndex = old.flatMap { listed.firstIndex(of: $0) }
        files = fresh
        listError = nil
        loadingFiles = false
        updatedAt = now()
        if let old, let same = fresh.first(where: { $0.path == old.path }) {
            // The file on screen is being looked at: no dot.
            arrived[same.path] = nil
            self.arrived = arrived
            selected = same
            if same.contentId != old.contentId { await readAgain(same) }
        } else {
            self.arrived = arrived
            // The file no longer differs: the one that took its place.
            let fresh = listed
            let next = oldIndex.map { min($0, fresh.count - 1) }.flatMap { fresh.indices.contains($0) ? fresh[$0] : nil }
            await select(next ?? fresh.first)
        }
        return true
    }

    /// Reads the selected file again without the loading state and
    /// without going to a block: the view stays where the user reads.
    private func readAgain(_ file: ChangesFile) async {
        request += 1
        let asked = request
        let source = source
        let allMarks = allMarks
        let result = await Task.detached { Self.read(file, from: source, allMarks: allMarks) }.value
        guard request == asked else { return }
        let before = diff
        let top = topRow
        content = result
        readFacts(file)
        atFileEdge = nil
        restartBlame()
        // The lines moved under the selection.
        clearSelection()
        if keepsComments { await readComments(of: file, asked: asked) }
        await readThreads(of: file, asked: asked)
        guard case .text(let new) = result else {
            currentChange = 0
            return
        }
        currentChange = min(currentChange, max(new.changes.count - 1, 0))
        if let before, let target = Self.place(of: top, from: before, to: new, layout: layout), target != top {
            placeTarget = target
            placeRequest += 1
        }
    }

    /// Where the row at the top of the view, `top` rows into `old`, is in
    /// `new`: the same line of the old side, which does not change while
    /// the working copy does. `nil` when the view has no reason to move.
    nonisolated static func place(
        of top: Double, from old: TextDiffInfo, to new: TextDiffInfo, layout: Layout
    ) -> Double? {
        let oldNumbers = layout == .unified ? old.unified.map(\.old) : old.rows.map(\.old)
        let newNumbers = layout == .unified ? new.unified.map(\.old) : new.rows.map(\.old)
        let row = Int(top)
        guard top >= 0, oldNumbers.indices.contains(row) else { return nil }
        // The first row at or under the top that has an old line.
        guard let anchor = oldNumbers[row...].firstIndex(where: { $0 != nil }),
              let found = newNumbers.firstIndex(of: oldNumbers[anchor])
        else { return nil }
        return max(Double(found - (anchor - row)) + top - Double(row), 0)
    }

    // MARK: Viewed

    /// Files can be marked viewed: not the copies git difftool hands over.
    var canMarkViewed: Bool { !header.reduced && !header.gitDir.isEmpty }

    /// The files to read: all of them, or those that are not hidden as
    /// noise.
    private var counted: [ChangesFile] {
        guard hidesNoise else { return files }
        let kept = pathsToDealWith
        return files.filter { $0.noise == nil || kept.contains($0.path) }
    }

    /// Noise that leaves the list: a file with a comment to deal with
    /// never does.
    private var hiddenNoise: [ChangesFile] {
        let kept = pathsToDealWith
        return files.filter { $0.noise != nil && !kept.contains($0.path) }
    }

    /// The files with a comment not done, a pending finding or a thread
    /// not resolved, read once for the whole list.
    private var pathsToDealWith: Set<String> {
        var paths = Set(reviewComments.lazy.filter { !$0.done }.map(\.path))
        for finding in agentReview?.findings ?? [] where finding.state == .pending {
            paths.insert(finding.path)
        }
        for thread in reviewThreads where !thread.resolved {
            paths.insert(thread.path)
        }
        return paths
    }

    var viewedCount: Int { counted.count { $0.viewed == .viewed } }

    /// "7 of 13 viewed", "4 of 9 viewed · 9 hidden".
    var viewedSummary: String {
        let viewed = "\(viewedCount) of \(counted.count) viewed"
        return hidesNoise && noiseCount > 0 ? "\(viewed) · \(noiseCount) hidden" : viewed
    }

    /// The share of the files that are viewed, from 0 to 1.
    var viewedShare: Double {
        counted.isEmpty ? 0 : Double(viewedCount) / Double(counted.count)
    }

    /// Marks `file` viewed with the content it has in the list, or
    /// removes its mark.
    func setViewed(_ file: ChangesFile, _ viewed: Bool) {
        guard canMarkViewed, let index = files.firstIndex(of: file) else { return }
        // Viewed commit by commit: the commits hold the marks.
        guard !derivedViewed.contains(file.path) else { return }
        do {
            try source.setViewed(index: file.index, viewed: viewed)
            viewedError = nil
        } catch {
            viewedError = error.message
            return
        }
        files[index].viewed = viewed ? .viewed : .notViewed
        if selected == file { selected = files[index] }
        if viewed { closeViewedFolders(above: file) }
        review?.refreshProgressSoon()
    }

    /// In all changes of a review, the files viewed in every commit that
    /// touched them are viewed: nothing is read twice.
    private func derive(_ files: [ChangesFile]) -> [ChangesFile] {
        guard let review, range == .all else {
            derivedViewed = []
            return files
        }
        var derived: Set<String> = []
        let shown = files.map { file -> ChangesFile in
            guard file.viewed == .notViewed, review.viewedByCommits.contains(file.path) else { return file }
            derived.insert(file.path)
            var file = file
            file.viewed = .viewed
            return file
        }
        derivedViewed = derived
        return shown
    }

    /// "viewed in All changes", under a file of one commit that was read
    /// in the whole change: it informs, the box stays this commit's.
    func viewedElsewhere(_ file: ChangesFile) -> String? {
        guard let review, range != .all, file.viewed != .viewed, review.viewedInAll.contains(file.path) else {
            return nil
        }
        return "viewed in All changes"
    }

    // MARK: The filter

    /// The files the list shows: all of them, or those whose path holds
    /// what the filter field says, whatever the case.
    var visibleFiles: [ChangesFile] {
        filtered(counted)
    }

    private func filtered(_ files: [ChangesFile]) -> [ChangesFile] {
        let wanted = filterText.trimmingCharacters(in: .whitespaces)
        guard !wanted.isEmpty else { return files }
        return files.filter { $0.path.localizedCaseInsensitiveContains(wanted) }
    }

    var isFiltering: Bool { !filterText.trimmingCharacters(in: .whitespaces).isEmpty }

    /// Puts the focus in the filter field.
    func focusFilter() {
        filterFocusRequest += 1
    }

    // MARK: Noise

    /// A kind of hidden files, at the end of the list.
    struct NoiseGroup: Identifiable, Equatable {
        let category: NoiseCategory
        let files: [ChangesFile]
        let open: Bool
        var id: NoiseCategory { category }
        var title: String { ChangesViewModel.noiseTitle(category) }
    }

    /// A rule being written: from a file, or from nothing.
    struct RuleDraft: Equatable {
        /// The file "Hide files like this one" was asked on; `nil` for
        /// "Add a Rule…".
        var file: ChangesFile?
        var pattern: String
        var proposals: NoiseProposals?
    }

    static let noiseCategories: [NoiseCategory] = [
        .lock, .generated, .vendored, .testData, .unchanged, .binary, .rule,
    ]

    nonisolated static func noiseTitle(_ category: NoiseCategory) -> String {
        switch category {
        case .lock: "Lock files"
        case .generated: "Generated"
        case .vendored: "Vendored"
        case .testData: "Test data"
        case .unchanged: "Renames with no change"
        case .binary: "Binary"
        case .rule: "Your rules"
        }
    }

    /// What tells one repository's switch, or one review's, from another.
    private var noiseKey: String {
        guard let info = review?.info else { return header.root }
        return "\(header.root)\n\(info.base)...\(info.branch)"
    }

    /// The switch shows where a file is noise or a rule can be written.
    var offersNoise: Bool { !header.singleFile && (files.contains { $0.noise != nil } || keepsNoiseRules) }

    var noiseCount: Int { hiddenNoise.count }

    /// "9 files are noise", "9 hidden"; empty when no file is.
    var noiseSummary: String {
        let count = noiseCount
        if count == 0 { return hidesNoise ? "none here" : "" }
        if hidesNoise { return "\(count) hidden" }
        return count == 1 ? "1 file is noise" : "\(count) files are noise"
    }

    /// The kinds of hidden files that have some, in their order, the
    /// filter field narrowing them too; "Your rules" is always there
    /// where rules can be kept, to write one.
    var noiseGroups: [NoiseGroup] {
        guard hidesNoise else { return [] }
        let hidden = filtered(hiddenNoise)
        return Self.noiseCategories.compactMap { category in
            let members = hidden.filter { $0.noise?.category == category }
            guard !members.isEmpty || (category == .rule && keepsNoiseRules) else { return nil }
            return NoiseGroup(category: category, files: members, open: openNoise == category)
        }
    }

    func toggleNoise() {
        guard offersNoise else { return }
        hidesNoise.toggle()
    }

    /// Shows a category's files, and hides those of the one that was
    /// open; or hides its own.
    func toggle(_ category: NoiseCategory) {
        openNoise = openNoise == category ? nil : category
    }

    /// The second line of a noise file: why it is one.
    func noiseReason(_ file: ChangesFile) -> String? {
        guard file.viewed != .changedSince, let noise = file.noise else { return nil }
        let comment = openComments[file.path] != nil
        let thread = openThreads[file.path] != nil
        guard comment || thread || pendingFindings[file.path] != nil else { return noise.reason }
        // "lock file · kept: it has a comment".
        return "\(noise.kind) · kept: it has a \(comment ? "comment" : thread ? "thread" : "finding")"
    }

    /// "Hide files like this one": only where rules can be kept, and
    /// not for `.gitattributes`, which no rule hides.
    /// The rule being written is the one asked on `file`; for `nil`,
    /// the one of "Add a Rule…".
    func isRuleDraft(for file: ChangesFile?) -> Bool {
        guard let ruleDraft else { return false }
        return ruleDraft.file?.path == file?.path && ruleDraft.file?.group == file?.group
    }

    func canHide(like file: ChangesFile) -> Bool {
        keepsNoiseRules && !file.submodule && file.name != ".gitattributes" && file.noise?.category != .rule
    }

    func hide(like file: ChangesFile) {
        guard canHide(like: file) else { return }
        let proposals = source.noiseProposals(path: file.path)
        ruleError = nil
        ruleDraft = RuleDraft(file: file, pattern: proposals.first, proposals: proposals)
    }

    /// "Add a Rule…", under "Your rules".
    func addRule() {
        guard keepsNoiseRules else { return }
        ruleError = nil
        ruleDraft = RuleDraft(file: nil, pattern: "", proposals: nil)
    }

    /// The files the pattern being written names in this change.
    var ruleMatches: [String] {
        guard let pattern = ruleDraft?.pattern.trimmingCharacters(in: .whitespaces), !pattern.isEmpty else {
            return []
        }
        return source.noiseMatches(pattern: pattern)
    }

    /// "Matches 2 files in this review: CHANGELOG.md, docs/offline.md."
    var ruleMatchesText: String {
        let matches = ruleMatches
        let place = review == nil ? "change" : "review"
        guard !matches.isEmpty else { return "Matches no file in this \(place)." }
        let shown = matches.prefix(3).joined(separator: ", ")
        let more = matches.count > 3 ? ", and \(matches.count - 3) more" : ""
        return "Matches \(Self.count(matches.count, "file")) in this \(place): \(shown)\(more)."
    }

    /// "Hide 2 Files", "Add the Rule" when it names none here.
    var ruleConfirmTitle: String {
        let count = ruleMatches.count
        return count == 0 ? "Add the Rule" : count == 1 ? "Hide 1 File" : "Hide \(count) Files"
    }

    var canSaveRule: Bool {
        !(ruleDraft?.pattern.trimmingCharacters(in: .whitespaces).isEmpty ?? true)
    }

    /// Keeps the rule and turns the switch on: what it names is hidden.
    func saveRule() async {
        guard canSaveRule, let pattern = ruleDraft?.pattern.trimmingCharacters(in: .whitespaces) else { return }
        do {
            try source.addNoiseRule(pattern: pattern)
        } catch {
            ruleError = error.message
            return
        }
        ruleDraft = nil
        hidesNoise = true
        await reloadNoise()
    }

    func remove(_ rule: NoiseRule) async {
        do {
            try source.removeNoiseRule(pattern: rule.pattern)
            ruleError = nil
        } catch {
            ruleError = error.message
            return
        }
        await reloadNoise()
    }

    /// Reads the list again after a rule changed; the file on screen
    /// stays.
    private func reloadNoise() async {
        let source = source
        guard
            let (read, rules) = try? await Task.detached(operation: { (try source.files(), source.noiseRules()) }).value
        else { return }
        let fresh = derive(read)
        noiseRules = rules
        files = fresh
        if let old = selected, let same = fresh.first(where: { $0.path == old.path && $0.group == old.group }) {
            selected = same
        }
    }

    // MARK: The review's range

    /// "Range · Commit 2 of 7".
    var rangeTitle: String? {
        review.map { "Range · \(range.label(of: $0.commitCount))" }
    }

    /// A click on a commit of the Range section; with shift, a range.
    func clickCommit(_ at: Int, extending: Bool) {
        review?.click(at, extending: extending, from: range, file: selected?.path)
    }

    func showAllChanges() {
        review?.select(.all, file: selected?.path)
    }

    var canGoToPreviousCommit: Bool { review?.neighbour(of: range, forward: false) != nil }
    var canGoToNextCommit: Bool { review?.neighbour(of: range, forward: true) != nil }

    func previousCommit() {
        review?.step(from: range, forward: false, file: selected?.path)
    }

    /// Goes up when the Range section must take the focus: the
    /// review's, so that the next range's section takes it too.
    var rangeFocusRequest: Int { session.rangeFocusRequest }

    /// ⌥⌘K: the Range section, open, with the keyboard in it.
    func focusRange() {
        guard let review else { return }
        review.folded = false
        session.focusRange()
    }

    /// Whether the Range section just shown takes the keyboard.
    func takeRangeFocus() -> Bool { session.takeRangeFocus() }

    /// ↑ and ↓ in the Range section: the commit before or after, all
    /// changes above the first; with shift, the range grows by one commit
    /// at its start or at its end.
    func moveRange(down: Bool, extending: Bool) {
        guard let review else { return }
        // The next range is another view: its section keeps the keys.
        session.focusRange()
        guard extending, let ends = range.ends else {
            if !down, range != .all, !canGoToPreviousCommit { return showAllChanges() }
            return down ? nextCommit() : previousCommit()
        }
        let first = down ? ends.lowerBound : max(ends.lowerBound - 1, 0)
        let end = down ? min(ends.upperBound + 1, review.commitCount - 1) : ends.upperBound
        review.select(.commits(first: UInt32(first), end: UInt32(end)), file: selected?.path)
    }

    func nextCommit() {
        review?.step(from: range, forward: true, file: selected?.path)
    }

    // MARK: Changed again later

    /// The run of lines changed again later that starts at `line` of the
    /// new side.
    func laterRun(startingAt line: UInt32?) -> LaterLines? {
        guard let line else { return nil }
        return later.first { $0.first == line }
    }

    /// Whether a later commit changes `line` of the new side again.
    func isChangedLater(_ line: UInt32?) -> Bool {
        guard let line else { return false }
        return later.contains { $0.first <= line && line < $0.first + $0.count }
    }

    /// Goes to the commit that changes these lines again, on this file:
    /// a step Back returns from.
    func showLater(_ run: LaterLines) {
        review?.select(.commit(at: run.commit), file: selected?.path, step: true)
    }

    /// The files under a folder of the list, however deep, in its group.
    func files(in folder: Folder) -> [ChangesFile] {
        let section = folder.key.dropLast(folder.path.count + 1)
        let group = Self.groups.first { $0.1 == section }?.0
        // The files the list shows under it: not those the filter or
        // Hide noise leave out.
        return visibleFiles.filter { file in
            (!header.grouped || file.group == group) && file.path.hasPrefix(folder.path + "/")
        }
    }

    /// The folder's menu: marks every file under it viewed, or removes
    /// their marks. Stops at the first file that cannot be marked.
    func setViewed(in folder: Folder, _ viewed: Bool) {
        for file in files(in: folder) where (file.viewed == .viewed) != viewed {
            setViewed(file, viewed)
            if viewedError != nil { return }
        }
    }

    /// A group's menu: marks every file of the group viewed, or removes
    /// their marks.
    func setViewed(in group: ChangeGroup, _ viewed: Bool) {
        for file in files where file.group == group && (file.viewed == .viewed) != viewed {
            setViewed(file, viewed)
            if viewedError != nil { return }
        }
    }

    /// The box of a row or of the file header: viewed, or not.
    func toggleViewed(_ file: ChangesFile) {
        setViewed(file, file.viewed != .viewed)
    }

    /// The key: marks the selected file viewed and goes to the next one
    /// that is not; on a file already viewed, removes the mark.
    func markViewedAndGoOn() async {
        guard let selected, canMarkViewed else { return }
        guard selected.viewed != .viewed else { return setViewed(selected, false) }
        setViewed(selected, true)
        // After this file first, then from the top, in the list's order.
        let files = listed
        guard viewedError == nil, let index = files.firstIndex(where: { $0.path == selected.path }) else { return }
        let order = files[(index + 1)...] + files[..<index]
        if let next = order.first(where: { $0.viewed != .viewed }) {
            await select(next)
        }
    }

    var sections: [Section] {
        let files = visibleFiles
        guard header.grouped else {
            return files.isEmpty
                ? []
                : [Section(title: nil, group: nil, files: files, collapsed: false, rows: rows(files, in: ""))]
        }
        return Self.groups.compactMap { group, title in
            let members = files.filter { $0.group == group }
            return members.isEmpty
                ? nil
                : Section(
                    title: title, group: group, files: members, collapsed: collapsed.contains(group),
                    rows: rows(members, in: title)
                )
        }
    }

    private static let groups: [(ChangeGroup, String)] = [
        (.staged, "Staged"), (.notStaged, "Not staged"), (.untracked, "Untracked"),
    ]

    /// The files in the order the list shows them, hidden ones included:
    /// the window opens on the first, and previous and next file follow
    /// that order.
    var listed: [ChangesFile] {
        let files = visibleFiles
        guard header.grouped else { return files }
        // A file in no group is not listed; it still has its place.
        return Self.groups.flatMap { group, _ in files.filter { $0.group == group } }
            + files.filter { $0.group == nil }
    }

    /// Shows the folders above a file again.
    private func openFolders(of file: ChangesFile) {
        guard !collapsedFolders.isEmpty else { return }
        for folder in folders(above: file) {
            collapsedFolders.remove(folder.key)
        }
    }

    /// The folders above a file, from the outermost, with their keys.
    private func folders(above file: ChangesFile) -> [(key: String, path: String)] {
        let section = header.grouped ? Self.groups.first { $0.0 == file.group }?.1 ?? "" : ""
        var path = ""
        return file.directory.split(separator: "/").map { name in
            path += path.isEmpty ? String(name) : "/\(name)"
            return ("\(section)/\(path)", path)
        }
    }

    /// Hides the folders above a file whose files are now all viewed:
    /// the list keeps what is left to read.
    private func closeViewedFolders(above file: ChangesFile) {
        guard listMode == .folders else { return }
        for folder in folders(above: file) {
            let inside = files.filter { other in
                (!header.grouped || other.group == file.group) && other.path.hasPrefix(folder.path + "/")
            }
            if inside.allSatisfy({ $0.viewed == .viewed }) { collapsedFolders.insert(folder.key) }
        }
    }

    /// A section's rows: its files, under their folders when the list is
    /// by folder. Folders and files keep the order the files came in.
    private func rows(_ files: [ChangesFile], in section: String) -> [Row] {
        guard listMode == .folders else { return files.map { .file($0, depth: 0) } }
        let root = FolderNode(name: "", path: "")
        for file in files {
            var node = root
            for name in file.directory.split(separator: "/") {
                node = node.folder(String(name))
            }
            node.children.append(.file(file))
        }
        var rows: [Row] = []
        add(root, depth: 0, section: section, to: &rows)
        return rows
    }

    private func add(_ node: FolderNode, depth: Int, section: String, to rows: inout [Row]) {
        for child in node.children {
            switch child {
            case let .file(file):
                rows.append(.file(file, depth: depth))
            case var .folder(folder):
                // A folder that holds only a folder shares its row.
                var name = folder.name
                while folder.children.count == 1, case let .folder(only) = folder.children[0] {
                    name += "/" + only.name
                    folder = only
                }
                let key = "\(section)/\(folder.path)"
                let collapsed = collapsedFolders.contains(key)
                let files = folder.files
                rows.append(.folder(Folder(
                    key: key, name: name, path: folder.path, depth: depth, count: files.count,
                    added: files.reduce(0) { $0 + Int($1.added ?? 0) },
                    removed: files.reduce(0) { $0 + Int($1.removed ?? 0) },
                    collapsed: collapsed
                )))
                if !collapsed { add(folder, depth: depth + 1, section: section, to: &rows) }
            }
        }
    }

    /// Hides a folder's files under its name, or shows them again.
    func toggle(_ folder: Folder) {
        if collapsedFolders.contains(folder.key) {
            collapsedFolders.remove(folder.key)
        } else {
            collapsedFolders.insert(folder.key)
        }
    }

    /// The sidebar's button: by folder, or flat.
    func toggleListMode() {
        listMode = listMode == .folders ? .flat : .folders
    }

    /// Hides a group's files under its title, or shows them again. The
    /// selected file stays shown in the file area either way.
    func toggle(_ group: ChangeGroup) {
        if collapsed.contains(group) {
            collapsed.remove(group)
        } else {
            collapsed.insert(group)
        }
    }

    // MARK: History

    /// The selected file's history can be opened: not from the copies
    /// git difftool hands over, nor from a history.
    var canShowHistory: Bool { header.hasHistory && openHistory != nil && selected != nil }

    /// Replaces the list with the selected file's history.
    func showHistory() {
        guard canShowHistory, let selected else { return }
        openHistory?(selected)
    }

    // MARK: Blame

    /// The open file has lines to blame: a text file with a new side, in
    /// a repository.
    var canBlame: Bool {
        !header.reduced && diff != nil && selected?.state != .deleted
    }

    /// The key and the toolbar's button: shows the blame gutter, or
    /// hides it.
    func toggleBlame() {
        guard canBlame || blameSwitch.isOn else { return }
        blameSwitch.isOn.toggle()
        updateBlame()
    }

    /// Reads the open file's blame when blame is shown and it is not
    /// read yet; drops it when blame is hidden.
    func updateBlame() {
        guard blameSwitch.isOn else { return dropBlame() }
        guard blame == nil, canBlame, let selected, let diff,
              let read = try? source.blameSource(index: selected.index)
        else { return }
        let blame = BlameReading(source: read, lineCount: diff.newLines.count)
        self.blame = blame
        blameTask = Task { await blame.run() }
    }

    /// The file area shows other lines: their blame is another one.
    private func restartBlame() {
        dropBlame()
        updateBlame()
    }

    private func dropBlame() {
        blameTask?.cancel()
        blameTask = nil
        blame?.stop()
        blame = nil
    }

    /// A click on a line of the blame: what its commit did to the file.
    func showBlamed(_ commit: BlameCommitInfo) {
        guard let selected else { return }
        openBlamed?(commit, selected)
    }

    // MARK: Explain the selected lines

    /// One explanation of the open file and what its block shows.
    struct ExplainedLines: Identifiable, Equatable {
        let item: LineExplanation
        let state: InspectorViewModel.Explain
        var id: String { item.id }
        /// "Lines 10–18".
        var label: String { ChangesViewModel.linesLabel(Int(item.first)...Int(item.last)) }
    }

    /// The strip at the left of explained lines.
    enum ExplainStrip: Equatable {
        /// Asked, not answered yet: dashed.
        case waiting
        case answered
        /// The lines changed since, or the agent could not explain: grey,
        /// dashed.
        case stale
    }

    /// Lines can be asked about: a text file, not the copies git
    /// difftool hands over, with Explain on in Settings.
    var canExplainLines: Bool {
        !header.reduced && diff != nil && InspectorViewModel.explainEnabled(in: defaults)
    }

    /// Lines can be selected: to ask about them, or to comment them.
    var canSelectLines: Bool { canExplainLines || canComment }

    /// The lines selected are the old side's: a deleted file has no new
    /// side.
    var selectsOldSide: Bool { selected?.state == .deleted }

    /// The pointer went down on the line number of `row`, or moved
    /// `rowDelta` rows from it while down. With `extend` (shift), the
    /// selection goes on from where it started.
    func pressLine(row: Int, rowDelta: Int = 0, extend: Bool = false) {
        guard canSelectLines else { return }
        if !pressing {
            guard let line = selectableLine(nearRow: row) else { return }
            pressing = true
            if !extend || selectionAnchor == nil { selectionAnchor = line }
        }
        guard let anchor = selectionAnchor, let line = selectableLine(nearRow: row + rowDelta) else { return }
        let range = min(anchor, line)...max(anchor, line)
        guard range != selection else { return }
        selection = range
        if let touched = currentExplanation { openExplanation = touched.id }
    }

    func releaseLine() {
        pressing = false
    }

    /// Esc: nothing is selected any more.
    func clearSelection() {
        selection = nil
        selectionAnchor = nil
        pressing = false
    }

    /// The selectable line of `row`, or of the nearest row that has one.
    private func selectableLine(nearRow row: Int) -> Int? {
        guard let diff, rowCount > 0 else { return nil }
        let old = selectsOldSide
        let unified = layout == .unified
        func number(_ row: Int) -> Int? {
            guard row >= 0, row < rowCount else { return nil }
            let number = unified
                ? (old ? diff.unified[row].old : diff.unified[row].new)
                : (old ? diff.rows[row].old : diff.rows[row].new)
            return number.map(Int.init)
        }
        let start = min(max(row, 0), rowCount - 1)
        for distance in 0..<rowCount {
            if let line = number(start - distance) ?? number(start + distance) { return line }
        }
        return nil
    }

    /// The row showing `line` of the selectable side, in the layout.
    private func row(ofLine line: Int) -> Int? {
        guard let diff else { return nil }
        let old = selectsOldSide
        let number = UInt32(line)
        return layout == .unified
            ? diff.unified.firstIndex { (old ? $0.old : $0.new) == number }
            : diff.rows.firstIndex { (old ? $0.old : $0.new) == number }
    }

    /// Reads where Explain stands on the open file's lines again, and
    /// whether a session watches: the window does it every second, since
    /// the agent answers from outside.
    func refreshExplanations() async {
        guard canExplainLines, let selected else {
            explanations = nil
            return
        }
        let source = source
        let asked = request
        let read = await Task.detached { source.lineExplanations(index: selected.index) }.value
        guard request == asked else { return }
        explainNow = now()
        if read != explanations { explanations = read }
    }

    /// The explanations of the open file, ordered by line; none with
    /// Explain off.
    var explainedLines: [ExplainedLines] {
        guard canExplainLines, let explanations else { return [] }
        return explanations.items.map { item in
            ExplainedLines(item: item, state: InspectorViewModel.explain(
                askedAt: item.askedAt, answer: item.answer, watching: explanations.watching,
                stale: item.stale, now: explainNow
            ))
        }
    }

    /// The explanation the selection touches: asking again extends it.
    var currentExplanation: LineExplanation? {
        guard let selection else { return nil }
        return explanations?.items.first { Int($0.first) <= selection.upperBound && selection.lowerBound <= Int($0.last) }
    }

    /// Whether a Claude Code session watches the repository, for the
    /// status bar; `nil` where lines cannot be asked about, or once
    /// Settings › Agent found Scry's plugin off.
    var watching: Bool? {
        guard canExplainLines, ClaudeCodePlugin.isOn(in: defaults), let explanations, explanations.available
        else { return nil }
        return explanations.watching
    }

    /// The inspector has Explain to show: lines are selected, or the
    /// file has explanations.
    var showsExplainInspector: Bool {
        guard canExplainLines, let explanations, explanations.available else { return false }
        return selection != nil || !explanations.items.isEmpty
    }

    // MARK: Comments

    /// A side of the file and one of its lines.
    struct CommentPlace: Hashable {
        let oldSide: Bool
        let line: Int
    }

    /// A comment being written, or edited when it has an id.
    struct CommentDraft: Equatable {
        var id: String?
        var oldSide: Bool
        var lines: ClosedRange<Int>
        var text: String
        /// What it held when the composer opened: esc asks only when the
        /// text changed.
        var start = ""
    }

    /// What shows under a row of the diff.
    struct RowCards: Equatable {
        var comments: [PlacedComment] = []
        /// The agent's findings, before the comments.
        var findings: [PlacedFinding] = []
        /// The pull request's threads, after the comments.
        var threads: [PlacedThread] = []
        /// The new comment's composer.
        var composer = false
        var isEmpty: Bool { comments.isEmpty && findings.isEmpty && threads.isEmpty && !composer }
    }

    /// Comments can be written on the open file: a text file in a review.
    var canComment: Bool { keepsComments && diff != nil }

    /// How many threads not resolved each file has, by path.
    var openThreads: [String: Int] { session.openThreads }
    var openThreadCount: Int { session.openThreadCount }
    /// The threads the user started that are not resolved.
    var myOpenThreadCount: Int { session.myOpenThreadCount }

    /// A resolved thread shows as one line until it is unfolded.
    func isFolded(_ thread: ReviewThread) -> Bool { session.isFolded(thread) }
    func toggleFold(_ thread: ReviewThread) { session.toggleFold(thread) }

    // MARK: Writing to GitHub

    /// Submit Review…: shows what would be posted. Nothing is sent
    /// before the sheet's own Post.
    func startSubmit() {
        // One sheet at a time: a second one would post the same drafts.
        guard let pull, pull.pending == nil, composer == nil, submit == nil else { return }
        session.submit = ReviewSubmitViewModel(pull: pull, source: source) { [weak self] _ in
            guard let self else { return }
            self.session.submit = nil
            await self.readAgainAfterPosting(took: "The review is on GitHub.")
        }
    }

    /// "A review of yours waits on GitHub, not submitted, with 2
    /// comments…"
    nonisolated static func pendingNote(_ pending: PendingReview) -> String {
        let with = pending.comments == 0 ? "" : pending.comments == 1 ? ", with 1 comment" : ", with \(pending.comments) comments"
        return "A review of yours waits on GitHub, not submitted\(with). Submit or discard it there, then Read Again: until then Scry posts nothing on this pull request."
    }

    /// Cancel, or Close, in the sheet. A review being posted cannot be
    /// taken back: the sheet stays until GitHub answers. One GitHub
    /// took is read again as the sheet closes.
    func cancelSubmit() {
        guard let submit, !submit.sending else { return }
        if submit.taken {
            Task { await submit.close() }
        } else {
            session.submit = nil
        }
    }

    /// Whether a reply can be written in `thread`: not while a review
    /// of the user's waits on GitHub, which the reply would join,
    /// unseen.
    func canReply(_ thread: ReviewThread) -> Bool {
        thread.canReply && pull?.pending == nil
    }

    /// Reply, on a thread: its card shows a field.
    func startReply(_ thread: ReviewThread) {
        guard canReply(thread), threadSending == nil, composer == nil else { return }
        reply = ReplyDraft(thread: thread.id)
    }

    func cancelReply() {
        reply = nil
    }

    var canSendReply: Bool {
        guard let reply, threadSending == nil else { return false }
        return !reply.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    /// Post Reply: the reply shows at once in its thread, greyed, and
    /// GitHub's answer takes its place; nothing else is read again.
    func sendReply() async {
        guard canSendReply, let reply else { return }
        await session.sendReply(reply)
    }

    /// Resolve, or Unresolve, on a thread: the thread takes the state
    /// GitHub answers with.
    func setResolved(_ thread: ReviewThread, _ resolved: Bool) async {
        guard thread.canResolve, threadSending == nil else { return }
        if await session.send(for: thread.id, { try $0.resolveThread(id: thread.id, resolved: resolved) }) {
            review?.pullChanged()
        }
    }

    /// How reading the pull request again went.
    enum PullReread: Equatable {
        case read
        /// A branch moved, and the review cannot be read again while a
        /// comment is being written.
        case held
        case failed(String)
    }

    /// Asks GitHub once more for what changes on the pull request while
    /// it is reviewed, in one query: the threads, the review not
    /// submitted and the last review change in place, where the reader
    /// is. A branch that moved reads the whole review again.
    private func readPullLightly() async -> PullReread {
        let source = source
        let asked = request
        let file = selected
        let result = await Task.detached { () -> Result<(PullReading, [ReviewThread], [PlacedThread]), Error> in
            Result {
                let reading = try source.readPullAgain()
                guard reading == .inPlace else { return (reading, [], []) }
                return (reading, source.reviewThreads(), file.map { source.fileThreads(index: $0.index) } ?? [])
            }
        }.value
        switch result {
        case .failure(let failure):
            return .failed(failure.message)
        case .success((.moved, _, _)):
            guard let review else {
                await load()
                return .read
            }
            if await review.reloadOrHold() { return .read }
            return composer != nil ? .held : .failed(review.readError ?? "")
        case .success((_, let threads, let placed)):
            session.take(threads: threads)
            if request == asked, placed != fileThreads { fileThreads = placed }
            review?.pullChanged()
            return .read
        }
    }

    /// GitHub took a review: the drafts it carried left the comments,
    /// and the pull request is read again in place. When it cannot be
    /// for now, `took` says what GitHub has and the screen has not, so
    /// nothing is posted a second time.
    private func readAgainAfterPosting(took: String) async {
        if keepsComments { await reloadComments() }
        let reread = await readPullLightly()
        session.posted(took: took, read: reread == .read, writing: reread == .held)
    }

    /// Read Again: asks GitHub for the pull request once more.
    func readPullAgain() async {
        guard pull != nil, threadSending == nil, submit == nil else { return }
        switch await readPullLightly() {
        case .read: session.readAgain()
        case .held: break
        case .failed(let message): if !message.isEmpty { review?.failedToRead(message) }
        }
    }

    private func readThreads(of file: ChangesFile, asked: Int) async {
        guard !reviewThreads.isEmpty else { return }
        let source = source
        let placed = await Task.detached { source.fileThreads(index: file.index) }.value
        guard request == asked else { return }
        if placed != fileThreads { fileThreads = placed }
    }

    /// How many comments not done each file has, by path.
    var openComments: [String: Int] { session.openComments }

    /// What shows under the row `row` of the layout on screen: the
    /// comments whose last line it holds, and the composer of a new one.
    func cards(underRow row: Int) -> RowCards? {
        guard keepsComments || !threadsUnder.isEmpty,
              !commentsUnder.isEmpty || !findingsUnder.isEmpty || !threadsUnder.isEmpty || composer != nil, let diff
        else { return nil }
        let (old, new): (UInt32?, UInt32?)
        if layout == .unified {
            guard diff.unified.indices.contains(row) else { return nil }
            (old, new) = (diff.unified[row].old, diff.unified[row].new)
        } else {
            guard diff.rows.indices.contains(row) else { return nil }
            (old, new) = (diff.rows[row].old, diff.rows[row].new)
        }
        var cards = RowCards()
        for (number, oldSide) in [(old, true), (new, false)] {
            guard let number else { continue }
            let place = CommentPlace(oldSide: oldSide, line: Int(number))
            cards.comments += commentsUnder[place] ?? []
            cards.findings += findingsUnder[place] ?? []
            cards.threads += (threadsUnder[place] ?? []).compactMap(session.current)
            if let composer, composer.id == nil, composer.oldSide == oldSide, composer.lines.upperBound == place.line {
                cards.composer = true
            }
        }
        return cards.isEmpty ? nil : cards
    }

    /// ⌥⌘C and the Comment button: opens the composer under the
    /// selected lines.
    func commentSelection() {
        // One editor at a time: ⌘↩ is Save in one and Post Reply in the
        // other.
        guard canComment, let selection, composer == nil, reply == nil else { return }
        commentError = nil
        composer = CommentDraft(id: nil, oldSide: selectsOldSide, lines: selection, text: "")
    }

    /// Edit, on a saved comment: its card becomes the composer.
    func edit(_ placed: PlacedComment) {
        guard canComment, composer == nil, reply == nil else { return }
        commentError = nil
        composer = CommentDraft(
            id: placed.comment.id, oldSide: placed.comment.oldSide,
            lines: Int(placed.first)...Int(placed.last), text: placed.comment.text, start: placed.comment.text
        )
    }

    var canSaveComment: Bool {
        !(composer?.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ?? true)
    }

    /// "lines 10–13 · new side".
    var composerLines: String {
        guard let composer else { return "" }
        let lines = composer.lines.count == 1
            ? "line \(composer.lines.lowerBound)"
            : "lines \(composer.lines.lowerBound)–\(composer.lines.upperBound)"
        return "\(lines) · \(composer.oldSide ? "old" : "new") side"
    }

    /// In one commit of a review, the later commit that changes the
    /// lines being commented again: a comment there may be about code
    /// that is already gone.
    var composerLater: LaterLines? {
        guard let composer, composer.id == nil, !composer.oldSide else { return nil }
        return later.first { run in
            let lines = Int(run.first)...Int(run.first + run.count - 1)
            return lines.overlaps(composer.lines)
        }
    }

    /// ⌘↩: keeps the comment, on this Mac.
    func saveComment() async {
        guard canSaveComment, !savingComment, let composer, let selected else { return }
        // Written off the main thread: the store reads git.
        let source = source
        savingComment = true
        let saved = await Task.detached {
            Result {
                if let id = composer.id {
                    try source.editComment(id: id, text: composer.text)
                } else {
                    _ = try source.addComment(
                        index: selected.index, oldSide: composer.oldSide,
                        first: UInt32(composer.lines.lowerBound), last: UInt32(composer.lines.upperBound),
                        text: composer.text
                    )
                }
            }
        }.value
        savingComment = false
        if case .failure(let failure) = saved {
            commentError = failure.message
            return
        }
        commentError = nil
        self.composer = nil
        clearSelection()
        await reloadComments()
        await review?.reloadIfHeld()
    }

    /// Esc: closes the composer, after asking when text was typed.
    func cancelComment() {
        guard composer != nil else { return }
        if !asksBeforeDroppingComment() { discardComment() }
    }

    /// Text was typed in the composer and not saved.
    var hasTypedComment: Bool {
        guard let composer else { return false }
        return composer.text.trimmingCharacters(in: .whitespacesAndNewlines)
            != composer.start.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    /// Asks, as Esc does, before a comment being typed is dropped for
    /// something else; gives whether it asked, and then the window
    /// stays where it is.
    func asksBeforeDroppingComment() -> Bool {
        guard hasTypedComment else { return false }
        asksToDiscardComment = true
        return true
    }

    func discardComment() {
        composer = nil
        asksToDiscardComment = false
        commentError = nil
        if let review { Task { await review.reloadIfHeld() } }
    }

    func setDone(_ comment: LineComment, _ done: Bool) async {
        await changeComment { try $0.setCommentDone(id: comment.id, done: done) }
    }

    func delete(_ comment: LineComment) async {
        commentToDelete = nil
        await changeComment { try $0.deleteComment(id: comment.id) }
        // A finding it was kept from is a proposal again.
        await refreshAgentReview()
    }

    /// The comment ⌥⌘R marks done: the one not done on the selected
    /// lines, or the file's only one.
    var commentInHand: PlacedComment? {
        let open = fileComments.filter { !$0.comment.done }
        if let selection {
            return open.first { placed in
                placed.comment.oldSide == selectsOldSide && (Int(placed.first)...Int(placed.last)).overlaps(selection)
            }
        }
        return open.count == 1 ? open[0] : nil
    }

    func markCommentDone() async {
        guard composer == nil, let placed = commentInHand else { return }
        await setDone(placed.comment, true)
    }

    private func changeComment(_ action: @escaping @Sendable (ChangesSource) throws -> Void) async {
        let source = source
        let result = await Task.detached { Result { try action(source) } }.value
        switch result {
        case .success: commentError = nil
        case .failure(let failure): commentError = failure.message
        }
        await reloadComments()
    }

    /// Reads the review's comments and the open file's again.
    private func reloadComments() async {
        await session.readComments()
        if let selected { await readComments(of: selected, asked: request) }
    }

    private func readComments(of file: ChangesFile, asked: Int) async {
        let source = source
        let placed = await Task.detached { source.fileComments(index: file.index) }.value
        guard request == asked else { return }
        if placed != fileComments { fileComments = placed }
    }

    /// What the inspector's list is narrowed to.
    enum ItemFilter: String, CaseIterable, Sendable {
        /// What waits for the user: comments not done, pending findings.
        case all
        /// The user's comments not done.
        case mine
        /// The agent's findings: pending, and dismissed when shown.
        case findings
        /// The comments marked done.
        case done
        /// The pull request's threads, resolved or not.
        case threads
    }

    /// One line of the inspector's list: a comment of the user's, or a
    /// finding of the agent.
    struct ReviewItem: Identifiable, Equatable {
        enum Kind: Equatable {
            case comment(LineComment)
            case finding(ReviewFinding)
            case thread(ReviewThread)
        }

        let kind: Kind
        /// Its file is in the range on screen.
        let reachable: Bool

        var id: String {
            switch kind {
            case .comment(let comment): comment.id
            case .finding(let finding): finding.id
            case .thread(let thread): thread.id
            }
        }

        var path: String {
            switch kind {
            case .comment(let comment): comment.path
            case .finding(let finding): finding.path
            case .thread(let thread): thread.path
            }
        }

        var first: UInt32 {
            switch kind {
            case .comment(let comment): comment.first
            case .finding(let finding): finding.first
            case .thread(let thread): thread.first
            }
        }

        var last: UInt32 {
            switch kind {
            case .comment(let comment): comment.last
            case .finding(let finding): finding.last
            case .thread(let thread): thread.last
            }
        }

        var text: String {
            switch kind {
            case .comment(let comment): comment.text
            case .finding(let finding): finding.text
            case .thread(let thread): thread.comments.first?.text ?? ""
            }
        }

        /// "open", "2 replies".
        static func replies(_ thread: ReviewThread) -> String {
            switch thread.comments.count {
            case ...1: "open"
            case 2: "1 reply"
            default: "\(thread.comments.count - 1) replies"
            }
        }

        /// "SyncEngine.swift:14–16".
        var label: String {
            let name = URL(fileURLWithPath: path).lastPathComponent
            if last == 0 { return name }
            return first == last ? "\(name):\(first)" : "\(name):\(first)–\(last)"
        }

        /// "draft", "done", "pending", "dismissed"; "not in this range"
        /// for one whose file the range does not change.
        var state: String {
            switch kind {
            case .comment(let comment): comment.done ? "done" : reachable ? "draft" : "not in this range"
            case .finding(let finding):
                finding.state == .dismissed ? "dismissed" : reachable ? "pending" : "not in this range"
            case .thread(let thread):
                thread.resolved ? "resolved" : reachable ? Self.replies(thread) : "not in this range"
            }
        }
    }

    /// The comments, findings and threads for the inspector, in reading order:
    /// the files as listed, then the lines.
    var reviewItems: [ReviewItem] {
        let places = Dictionary(files.enumerated().map { ($1.path, $0) }, uniquingKeysWith: { first, _ in first })
        let comments = reviewComments
            .filter { comment in
                switch itemFilter {
                case .all, .mine: !comment.done
                case .findings, .threads: false
                case .done: comment.done
                }
            }
            .map { ReviewItem(kind: .comment($0), reachable: places[$0.path] != nil) }
        let findings = (agentReview?.findings ?? [])
            .filter { finding in
                switch (itemFilter, finding.state) {
                case (.all, .pending), (.findings, .pending): true
                case (.findings, .dismissed): showsDismissedFindings
                default: false
                }
            }
            .map { ReviewItem(kind: .finding($0), reachable: places[$0.path] != nil) }
        let threads = reviewThreads
            .filter { thread in
                switch itemFilter {
                case .all: !thread.resolved
                case .threads: true
                case .mine: !thread.resolved && thread.comments.first?.mine == true
                case .findings, .done: false
                }
            }
            .map { ReviewItem(kind: .thread($0), reachable: places[$0.path] != nil) }
        // Stable: a finding, a comment and a thread on the same lines
        // keep this order.
        return (findings + comments + threads).enumerated()
            .sorted { one, other in
                let (a, b) = (one.element, other.element)
                let (placeA, placeB) = (places[a.path] ?? Int.max, places[b.path] ?? Int.max)
                if placeA != placeB { return placeA < placeB }
                if a.path != b.path { return a.path < b.path }
                if a.first != b.first { return a.first < b.first }
                return one.offset < other.offset
            }
            .map(\.element)
    }

    /// The user's comments to deal with.
    var mineCount: Int { session.mineCount }
    var doneCommentCount: Int { session.doneCommentCount }

    /// A click on a comment in the inspector: opens its file and scrolls
    /// to it.
    func show(_ comment: LineComment) async {
        guard composer == nil else { return }
        session.itemShown = comment.id
        if selected?.path == comment.path, let placed = fileComments.first(where: { $0.comment.id == comment.id }) {
            scroll(to: placed)
            return
        }
        guard let file = files.first(where: { $0.path == comment.path }) else { return }
        commentToShow = comment.id
        await select(file)
    }

    private func scroll(to placed: PlacedComment) {
        scroll(toLine: placed.last, oldSide: placed.comment.oldSide)
    }

    private func scroll(toLine number: UInt32, oldSide old: Bool) {
        guard let diff else { return }
        lineRow = layout == .unified
            ? diff.unified.firstIndex { (old ? $0.old : $0.new) == number }
            : diff.rows.firstIndex { (old ? $0.old : $0.new) == number }
        scrollRequest += 1
    }

    /// "12 min ago", from when a comment was written.
    func age(of comment: LineComment) -> String {
        Moment.relative(comment.edited ?? comment.created, now: now())
    }

    // MARK: The agent on a comment

    /// How long an opinion, or a plan, waits before Scry says no answer
    /// came: the session's numbers.
    static let opinionPatience = ReviewSessionModel.opinionPatience
    static let planPatience = ReviewSessionModel.planPatience

    typealias AdviceShown = ReviewSessionModel.AdviceShown

    /// The agent can be asked about a comment: this is a range of a
    /// branch's review, with Explain on in Settings.
    var canAskAdvice: Bool { session.canAskAgent }

    func adviceShown(_ subject: String, plan: Bool) -> AdviceShown? { session.adviceShown(subject, plan: plan) }
    func adviceEarlier(_ subject: String, plan: Bool) -> AdviceAnswer? { session.adviceEarlier(subject, plan: plan) }
    func adviceIsAsked(_ subject: String, plan: Bool) -> Bool { session.adviceIsAsked(subject, plan: plan) }
    var proposedPlanCount: Int { session.proposedPlanCount }
    var planNote: String? { session.planNote }
    func refreshAdvice() async { await session.refreshAdvice() }
    func askOpinion(_ subject: String) async { await session.askOpinion(subject) }
    func askPlan(_ subject: String) async { await session.askPlan(subject) }
    func cancelAdvice(_ subject: String, plan: Bool) async { await session.cancelAdvice(subject, plan: plan) }
    func forgetAdvice(_ subject: String, plan: Bool) async { await session.forgetAdvice(subject, plan: plan) }

    // MARK: The agent's review

    /// How long a review waits before Scry says no answer came.
    ///
    /// Half an hour: the agent reads every file whole and follows its
    /// callers, which takes ten minutes on a branch of seventy files.
    /// The core's own number: after that long, the ask is no longer told
    /// to a session.
    static let reviewPatience = TimeInterval(reviewPatienceSeconds())

    /// What the "Agent review" block shows.
    enum ReviewState: Equatable {
        case notAsked(watching: Bool)
        /// Asked, a session watching.
        case waiting(seconds: Int, range: String)
        /// Asked, nobody watching: the ask waits for a session.
        case noSession(range: String)
        /// Asked half an hour ago and nothing came: a session opened now
        /// would not be told of it.
        case noAnswer
        case answered(AgentReviewAnswer)
        /// Claude Code could not review: the problem it met.
        case failed(AgentReviewAnswer)
        /// The branch moved since the answer.
        case stale(AgentReviewAnswer)
    }

    /// The agent can be asked for a review: this is a range of a
    /// branch's review, with Explain on in Settings.
    var canReviewWithAgent: Bool { session.canAskAgent }

    var reviewState: ReviewState? {
        guard canReviewWithAgent, let agentReview, agentReview.available else { return nil }
        if let asked = agentReview.askedAt {
            let range = agentReview.askedRange ?? ""
            let waited = max(session.reviewNow.timeIntervalSince1970 - Double(asked) / 1000, 0)
            if waited >= Self.reviewPatience { return .noAnswer }
            return agentReview.watching ? .waiting(seconds: Int(waited), range: range) : .noSession(range: range)
        }
        guard let answer = agentReview.answer else { return .notAsked(watching: agentReview.watching) }
        if answer.failed { return .failed(answer) }
        return answer.stale ? .stale(answer) : .answered(answer)
    }

    /// A review is asked and not answered yet.
    var reviewIsAsked: Bool { agentReview?.askedAt != nil }

    /// "Claude Code is reviewing · 2 min", for the status bar.
    var reviewingNote: String? {
        guard case .waiting(let seconds, _) = reviewState else { return nil }
        return seconds < 60 ? "Claude Code is reviewing" : "Claude Code is reviewing · \(seconds / 60) min"
    }

    /// "All changes: 7 commits, 10 files", what a review would read.
    var reviewScope: String {
        let count = files.count == 1 ? "1 file" : "\(files.count) files"
        guard let review, range == .all else { return "\(rangeLabel): \(count)" }
        return "\(rangeLabel): \(review.commitsText), \(count)"
    }

    /// The range on screen in the window's words: "Commit 2 of 7".
    private var rangeLabel: String { range.label(of: review?.commitCount ?? 0) }

    /// Reads where the agent's review stands again: the window does it
    /// every second, since the agent answers from outside.
    func refreshAgentReview() async {
        let changed = await session.refreshAgentReview()
        if changed, let selected, diff != nil { await readFindings(of: selected, asked: request) }
    }

    private func readFindings(of file: ChangesFile, asked: Int) async {
        let source = source
        let placed = await Task.detached { source.fileFindings(index: file.index) }.value
        guard request == asked else { return }
        if placed != fileFindings { fileFindings = placed }
    }

    private func groupFindings() {
        let shown = fileFindings.filter {
            $0.finding.state == .pending || (showsDismissedFindings && $0.finding.state == .dismissed)
        }
        let grouped = Dictionary(grouping: shown) {
            CommentPlace(oldSide: $0.finding.oldSide, line: Int($0.last))
        }
        if grouped != findingsUnder { findingsUnder = grouped }
    }

    /// How many pending findings each file has, by path.
    var pendingFindings: [String: Int] { session.pendingFindings }
    var pendingFindingCount: Int { session.pendingFindingCount }
    var dismissedFindingCount: Int { session.dismissedFindingCount }

    /// "6 findings on All changes: 1 high, 3 medium, 2 low." What the
    /// agent found in its last answer, whatever was done with it since,
    /// then how many findings of earlier answers are still shown: those
    /// the user had not decided on when the last answer came.
    var findingsSummary: String {
        guard let agentReview, let answer = agentReview.answer else { return "" }
        let findings = agentReview.findings.filter { !$0.earlier }
        let kept = agentReview.findings.count - findings.count
        let earlier = kept == 0 ? "" : " \(kept) from an earlier review still \(kept == 1 ? "waits" : "wait")."
        guard !findings.isEmpty else { return "No finding on \(answer.range).\(earlier)" }
        let count = findings.count == 1 ? "1 finding" : "\(findings.count) findings"
        let severities: [(FindingSeverity, String)] = [(.high, "high"), (.medium, "medium"), (.low, "low")]
        let parts = severities.compactMap { severity, word -> String? in
            let found = findings.count { $0.severity == severity }
            return found == 0 ? nil : "\(found) \(word)"
        }
        return "\(count) on \(answer.range): \(parts.joined(separator: ", ")).\(earlier)"
    }

    /// ⌃⌘P and Review with Claude: asks the agent to review the range on
    /// screen.
    func reviewWithAgent() async {
        await session.askReview(range: rangeLabel)
        await readFindingsAgain()
    }

    func cancelReview() async {
        await changeFindings { try $0.cancelReview() }
    }

    /// Keep as My Comment: the finding becomes a private draft.
    func keep(_ finding: ReviewFinding) async {
        guard composer == nil else { return }
        let comment = await session.changeFindings { try $0.keepFinding(id: finding.id) }
        // The next and previous keys go on from the comment it became.
        if let comment, session.itemShown == finding.id { session.itemShown = comment }
        await readFindingsAgain()
        await reloadComments()
    }

    func dismiss(_ finding: ReviewFinding) async {
        await changeFindings { try $0.dismissFindings(ids: [finding.id]) }
    }

    func restore(_ finding: ReviewFinding) async {
        await changeFindings { try $0.restoreFinding(id: finding.id) }
    }

    func dismissPendingFindings() async {
        let pending = (agentReview?.findings ?? []).filter { $0.state == .pending }.map(\.id)
        guard !pending.isEmpty else { return }
        await changeFindings { try $0.dismissFindings(ids: pending) }
    }

    private func changeFindings(_ action: @escaping @Sendable (ChangesSource) throws -> Void) async {
        await session.changeFindings(action)
        await readFindingsAgain()
    }

    /// The open file's findings, read again after the review's changed.
    private func readFindingsAgain() async {
        if let selected, diff != nil, canReviewWithAgent { await readFindings(of: selected, asked: request) }
    }

    /// The finding ⌥⌘Y keeps and ⌥⌘⌫ dismisses: the one last gone to,
    /// the pending one on the selected lines, or the file's only one.
    var findingInHand: PlacedFinding? {
        let pending = fileFindings.filter { $0.finding.state == .pending }
        if let selection {
            let onLines = pending.first { placed in
                placed.finding.oldSide == selectsOldSide && (Int(placed.first)...Int(placed.last)).overlaps(selection)
            }
            if let onLines { return onLines }
        }
        if let shown = pending.first(where: { $0.finding.id == itemShown }) { return shown }
        return pending.count == 1 ? pending[0] : nil
    }

    func keepFindingInHand() async {
        guard let placed = findingInHand else { return }
        await keep(placed.finding)
    }

    func dismissFindingInHand() async {
        guard let placed = findingInHand else { return }
        await dismiss(placed.finding)
    }

    /// A click on an item of the inspector's list: opens its file and
    /// scrolls to it.
    func show(_ item: ReviewItem) async {
        switch item.kind {
        case .comment(let comment): await show(comment)
        case .finding(let finding): await show(finding)
        case .thread(let thread): await show(thread)
        }
    }

    func show(_ thread: ReviewThread) async {
        guard composer == nil else { return }
        session.itemShown = thread.id
        session.unfold(thread)
        if selected?.path == thread.path, let placed = fileThreads.first(where: { $0.thread.id == thread.id }) {
            scroll(toLine: placed.last, oldSide: thread.oldSide)
            return
        }
        guard let file = files.first(where: { $0.path == thread.path }) else { return }
        threadToShow = thread.id
        await select(file)
    }

    func show(_ finding: ReviewFinding) async {
        guard composer == nil else { return }
        session.itemShown = finding.id
        if selected?.path == finding.path, let placed = fileFindings.first(where: { $0.finding.id == finding.id }) {
            scroll(toLine: placed.last, oldSide: finding.oldSide)
            return
        }
        guard let file = files.first(where: { $0.path == finding.path }) else { return }
        findingToShow = finding.id
        await select(file)
    }

    /// ⇧⌥⌘↓ and ⇧⌥⌘↑: the next comment or finding of the inspector's
    /// list, or the previous one, around its ends.
    func stepItem(forward: Bool) async {
        let items = reviewItems.filter(\.reachable)
        guard !items.isEmpty, composer == nil else { return }
        let next: Int
        if let at = items.firstIndex(where: { $0.id == itemShown }) {
            next = (at + (forward ? 1 : items.count - 1)) % items.count
        } else {
            next = forward ? 0 : items.count - 1
        }
        await show(items[next])
    }

    var canStepItems: Bool { reviewItems.contains(where: \.reachable) && composer == nil }


    // MARK: Inspector

    /// The window can have an inspector: not git difftool's, which has
    /// one file and nothing to say of it.
    var canShowInspector: Bool { !header.reduced }

    /// The inspector is beside the file.
    var showsInspector: Bool { canShowInspector && inspectorShown && selected != nil }

    /// With lines selected the inspector is about them; otherwise about
    /// the file, with its explanations below.
    var inspectorIsAboutLines: Bool { showsExplainInspector && selection != nil }

    /// The key and the toolbar's button.
    func toggleInspector() {
        guard canShowInspector else { return }
        inspectorShown.toggle()
    }

    /// Reads the open file's sizes and last commit, off the main thread.
    private func readFacts(_ file: ChangesFile) {
        guard canShowInspector else { return }
        let source = source
        let asked = request
        Task { [weak self] in
            let facts = await Task.detached { source.fileFacts(index: file.index) }.value
            guard let self, self.request == asked else { return }
            self.facts = facts
        }
    }

    /// "File": the state, the lines, the sizes and the last commit, each
    /// when there is one to say.
    var fileFacts: [Fact] {
        guard let selected else { return [] }
        var rows = [Fact(title: "State", value: Self.stateName(selected))]
        if let added = selected.added, let removed = selected.removed, added + removed > 0 {
            // As the list's counts: no "−0".
            let lines = [added > 0 ? "+\(added)" : nil, removed > 0 ? "−\(removed)" : nil]
            rows.append(Fact(title: "Lines", value: lines.compactMap { $0 }.joined(separator: " ")))
        }
        if let facts {
            let sizes = [facts.oldSize, facts.newSize].compactMap { $0 }.map { Self.size($0) }
            if !sizes.isEmpty { rows.append(Fact(title: "Size", value: sizes.joined(separator: " → "))) }
            if let commit = facts.lastCommit {
                let when = Moment.relative(UInt64(max(commit.time, 0)) * 1000)
                rows.append(Fact(
                    title: "Last commit", value: "\(commit.shortId) · \(when)",
                    help: "\(commit.subject)\n\(commit.author)"
                ))
            }
        }
        return rows
    }

    /// "Changes in this file": one row per block.
    var changeRows: [ChangeRow] {
        guard let diff else { return [] }
        return diff.changes.enumerated().map { index, change in
            let first = Int(change.firstLine)
            let line = diff.unified.indices.contains(first) ? diff.unified[first] : nil
            let number = line.flatMap { $0.new ?? $0.old }.map(Int.init) ?? 0
            // The block's first line that is not blank: an empty line says
            // nothing of where the block is.
            let block = diff.unified.dropFirst(first).prefix(Int(change.added + change.removed))
            let text = block.lazy.compactMap { line -> String? in
                let side = line.kind == .removed ? diff.oldLines : diff.newLines
                let at = Int((line.kind == .removed ? line.old : line.new) ?? 0) - 1
                guard side.indices.contains(at) else { return nil }
                let text = side[at].text.trimmingCharacters(in: .whitespaces)
                return text.isEmpty ? nil : text
            }.first ?? ""
            return ChangeRow(
                id: index, line: number, text: text, added: Int(change.added), removed: Int(change.removed)
            )
        }
    }

    /// The strip beside `line`, and its explanation's id.
    func strip(line: Int) -> (kind: ExplainStrip, id: String)? {
        guard canExplainLines,
              let item = explanations?.items.first(where: { Int($0.first) <= line && line <= Int($0.last) })
        else { return nil }
        if item.stale || item.answer?.failed == true { return (.stale, item.id) }
        return (item.askedAt != nil ? .waiting : .answered, item.id)
    }

    /// The explanation is shown whole in the inspector.
    func isOpen(_ explained: ExplainedLines) -> Bool {
        openExplanation == explained.id || explanations?.items.count == 1
            || (openExplanation == nil && currentExplanation?.id == explained.id)
    }

    /// ⌃⌘E and the Explain buttons: asks about the selected lines, again
    /// when they are explained already.
    func explainSelection() async {
        guard canExplainLines, let selection else { return }
        // The answer is read in the inspector.
        inspectorShown = true
        await ask(selection)
    }

    func askAgain(_ item: LineExplanation) async {
        await ask(Int(item.first)...Int(item.last))
    }

    private func ask(_ lines: ClosedRange<Int>) async {
        guard canExplainLines, let selected else { return }
        // Written off the main thread: the store reads git.
        let source = source
        let asked = await Task.detached {
            Result {
                try source.askLines(
                    index: selected.index, first: UInt32(lines.lowerBound), last: UInt32(lines.upperBound)
                )
            }
        }.value
        switch asked {
        case .success(let id):
            openExplanation = id
            explainError = nil
        case .failure(let failure):
            explainError = failure.message
        }
        await refreshExplanations()
        // The ask covers the explanations it touched: so does the selection.
        if selection != nil, let item = explanations?.items.first(where: { $0.id == openExplanation }) {
            selection = Int(item.first)...Int(item.last)
        }
    }

    /// Takes back a waiting ask; its last answer stays.
    func cancelExplain(_ item: LineExplanation) async {
        await change { try $0.cancelLines(index: $1, id: item.id) }
    }

    /// Removes an explanation.
    func forgetExplanation(_ item: LineExplanation) async {
        await change { try $0.forgetLines(index: $1, id: item.id) }
    }

    private func change(_ action: @escaping @Sendable (ChangesSource, UInt32) throws -> Void) async {
        guard let selected else { return }
        let (source, index) = (source, selected.index)
        let result = await Task.detached { Result { try action(source, index) } }.value
        switch result {
        case .success: explainError = nil
        case .failure(let failure): explainError = failure.message
        }
        await refreshExplanations()
    }

    /// A click on an explanation's lines in the inspector: selects them
    /// and scrolls there.
    func show(_ item: LineExplanation) {
        selection = Int(item.first)...Int(item.last)
        selectionAnchor = Int(item.first)
        openExplanation = item.id
        inspectorShown = true
        lineRow = row(ofLine: Int(item.first))
        scrollRequest += 1
    }

    /// A click on a folded explanation, or on its strip in the code:
    /// shows it whole.
    func open(_ id: String) {
        openExplanation = id
        inspectorShown = true
    }

    func toggleExpanded(_ id: String) {
        expandedExplanations.formSymmetricDifference([id])
    }

    /// "Line 10", "Lines 10–18".
    nonisolated static func linesLabel(_ lines: ClosedRange<Int>) -> String {
        lines.count == 1 ? "Line \(lines.lowerBound)" : "Lines \(lines.lowerBound)–\(lines.upperBound)"
    }

    /// Shows a selection and explanations given at once, for previews.
    func showNow(selection: ClosedRange<Int>?, explanations: LineExplanations, open: String? = nil) {
        pollsExplanations = false
        self.selection = selection
        self.explanations = explanations
        openExplanation = open
    }

    // MARK: git difftool's files

    /// "File 2 of 13".
    var queueLabel: String? {
        queue.map { "File \($0.place) of \($0.total)" }
    }

    /// Closes the window: git opens its next file.
    func nextInQueue() {
        leaveQueue(false)
    }

    /// Closes the window and tells git to open no other file.
    func stopQueue() {
        leaveQueue(true)
    }

    // MARK: Shortcut hints

    /// The toolbar's shortcuts, in its order, for the hints while ⌘ is held.
    var toolbarHints: [Shortcut] {
        var shortcuts: [Shortcut] = []
        if canGoToPreviousChange { shortcuts.append(.previousChange) }
        if canGoToNextChange { shortcuts.append(.nextChange) }
        shortcuts.append(.changesLayout)
        if canBlame { shortcuts.append(.blame) }
        if canShowHistory { shortcuts.append(.history) }
        if canExplainLines, selection != nil { shortcuts.append(.explainLines) }
        if !header.reduced { shortcuts.append(.refreshChanges) }
        if canShowInspector { shortcuts.append(.toggleInspector) }
        return shortcuts
    }

    /// The shortcuts whose control is too small for a badge, or that have
    /// none, for the hint strip while ⌘ is held.
    var hintStrip: [Shortcut] {
        var shortcuts: [Shortcut] = []
        if canGoToPreviousFile { shortcuts.append(.previousFile) }
        if canGoToNextFile { shortcuts.append(.nextFile) }
        if canMarkViewed, selected != nil { shortcuts.append(.viewed) }
        if canComment, selection != nil, composer == nil { shortcuts.append(.commentLines) }
        if commentInHand != nil, composer == nil { shortcuts.append(.markCommentDone) }
        if canReviewWithAgent, !reviewIsAsked { shortcuts.append(.reviewWithClaude) }
        if findingInHand != nil, composer == nil {
            shortcuts.append(.keepFinding)
            shortcuts.append(.dismissFinding)
        }
        if canStepItems {
            shortcuts.append(.previousItem)
            shortcuts.append(.nextItem)
        }
        if !header.singleFile { shortcuts.append(.filterFiles) }
        if offersNoise { shortcuts.append(.hideNoise) }
        if review != nil {
            shortcuts.append(.reviewRange)
            if canGoToPreviousCommit { shortcuts.append(.previousCommit) }
            if canGoToNextCommit { shortcuts.append(.nextCommit) }
        }
        if !header.reduced { shortcuts.append(.openRepository) }
        shortcuts.append(.keyboardShortcuts)
        return shortcuts
    }

    /// "Against HEAD · branch feature/offline-sync".
    var scopeDetail: String {
        guard let branch = header.branch else { return header.detail }
        return "\(header.detail) · branch \(branch)"
    }

    /// "12 files · +96 −31"; binary files count for no line.
    var listSummary: String {
        let added = files.compactMap(\.added).reduce(0, +)
        let removed = files.compactMap(\.removed).reduce(0, +)
        return "\(Self.count(files.count, "file")) · +\(added) −\(removed)"
    }

    /// "4 of 12", the selected file's place in the list.
    var filePosition: String? {
        let files = listed
        guard let selected, let index = files.firstIndex(of: selected) else { return nil }
        return "\(index + 1) of \(files.count)"
    }

    var canGoToPreviousFile: Bool { neighbour(-1) != nil }
    var canGoToNextFile: Bool { neighbour(1) != nil }

    func previousFile() async {
        if let file = neighbour(-1) { await select(file) }
    }

    func nextFile() async {
        if let file = neighbour(1) { await select(file) }
    }

    private func neighbour(_ step: Int) -> ChangesFile? {
        let files = listed
        guard let selected else { return nil }
        if let index = files.firstIndex(of: selected) {
            let target = index + step
            return files.indices.contains(target) ? files[target] : nil
        }
        // The open file is not listed (filtered out, or hidden as noise):
        // the next listed one after its place among all the files.
        let order = Dictionary(self.files.enumerated().map { ($1.path, $0) }, uniquingKeysWith: { first, _ in first })
        guard let place = order[selected.path] else { return nil }
        return step > 0
            ? files.first { (order[$0.path] ?? 0) > place }
            : files.last { (order[$0.path] ?? 0) < place }
    }

    // MARK: The file

    /// Shows `file`, read off the main thread. A large file comes without
    /// colours and word marks unless `allMarks` asks for them.
    func select(_ file: ChangesFile?, allMarks: Bool = false, at change: Int = 0) async {
        // The same file read again keeps the comment being written;
        // another one asks before it takes its place.
        let again = file != nil && file?.path == selected?.path && file?.group == selected?.group
        if !again, asksBeforeDroppingComment() { return }
        request += 1
        let asked = request
        selected = file
        currentChange = 0
        atFileEdge = nil
        clearSelection()
        lineRow = nil
        explanations = nil
        openExplanation = nil
        explainError = nil
        self.allMarks = allMarks
        facts = nil
        later = []
        fileComments = []
        fileFindings = []
        fileThreads = []
        if !again { composer = nil }
        commentError = nil
        if let file { arrived[file.path] = nil }
        // A file reached from the keyboard is shown in the list too.
        if let group = file?.group { collapsed.remove(group) }
        if let file { openFolders(of: file) }
        guard let file else {
            content = .none
            restartBlame()
            return
        }
        // The last file stays on screen while the next one is read, unless
        // reading takes long enough to be noticed.
        let source = source
        let read = Task.detached { Self.read(file, from: source, allMarks: allMarks) }
        let slow = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(150))
            guard !Task.isCancelled, let self, self.request == asked else { return }
            self.content = .loading
        }
        let result = await read.value
        slow.cancel()
        guard request == asked else { return }
        content = result
        restartBlame()
        readFacts(file)
        if case .text(let diff) = result, !diff.changes.isEmpty {
            currentChange = min(max(change, 0), diff.changes.count - 1)
        }
        scrollRequest += 1
        // A later request owns what follows: its comment or finding to
        // show is not this one's to forget.
        if keepsComments, case .text = result {
            await readComments(of: file, asked: asked)
            guard request == asked else { return }
            if let id = commentToShow, let placed = fileComments.first(where: { $0.comment.id == id }) {
                scroll(to: placed)
            }
        }
        commentToShow = nil
        if canReviewWithAgent, case .text = result {
            await readFindings(of: file, asked: asked)
            guard request == asked else { return }
            if let id = findingToShow, let placed = fileFindings.first(where: { $0.finding.id == id }) {
                scroll(toLine: placed.last, oldSide: placed.finding.oldSide)
            }
        }
        findingToShow = nil
        if case .text = result {
            await readThreads(of: file, asked: asked)
            guard request == asked else { return }
            if let id = threadToShow, let placed = fileThreads.first(where: { $0.thread.id == id }) {
                scroll(toLine: placed.last, oldSide: placed.thread.oldSide)
            }
        }
        threadToShow = nil
        if review != nil, range != .all, case .text = result {
            let found = await Task.detached { source.changedLater(index: file.index) }.value
            if request == asked { later = found }
        }
    }

    /// What the file area shows for `file`.
    private nonisolated static func read(_ file: ChangesFile, from source: ChangesSource, allMarks: Bool) -> Content {
        do {
            switch try source.fileDiff(index: file.index, allMarks: allMarks) {
            case .text(let diff): return .text(diff)
            case .binary(let old, let new): return .binary(old: old, new: new)
            case .submodule: return .submodule
            case .conflicted: return .conflicted
            }
        } catch {
            return .failed(error.message)
        }
    }

    /// Reads the list and the file at `path` (the first one without) on
    /// the calling thread, for previews, which are drawn once.
    func loadNow(select path: String? = nil) {
        loadingFiles = false
        do {
            files = try source.files()
        } catch {
            listError = error.message
            return
        }
        selected = files.first { $0.path == path } ?? files.first
        if let selected {
            content = Self.read(selected, from: source, allMarks: false)
        }
        if blameSwitch.isOn, canBlame, let selected, let diff,
           let read = try? source.blameSource(index: selected.index) {
            read.read()
            let blame = BlameReading(source: read, lineCount: diff.newLines.count)
            blame.take()
            self.blame = blame
        }
    }

    /// The design's "Turn On for This File": colours and word marks on a
    /// large file.
    func turnOnMarks() async {
        await select(selected, allMarks: true, at: currentChange)
    }

    /// Opens the conflicted file in the merge editor.
    func openInMergeEditor() {
        guard let selected else { return }
        openConflicted(selected.path)
    }

    var diff: TextDiffInfo? {
        if case .text(let diff) = content { return diff }
        return nil
    }

    /// How many rows the file area draws in the current layout.
    var rowCount: Int {
        guard let diff else { return 0 }
        return layout == .unified ? diff.unified.count : diff.rows.count
    }

    /// The widest line number of either side, in digits: the gutter's width.
    var numberDigits: Int {
        guard let diff else { return 1 }
        return max(String(max(diff.oldLines.count, diff.newLines.count)).count, 3)
    }

    // MARK: Changes

    var changeCount: Int { diff?.changes.count ?? 0 }

    /// "Change 2 of 6", or "No change" for a file only renamed.
    var changeCounter: String {
        guard diff != nil else { return "" }
        return changeCount == 0 ? "No change" : "Change \(currentChange + 1) of \(changeCount)"
    }

    var canGoToPreviousChange: Bool { currentChange > 0 || canGoToPreviousFile }
    var canGoToNextChange: Bool { currentChange < changeCount - 1 || canGoToNextFile }

    /// The next block; past the last one, a first press says so and a
    /// second goes to the next file, so the file does not change under a
    /// key held a moment too long.
    ///
    /// A file with no block to stop on (binary, only renamed, a
    /// repository of its own) is passed at the first press.
    func nextChange() async {
        guard changeCount > 0 else { return await nextFile() }
        if currentChange < changeCount - 1 {
            go(to: currentChange + 1)
        } else if atFileEdge == .last {
            await nextFile()
        } else if canGoToNextFile {
            atFileEdge = .last
        }
    }

    func previousChange() async {
        guard changeCount > 0 else {
            if let file = neighbour(-1) { await select(file, at: .max) }
            return
        }
        if currentChange > 0 {
            go(to: currentChange - 1)
        } else if atFileEdge == .first, let file = neighbour(-1) {
            // Arriving from below: on the file's last block.
            await select(file, at: .max)
        } else if canGoToPreviousFile {
            atFileEdge = .first
        }
    }

    /// Goes to a block, from the change map.
    func go(to change: Int) {
        guard change >= 0, change < changeCount else { return }
        currentChange = change
        atFileEdge = nil
        lineRow = nil
        scrollRequest += 1
    }

    /// The row to scroll to for the current block, in the current layout.
    var scrollTarget: Int? {
        if let lineRow { return lineRow }
        guard let diff, diff.changes.indices.contains(currentChange) else { return nil }
        let change = diff.changes[currentChange]
        return Int(layout == .unified ? change.firstLine : change.firstRow)
    }

    /// The rows of the current block in the current layout, to tint its
    /// gutter.
    var currentRows: Range<Int> {
        guard let diff, diff.changes.indices.contains(currentChange) else { return 0..<0 }
        let change = diff.changes[currentChange]
        if layout == .unified {
            let start = Int(change.firstLine)
            return start..<start + Int(change.added + change.removed)
        }
        let start = Int(change.firstRow)
        return start..<start + Int(change.rowCount)
    }

    var changeMap: [MapMark] {
        guard let diff, rowCount > 0 else { return [] }
        let total = Double(rowCount)
        return diff.changes.enumerated().map { index, change in
            let lines = Double(change.added + change.removed)
            let (start, length) = layout == .unified
                ? (Double(change.firstLine), lines)
                : (Double(change.firstRow), Double(change.rowCount))
            return MapMark(
                id: index,
                start: start / total,
                length: length / total,
                removedShare: lines > 0 ? Double(change.removed) / lines : 0,
                current: index == currentChange
            )
        }
    }

    // MARK: Words

    /// "6 changes · +16 −7", under the file.
    var status: String {
        switch content {
        case .text(let diff):
            if let atFileEdge {
                let edge = atFileEdge == .last ? "Last" : "First"
                let file = atFileEdge == .last ? "next" : "previous"
                return "\(edge) change · press again for the \(file) file"
            }
            if let viewedError { return viewedError }
            let reading = (blame?.status.map { " · \($0)" } ?? "")
                + (selection.map { " · \(Self.linesLabel($0)) selected" } ?? "")
            if diff.changes.isEmpty { return "No change in the content" + reading }
            return "\(Self.count(diff.changes.count, "change")) · +\(diff.added) −\(diff.removed)" + reading
        case .binary: return "Binary file"
        case .conflicted: return "Conflicted"
        case .submodule: return "A repository of its own"
        case .none, .loading, .failed: return ""
        }
    }

    /// "Swift", when Scry has a grammar for the file.
    var language: String? { diff?.language }

    /// The line under the compare bar, when the file needs one.
    var notice: String? {
        guard let selected, let diff else { return nil }
        if diff.large {
            let lines = max(diff.oldLines.count, diff.newLines.count).formatted()
            return "Large file (\(lines) lines): syntax colours and word marks are off, so it stays fast. Added and removed lines are still coloured."
        }
        switch selected.state {
        case .added, .untracked: return "New file: every line is added."
        case .deleted: return "Deleted: every line is removed."
        case .renamed where diff.changes.isEmpty:
            return "Renamed from \(selected.oldPath ?? ""). The content is the same."
        default:
            break
        }
        if diff.oldMissingFinalNewline != diff.newMissingFinalNewline {
            let side = diff.newMissingFinalNewline ? "new" : "old"
            return "The \(side) side's last line has no line ending."
        }
        return nil
    }

    /// What to show in place of the list or the file when there is none.
    var emptyMessage: String {
        if let emptyText { return emptyText }
        return "Nothing to show. No file differs: \(header.sentence.prefix(1).lowercased() + header.sentence.dropFirst())."
    }

    /// The letter in a file's badge: never colour alone.
    static func badge(_ file: ChangesFile) -> String {
        if file.binary { return "B" }
        switch file.state {
        case .added: return "A"
        case .modified: return "M"
        case .deleted: return "D"
        case .renamed: return "R"
        case .untracked: return "U"
        case .typeChanged: return "T"
        case .conflicted: return "!"
        }
    }

    /// The badge's word, for its tooltip and VoiceOver.
    static func stateName(_ file: ChangesFile) -> String {
        if file.binary { return "Binary" }
        switch file.state {
        case .added: return "Added"
        case .modified: return "Modified"
        case .deleted: return "Deleted"
        case .renamed: return "Renamed"
        case .untracked: return "Untracked"
        case .typeChanged: return "Type changed"
        case .conflicted: return "Conflicted"
        }
    }

    /// The second line of a file's row: its folder, then what is unusual
    /// about it.
    static func detail(_ file: ChangesFile, arrival: Arrival? = nil, folder: Bool = true) -> String {
        // What happened since the file was viewed or listed comes first.
        if file.viewed == .changedSince { return "changed since viewed" }
        var parts: [String] = []
        if arrival == .new { parts.append("new") }
        // Under its folder's row, the folder is already said.
        if folder, !file.directory.isEmpty { parts.append(file.directory) }
        if let oldPath = file.oldPath {
            let oldName = URL(fileURLWithPath: oldPath).lastPathComponent
            // The old name when only the name changed, the old path when
            // the file moved.
            let sameFolder = oldPath.dropLast(oldName.count) == file.directory
            parts.append("was \(sameFolder ? oldName : oldPath)")
        }
        if file.binary { parts.append("binary") }
        if file.submodule { parts.append("a repository of its own") }
        if file.state == .conflicted { parts.append("conflicted") }
        return parts.joined(separator: " · ")
    }

    /// What the "partly staged" tag means, for its tooltip.
    static let partlyStagedHelp =
        "Part of this file's change is staged, part is not. Scry shows the whole change against HEAD, in one entry."

    /// "1.4 KB", or "nothing" for a side the file is not on.
    static func size(_ bytes: UInt64?) -> String {
        guard let bytes else { return "nothing" }
        return ByteCountFormatter.string(fromByteCount: Int64(bytes), countStyle: .file)
    }

    private static func count(_ count: Int, _ noun: String) -> String {
        count == 1 ? "1 \(noun)" : "\(count) \(noun)s"
    }
}

/// A folder while the list is built: its folders and files, in the
/// order they came.
private final class FolderNode {
    enum Child {
        case folder(FolderNode)
        case file(ChangesFile)
    }

    let name: String
    let path: String
    var children: [Child] = []
    private var folders: [String: FolderNode] = [:]

    init(name: String, path: String) {
        self.name = name
        self.path = path
    }

    /// The folder of that name in this one, added when it is new.
    func folder(_ name: String) -> FolderNode {
        if let known = folders[name] { return known }
        let node = FolderNode(name: name, path: path.isEmpty ? name : "\(path)/\(name)")
        folders[name] = node
        children.append(.folder(node))
        return node
    }

    /// The files under it, however deep.
    var files: [ChangesFile] {
        children.flatMap { child in
            switch child {
            case let .folder(folder): folder.files
            case let .file(file): [file]
            }
        }
    }
}
