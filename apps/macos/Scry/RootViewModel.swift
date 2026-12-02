import Foundation
import Observation

/// The window's content: the merge editor once a file is open, or the
/// overview of a repository's operation, from which files open.
@MainActor
@Observable
final class RootViewModel {
    private(set) var editor: MergeEditorViewModel?
    /// The repository's operation (S1); the editor goes back to it.
    private(set) var overview: OverviewViewModel?
    /// A place the window showed outside an operation: Back and Forward
    /// move between them, each as it was left.
    enum Place {
        /// What differs between two versions of the repository (S17).
        case changes(ChangesViewModel)
        /// One file's history (S18).
        case history(HistoryViewModel)

        /// The place in a tooltip: "Back to the history of a.swift".
        @MainActor var name: String {
            switch self {
            case .changes(let changes) where changes.review != nil:
                "\(changes.header.title), \(changes.range.label(of: changes.review?.info.commits.count ?? 0).lowercased())"
            case .changes(let changes): changes.header.title
            case .history(let history): "the history of \(history.header.name)"
            }
        }
    }

    /// Blame is shown in this window, on every file and point it shows.
    let blame = BlameSwitch()
    let inspector = InspectorSwitch()

    /// The places shown, oldest first, and the one on screen.
    private(set) var trail: [Place] = []
    private(set) var placeIndex = 0

    private var place: Place? { trail.indices.contains(placeIndex) ? trail[placeIndex] : nil }

    /// What differs between two versions of the repository, when that is
    /// the place on screen; a conflicted file opens in the editor and
    /// comes back.
    var changes: ChangesViewModel? {
        if case .changes(let changes) = place { return changes }
        return nil
    }

    /// One file's history, when that is the place on screen.
    var history: HistoryViewModel? {
        if case .history(let history) = place { return history }
        return nil
    }
    /// The sheet that starts a review, while it is shown.
    private(set) var reviewStart: ReviewStartViewModel?
    /// The sheet of the repository's pull requests, while it is shown.
    private(set) var pullRequests: PullRequestsViewModel?
    /// Why the last file could not be opened.
    private(set) var openError: String?
    /// What could not be opened over the overview, shown as an alert
    /// until dismissed: the empty window, which shows `openError`, is
    /// not on display then.
    var failedOverOverview: Bool {
        (overview != nil || place != nil) && editor == nil && opening == nil && openError != nil
    }
    /// The name of the file being opened, while it is.
    private(set) var opening: String?
    /// What is opening is a pull request, which Cancel may leave: its
    /// fetch can take long on a slow network.
    private(set) var openingPull = false
    /// Counts the pull requests opened, so one cancelled is not shown
    /// when its fetch ends.
    @ObservationIgnored private var pullOpenings = 0
    /// Launched by `git mergetool` (through `git-scry resolve --app`): the
    /// app answers with its exit code, and quits once the file is written.
    private(set) var isMergetool = false
    /// The window was asked to close with choices not written yet.
    var confirmingClose = false
    /// The Keyboard Shortcuts sheet, while it is shown.
    private(set) var shortcuts: KeyboardShortcutsViewModel?

    /// Under `git difftool`, the user asked for no other file.
    private(set) var difftoolStopped = false
    /// Under `git difftool`, the window's Next File or Stop was pressed:
    /// the window closes.
    private(set) var difftoolLeft = false

    /// The user agreed to lose the unwritten choices.
    @ObservationIgnored private var closeConfirmed = false
    /// The editor `git mergetool` gave the window: only its file being
    /// written answers 0.
    @ObservationIgnored private var mergetoolEditor: MergeEditorViewModel?

    /// The repositories opened lately, for the window with nothing open.
    @ObservationIgnored let recents: RecentRepositories
    /// What waits in a repository: decides between the overview and the
    /// changes.
    @ObservationIgnored private let waiting: @Sendable (String) -> RepositoryWaiting
    /// Reads a review again, as it was opened: a pull request from
    /// GitHub, a branch from git. Tests give their own.
    @ObservationIgnored var readReview: @Sendable (BranchReviewInfo) throws -> BranchReviewSource = { info in
        if let pull = info.pull { return try openPullRequest(path: info.root, number: pull.number) }
        return try BranchReview.open(path: info.root, branch: info.branch, base: info.base)
    }

    /// `defaults` keeps the recent repositories; tests pass their own.
    init(
        defaults: UserDefaults = .standard,
        waiting: @escaping @Sendable (String) -> RepositoryWaiting = { repositoryWaiting(path: $0) }
    ) {
        recents = RecentRepositories(defaults: defaults)
        self.waiting = waiting
    }

    /// The list of recent repositories, for the window with nothing open.
    func openRepositoryList() -> OpenRepositoryViewModel {
        OpenRepositoryViewModel(recents: recents, waiting: waiting) { [weak self] path in
            Task { await self?.openRepository(path) }
        }
    }

    /// Shows every shortcut, those of the screen on display first.
    func showShortcuts() {
        let current: Shortcut.Section? = if let editor {
            editor.isEditing ? .editing : .editor
        } else if place != nil {
            .changes
        } else if overview != nil {
            .overview
        } else {
            nil
        }
        shortcuts = KeyboardShortcutsViewModel(current: current)
    }

    func closeShortcuts() {
        shortcuts = nil
    }

    /// Opens what the command line gives: the files of `git mergetool`, a
    /// repository's folder, or a file.
    func openLaunchFile(arguments: [String] = CommandLine.arguments) async {
        guard editor == nil, overview == nil, place == nil else { return }
        if let files = Self.mergetoolFiles(in: arguments) {
            await open(mergetool: files)
        } else if let files = Self.difftoolFiles(in: arguments) {
            open(changes: ChangeSet.openDifftool(old: files.old, new: files.new, name: files.name), queue: files.queue)
        } else if let request = Self.historyRequest(in: arguments) {
            await openHistory(root: request.root, path: request.path, from: nil)
        } else if let request = Self.changesRequest(in: arguments) {
            await openChanges(request)
        } else if let path = Self.launchPath(in: arguments) {
            var isDirectory: ObjCBool = false
            if FileManager.default.fileExists(atPath: path, isDirectory: &isDirectory), isDirectory.boolValue {
                // `git scry` passes the root alone for an operation.
                await openOverview(path)
            } else {
                await open(path)
            }
        }
    }

    /// Shows the repository holding `path`: its merge, rebase,
    /// cherry-pick or revert in progress, or files left with conflicts;
    /// otherwise what is not committed, as `git scry` does.
    func openRepository(_ path: String) async {
        guard opening == nil else { return }
        let waiting = waiting
        if case .resolving = await Task.detached(operation: { waiting(path) }).value {
            await openOverview(path)
        } else {
            await openChanges(ChangesRequest(root: path))
        }
    }

    /// Shows the operation in progress in the repository holding `path`.
    func openOverview(_ path: String) async {
        guard opening == nil else { return }
        opening = URL(fileURLWithPath: path).lastPathComponent
        defer { opening = nil }
        do {
            let (repository, snapshot) = try await Task.detached {
                let repository = try RepositoryOverview.open(path: path)
                return (repository, try repository.snapshot())
            }.value
            await open(overview: repository, snapshot: snapshot)
            openError = nil
            recents.add(snapshot.root)
        } catch {
            openError = error.message
        }
    }

    /// Shows an overview read from `source`, starting from `snapshot` when
    /// it was read already.
    func open(overview source: OverviewSource, snapshot: OverviewSnapshot? = nil) async {
        editor = nil
        trail = []
        placeIndex = 0
        overview = OverviewViewModel(source: source, snapshot: snapshot) { [weak self] file in
            Task { await self?.open(fromOverview: file) }
        }
        OpenRepository.path = overview?.snapshot?.root
    }

    /// What `git scry diff` asks the window to show.
    struct ChangesRequest: Equatable, Sendable {
        /// The repository, by any folder in it.
        var root: String
        /// The index in place of the working copy.
        var staged = false
        /// A commit, `a..b` or `a...b`; everything not committed without.
        var revisions: String?
        /// Only these files or folders, from the repository's root.
        var paths: [String] = []
    }

    /// `--diff <root> [--staged] [--revisions <r>] [--path <p>]…`, as
    /// `git-scry diff` passes them: each value after its option, since
    /// AppKit takes a bare path for a file to open.
    static func changesRequest(in arguments: [String]) -> ChangesRequest? {
        guard let root = value(of: "--diff", in: arguments) else { return nil }
        var request = ChangesRequest(root: root)
        request.staged = arguments.contains("--staged")
        request.revisions = value(of: "--revisions", in: arguments)
        request.paths = arguments.indices
            .filter { arguments[$0] == "--path" && $0 + 1 < arguments.count }
            .map { arguments[$0 + 1] }
        return request
    }

    /// The two files, or two folders, `git difftool` hands over.
    struct DifftoolFiles: Equatable, Sendable {
        var old: String
        var new: String
        /// The file's path in the repository; empty when git gave none.
        var name = ""
        /// The file's place among those git opens one after the other,
        /// when there are several.
        var queue: ChangesViewModel.Queue?
    }

    /// `--difftool --old <o> --new <n> [--name <path>]`, as `git-scry
    /// difftool` passes them.
    static func difftoolFiles(in arguments: [String]) -> DifftoolFiles? {
        guard arguments.contains("--difftool"),
              let old = value(of: "--old", in: arguments),
              let new = value(of: "--new", in: arguments)
        else { return nil }
        var queue: ChangesViewModel.Queue?
        if let place = value(of: "--place", in: arguments).flatMap(Int.init),
           let total = value(of: "--of", in: arguments).flatMap(Int.init),
           total > 1, (1...total).contains(place) {
            queue = ChangesViewModel.Queue(place: place, total: total)
        }
        return DifftoolFiles(old: old, new: new, name: value(of: "--name", in: arguments) ?? "", queue: queue)
    }

    /// Shows what `request` compares in its repository.
    func openChanges(_ request: ChangesRequest) async {
        // `base...branch` is a branch's own changes: its review.
        if let (base, branch) = Self.reviewEnds(of: request) {
            await openReview(root: request.root, branch: branch, base: base)
            return
        }
        guard opening == nil else { return }
        opening = URL(fileURLWithPath: request.root).lastPathComponent
        defer { opening = nil }
        do {
            let source = try await Task.detached {
                try ChangeSet.open(
                    path: request.root, staged: request.staged, revisions: request.revisions, paths: request.paths
                )
            }.value
            open(changes: source)
            openError = nil
            recents.add(source.header().root)
        } catch {
            openError = error.message
        }
    }

    /// The base and the branch of `base...branch`, when that is all the
    /// request asks; a missing end is HEAD, as for git.
    static func reviewEnds(of request: ChangesRequest) -> (base: String, branch: String)? {
        guard !request.staged, request.paths.isEmpty, let revisions = request.revisions,
              let dots = revisions.range(of: "...")
        else { return nil }
        let base = String(revisions[..<dots.lowerBound])
        let branch = String(revisions[dots.upperBound...])
        return (base.isEmpty ? "HEAD" : base, branch.isEmpty ? "HEAD" : branch)
    }

    /// Shows the changes read from `source`, as the window's first place.
    func open(changes source: ChangesSource, queue: ChangesViewModel.Queue? = nil) {
        editor = nil
        overview = nil
        let root = source.header().root
        trail = [.changes(changesViewModel(source, queue: queue))]
        placeIndex = 0
        OpenRepository.path = root.isEmpty ? nil : root
    }

    private func changesViewModel(
        _ source: ChangesSource, queue: ChangesViewModel.Queue? = nil, startAt: String? = nil,
        review: BranchReviewModel? = nil, range: BranchRange = .all
    ) -> ChangesViewModel {
        let header = source.header()
        let root = header.root
        return ChangesViewModel(
            source: source,
            queue: queue,
            watch: { RepositoryWatcher.changes(root: $0.root, gitDir: $0.gitDir) },
            leaveQueue: { [weak self] stop in
                self?.difftoolStopped = stop
                self?.difftoolLeft = true
            },
            openConflicted: { [weak self] path in
                Task { await self?.open(fromChanges: URL(fileURLWithPath: root).appendingPathComponent(path).path) }
            },
            openHistory: { [weak self] file in
                Task { await self?.openHistory(root: root, path: file.path, from: header.historyFrom) }
            },
            blame: blame,
            inspector: inspector,
            openBlamed: { [weak self] commit, file in
                Task {
                    await self?.openHistory(root: root, path: file.path, from: header.historyFrom, at: commit.id)
                }
            },
            startAt: startAt,
            review: review,
            range: range,
            startReview: review == nil && !header.reduced && !root.isEmpty
                ? { [weak self] in self?.startReview(root: root) }
                : nil
        )
    }

    // MARK: The review of a branch

    /// The repository a review can be started in: the one on screen.
    var reviewRoot: String? {
        guard editor == nil, !isMergetool else { return nil }
        if let changes, !changes.header.reduced, !changes.header.root.isEmpty { return changes.header.root }
        if let history { return history.header.root }
        return nil
    }

    /// Shows the sheet that starts a review in the repository at `root`,
    /// on the branch and base of the review on screen when there is one.
    func startReview(root: String, branch: String? = nil, base: String? = nil) {
        // Another review would take the place of a comment being typed:
        // the window asks first, as Esc does.
        if changes?.asksBeforeDroppingComment() == true { return }
        reviewStart = ReviewStartViewModel(root: root, branch: branch, base: base) { [weak self] branch, base in
            self?.reviewStart = nil
            Task { await self?.openReview(root: root, branch: branch, base: base) }
        }
    }

    func cancelReviewStart() {
        reviewStart = nil
    }

    /// Reads `branch` against `base` and shows all its changes, on the
    /// file at `file` when it is among them.
    /// `false` when another repository or review is opening: nothing
    /// was done.
    @discardableResult
    func openReview(root: String, branch: String, base: String, file: String? = nil) async -> Bool {
        guard opening == nil else { return false }
        opening = URL(fileURLWithPath: root).lastPathComponent
        defer { opening = nil }
        do {
            let source = try await Task.detached { try BranchReview.open(path: root, branch: branch, base: base) }.value
            open(review: source, file: file)
            openError = nil
            recents.add(source.info().root)
        } catch {
            openError = error.message
        }
        return true
    }

    // MARK: Pull requests

    /// Shows the open pull requests of the repository at `root`, on the
    /// one numbered `number` when the review on screen is its own.
    func showPullRequests(root: String, number: UInt32? = nil) {
        if changes?.asksBeforeDroppingComment() == true { return }
        pullRequests = PullRequestsViewModel(root: root, selection: number) { [weak self] number in
            guard let self else { return nil }
            let failure = await self.openPull(root: root, number: number)
            if failure == nil { self.pullRequests = nil }
            return failure
        }
    }

    func closePullRequests() {
        cancelOpening()
        pullRequests = nil
    }

    /// Cancel, while a pull request opens: the window goes back to what
    /// it showed. What `gh` or git is doing ends by itself, bounded in
    /// time, and is not shown.
    func cancelOpening() {
        guard openingPull else { return }
        pullOpenings += 1
        opening = nil
        openingPull = false
    }

    /// Fetches the commits of the pull request `number` and shows all
    /// its changes, on the file at `file` when it is among them. Gives
    /// why it could not; `nil` once the review is on screen.
    func openPull(
        root: String, number: UInt32, file: String? = nil,
        read: @escaping @Sendable (String, UInt32) throws -> BranchReviewSource = {
            try openPullRequest(path: $0, number: $1)
        }
    ) async -> String? {
        guard opening == nil else { return "Another review is opening." }
        pullOpenings += 1
        let this = pullOpenings
        opening = "#\(number)"
        openingPull = true
        defer {
            if pullOpenings == this {
                opening = nil
                openingPull = false
            }
        }
        do {
            let source = try await Task.detached { try read(root, number) }.value
            guard pullOpenings == this else { return "Cancelled." }
            open(review: source, file: file)
            openError = nil
            recents.add(source.info().root)
            return nil
        } catch {
            return pullOpenings == this ? error.message : "Cancelled."
        }
    }

    /// Shows the review read from `source`, as the window's first place.
    func open(review source: BranchReviewSource, file: String? = nil) {
        let info = source.info()
        let review = BranchReviewModel(
            source: source,
            watcher: { [changes = source.changesSource(range: .all)] in
                let header = changes.header()
                return RepositoryWatcher.changes(root: header.root, gitDir: header.gitDir)
            }
        )
        review.show = { [weak self, weak review] range, file, step in
            guard let self, let review else { return }
            self.show(range, of: review, file: file, step: step)
        }
        review.change = { [weak self] in
            if let pull = info.pull {
                self?.showPullRequests(root: info.root, number: pull.number)
            } else {
                self?.startReview(root: info.root, branch: info.branch, base: info.base)
            }
        }
        review.reload = { [weak self, weak review] in
            guard let self, let review else { return true }
            return await self.reread(review)
        }
        editor = nil
        overview = nil
        trail = [.changes(changesViewModel(source.changesSource(range: .all), startAt: file, review: review))]
        placeIndex = 0
        OpenRepository.path = info.root.isEmpty ? nil : info.root
    }

    /// Reads `review` again in place: every place of it in the trail
    /// reads the new reading, on the same commits when the branch still
    /// has them; the one on screen at once, where the reader is. `false`
    /// when it could not be for now: a comment is being written (the
    /// lines under it could move), or the review cannot be read.
    func reread(_ review: BranchReviewModel) async -> Bool {
        let places = trail.compactMap { place -> ChangesViewModel? in
            if case .changes(let changes) = place, changes.review === review { return changes }
            return nil
        }
        if places.contains(where: { $0.composer != nil }) { return false }
        let (info, read) = (review.info, readReview)
        let result = await Task.detached { Result { try read(info) } }.value
        switch result {
        case .failure(let failure):
            review.failedToRead(failure.message)
            return false
        case .success(let source):
            // Written while it was read: it waits for the next reading.
            if places.contains(where: { $0.composer != nil }) { return false }
            let old = review.info.commits
            review.replace(source: source)
            for changes in places {
                let range = source.normalized(
                    range: BranchReviewModel.range(changes.range, from: old, to: review.info.commits)
                )
                changes.retarget(source: source.changesSource(range: range), range: range)
            }
            if let shown = changes, shown.review === review { await shown.reread() }
            return true
        }
    }

    /// Shows another range of `review`: in place of the range on screen,
    /// or after it, for Back, when `step`.
    private func show(_ range: BranchRange, of review: BranchReviewModel, file: String?, step: Bool) {
        if let changes, changes.review === review, changes.range == range { return }
        // Another range takes the place of a comment being written:
        // it asks first, as Esc does.
        if let changes, changes.review === review, changes.asksBeforeDroppingComment() { return }
        let place = Place.changes(changesViewModel(
            review.source.changesSource(range: range), startAt: file, review: review, range: range
        ))
        if step || changes?.review !== review {
            go(to: place)
        } else {
            trail[placeIndex] = place
        }
    }

    // MARK: History, and the places shown

    /// What `git scry log` asks the window to show.
    struct HistoryRequest: Equatable, Sendable {
        /// The repository, by any folder in it.
        var root: String
        /// The file, from the repository's root.
        var path: String
    }

    /// `--history <root> --path <file>`, as `git-scry log` passes them.
    static func historyRequest(in arguments: [String]) -> HistoryRequest? {
        guard let root = value(of: "--history", in: arguments),
              let path = value(of: "--path", in: arguments)
        else { return nil }
        return HistoryRequest(root: root, path: path)
    }

    /// Shows the history of the file at `path` in the repository at
    /// `root`, going back from the commit `from`, or from what is not
    /// committed: a new place after the one on screen.
    ///
    /// With `at`, a commit a line of the blame named, the history opens
    /// on what that commit did to the file.
    func openHistory(root: String, path: String, from: String?, at commit: String? = nil) async {
        do {
            let source = try await Task.detached { try FileHistory.open(path: root, file: path, from: from) }.value
            open(history: source, at: commit)
            openError = nil
            if trail.count == 1 { recents.add(source.header().root) }
        } catch {
            openError = error.message
        }
    }

    /// Shows the history read from `source`.
    func open(history source: HistorySource, at commit: String? = nil) {
        let root = source.header().root
        let history = HistoryViewModel(
            source: source,
            watch: { RepositoryWatcher.changes(root: $0.root, gitDir: $0.gitDir) },
            showCommit: { [weak self] point, file in
                Task { await self?.openCommit(root: root, commit: point.id, file: file) }
            },
            leave: { [weak self] in self?.leaveHistory(root: root) },
            blame: blame,
            inspector: inspector,
            startAt: commit
        )
        editor = nil
        overview = nil
        go(to: .history(history))
        OpenRepository.path = root.isEmpty ? nil : root
    }

    /// Shows one whole commit against its parent: a new place.
    func openCommit(root: String, commit: String, file: String? = nil) async {
        do {
            let source = try await Task.detached { try ChangeSet.openCommit(path: root, commit: commit) }.value
            open(commit: source, file: file)
            openError = nil
        } catch {
            openError = error.message
        }
    }

    /// Shows the commit read from `source`.
    func open(commit source: ChangesSource, file: String? = nil) {
        go(to: .changes(changesViewModel(source, startAt: file)))
    }

    /// A new place after the one on screen: those that Forward led to
    /// are dropped, as in a browser.
    private func go(to place: Place) {
        trail = Array(trail.prefix(placeIndex + 1)) + [place]
        placeIndex = trail.count - 1
    }

    /// History's "Changed files": back to where the history was opened
    /// from, or, for a window opened on a history, to what is not
    /// committed.
    private func leaveHistory(root: String) {
        if canGoBack {
            goBack()
        } else {
            Task { await openChanges(ChangesRequest(root: root)) }
        }
    }

    var canGoBack: Bool { placeIndex > 0 }
    var canGoForward: Bool { placeIndex < trail.count - 1 }

    func goBack() {
        if canGoBack { placeIndex -= 1 }
    }

    func goForward() {
        if canGoForward { placeIndex += 1 }
    }

    /// "Back to Not committed".
    var backHelp: String {
        canGoBack ? "Back to \(trail[placeIndex - 1].name)" : "Back"
    }

    var forwardHelp: String {
        canGoForward ? "Forward to \(trail[placeIndex + 1].name)" : "Forward"
    }

    /// Opens a conflicted file of the changes in the editor, with a way
    /// back.
    private func open(fromChanges path: String) async {
        await open(path)
        editor?.onBack = { [weak self] in self?.leaveEditor() }
    }

    func dismissOpenError() {
        openError = nil
    }

    /// Opens a file of the overview in the editor, with a way back.
    private func open(fromOverview file: OverviewFile) async {
        await open(file.absolutePath)
        editor?.onBack = { [weak self] in self?.leaveEditor() }
    }

    /// Back from the editor to the overview or the changes, read again.
    func leaveEditor() {
        guard overview != nil || place != nil else { return }
        editor = nil
        overview?.refresh()
        if let changes {
            Task { await changes.load() }
        }
    }

    /// The file opened from the overview is written: back to the list.
    var returnsToOverview: Bool {
        (overview != nil || place != nil) && !isMergetool && editor?.written == true
    }

    func open(_ path: String) async {
        await open(named: path) { try await MergeModel.open(path: path) }
    }

    func open(mergetool files: MergetoolFiles) async {
        isMergetool = true
        await open(named: files.merged) { try await MergeModel.open(mergetool: files) }
        mergetoolEditor = editor
    }

    /// One file or repository at a time: a second open while the first
    /// one loads is ignored, so the slower one cannot replace the editor
    /// the user is already using.
    private func open(named path: String, _ load: () async throws -> MergeModel) async {
        guard opening == nil else { return }
        opening = URL(fileURLWithPath: path).lastPathComponent
        defer { opening = nil }
        do {
            editor = MergeEditorViewModel(model: try await load())
            openError = nil
            if overview == nil, place == nil { OpenRepository.path = path }
        } catch {
            openError = error.message
        }
    }

    // MARK: Merge tool

    /// What `git mergetool` reads once the app quits: 0 when the file was
    /// written, so git stages it, 1 when it is left conflicted. Outside the
    /// merge tool, 0.
    var exitStatus: Int32 {
        // `git-scry difftool` reads 1 as Stop, and opens no other file.
        if difftoolStopped { return 1 }
        guard isMergetool else { return 0 }
        return mergetoolEditor?.everWritten == true ? 0 : 1
    }

    /// Whether File > Open can replace what the window shows: not over a
    /// file in the editor, whose choices may not be written, nor under
    /// `git mergetool`, which gave the window its file.
    var canOpen: Bool {
        !isMergetool && editor == nil && opening == nil
    }

    /// The merge tool's file is written, or the diff tool's window was
    /// left by its own buttons: the window closes, and git moves on.
    var finished: Bool {
        (isMergetool && editor?.written == true) || difftoolLeft
    }

    /// `--base B --local L --remote R --merged M`, as `git-scry resolve
    /// --app` passes them: each path after its option, since AppKit takes
    /// a bare path for a file to open, and SwiftUI then opens no window.
    static func mergetoolFiles(in arguments: [String]) -> MergetoolFiles? {
        guard let base = value(of: "--base", in: arguments),
              let local = value(of: "--local", in: arguments),
              let remote = value(of: "--remote", in: arguments),
              let merged = value(of: "--merged", in: arguments)
        else { return nil }
        return MergetoolFiles(base: base, local: local, remote: remote, merged: merged)
    }

    /// Where to write the exit status: `git-scry resolve` opens the app
    /// through `open`, which does not pass the app's exit code on.
    static func resultPath(in arguments: [String]) -> String? {
        value(of: "--result", in: arguments)
    }

    /// The argument after `option`.
    private static func value(of option: String, in arguments: [String]) -> String? {
        guard let index = arguments.firstIndex(of: option), index + 1 < arguments.count else {
            return nil
        }
        return arguments[index + 1]
    }

    // MARK: Closing

    /// Whether the window may close now. With choices not written, it asks
    /// first: the window closes once the user confirms with
    /// `closeWithoutWriting`.
    func shouldClose() -> Bool {
        guard !closeConfirmed, editor?.hasUnwrittenWork == true else { return true }
        confirmingClose = true
        return false
    }

    /// Lets the window close, losing the unwritten choices.
    func closeWithoutWriting() {
        closeConfirmed = true
    }

    /// What the empty window says: under `git mergetool`, only that the
    /// file could not be opened, since another one would not answer git.
    var emptyMessage: String {
        isMergetool
            ? "git mergetool gave Scry a file it could not open. Quit Scry to hand it back to git, which leaves it conflicted."
            : "Open a repository with an operation in progress, a file with conflict markers, or run Scry from git mergetool."
    }

    var closeMessage: String {
        guard let editor else { return "" }
        return "\(editor.resolvedSummary). Your choices are not written to \(editor.title) and will be lost."
    }

    /// The first argument naming an existing file. Xcode adds its own
    /// arguments (`-NSDocumentRevisionsDebugMode YES`), so others are skipped.
    static func launchPath(in arguments: [String]) -> String? {
        arguments.dropFirst().first { argument in
            !argument.hasPrefix("-") && FileManager.default.fileExists(atPath: argument)
        }
    }
}
