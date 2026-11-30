import Foundation

/// A keyboard shortcut of the app. Every shortcut is listed once, in
/// `Shortcut.all`: menus, buttons, tooltips and the Keyboard Shortcuts
/// sheet read that list, so they always agree (SPEC: keyboard map,
/// `tokens/shortcuts.json`). SwiftUI-free, so view models can read it.
struct Shortcut: Identifiable, Equatable, Sendable {
    /// Where a shortcut works, as the Keyboard Shortcuts sheet groups them.
    enum Section: String, CaseIterable, Sendable {
        case editor = "Editor"
        case editing = "Editing by hand"
        case overview = "Overview"
        case changes = "Changes window"
        case app = "App"
        case sheets = "Special file sheets"
    }

    enum Key: Equatable, Sendable {
        case character(Character)
        case upArrow
        case downArrow
        case leftArrow
        case rightArrow
        case `return`
        case escape
        case delete
    }

    struct Modifiers: OptionSet, Sendable {
        let rawValue: Int
        static let control = Modifiers(rawValue: 1 << 0)
        static let option = Modifiers(rawValue: 1 << 1)
        static let shift = Modifiers(rawValue: 1 << 2)
        static let command = Modifiers(rawValue: 1 << 3)
    }

    let id: String
    /// The action, as menus and the sheet name it.
    let title: String
    let section: Section
    let key: Key
    let modifiers: Modifiers
    /// A detail the sheet shows under the title.
    var note: String?
    /// A shorter name for the hints, beside the keys: "Inspector".
    var hint: String?
    /// The sheet's confirming button (↩), drawn as the default button.
    var isDefaultAction = false

    /// The keys as macOS prints them, modifiers in the system order:
    /// "⌥⌘1", "⇧⌘↩", "esc".
    var keys: String {
        var text = ""
        if modifiers.contains(.control) { text += "⌃" }
        if modifiers.contains(.option) { text += "⌥" }
        if modifiers.contains(.shift) { text += "⇧" }
        if modifiers.contains(.command) { text += "⌘" }
        switch key {
        case .character(let character): text += character.uppercased()
        case .upArrow: text += "↑"
        case .downArrow: text += "↓"
        case .leftArrow: text += "←"
        case .rightArrow: text += "→"
        case .return: text += "↩"
        case .escape: text += "esc"
        case .delete: text += "⌫"
        }
        return text
    }

    /// The name the hints show beside the keys.
    var hintTitle: String { hint ?? title }

    /// A tooltip naming the shortcut: "Take ours (⌥⌘1)".
    func help(_ text: String? = nil) -> String {
        "\(text ?? title) (\(keys))"
    }
}

extension Shortcut {
    // MARK: Editor

    static let previousConflict = Shortcut(
        id: "previousConflict", title: "Previous conflict", section: .editor, key: .upArrow, modifiers: [.option, .command], hint: "Previous"
    )
    static let nextConflict = Shortcut(
        id: "nextConflict", title: "Next conflict", section: .editor, key: .downArrow, modifiers: [.option, .command], hint: "Next"
    )
    static let takeOurs = Shortcut(
        id: "takeOurs", title: "Take ours", section: .editor, key: .character("1"), modifiers: [.option, .command], hint: "Ours"
    )
    static let takeTheirs = Shortcut(
        id: "takeTheirs", title: "Take theirs", section: .editor, key: .character("2"), modifiers: [.option, .command], hint: "Theirs"
    )
    static let takeBoth = Shortcut(
        id: "takeBoth", title: "Take both", section: .editor, key: .character("3"), modifiers: [.option, .command],
        note: "Press again to put theirs first", hint: "Both"
    )
    static let takeBase = Shortcut(
        id: "takeBase", title: "Take base", section: .editor, key: .character("0"), modifiers: [.option, .command]
    )
    static let takeNone = Shortcut(
        id: "takeNone", title: "Take none", section: .editor, key: .character("9"), modifiers: [.option, .command]
    )
    static let editByHand = Shortcut(
        id: "editByHand", title: "Edit by hand", section: .editor, key: .return, modifiers: [],
        note: "Edits the focused conflict's result"
    )
    static let undo = Shortcut(
        id: "undo", title: "Undo", section: .editor, key: .character("z"), modifiers: [.command]
    )
    static let redo = Shortcut(
        id: "redo", title: "Redo", section: .editor, key: .character("z"), modifiers: [.shift, .command]
    )
    static let toggleInspector = Shortcut(
        id: "toggleInspector", title: "Show or hide the inspector", section: .editor, key: .character("i"),
        modifiers: [.control, .command], hint: "Inspector"
    )
    static let toggleBase = Shortcut(
        id: "toggleBase", title: "Show or hide base", section: .editor, key: .character("b"), modifiers: [.option, .command],
        note: "Base lines above each conflict, in the result", hint: "Base"
    )
    static let switchLayout = Shortcut(
        id: "switchLayout", title: "Switch layout", section: .editor, key: .character("l"), modifiers: [.option, .command],
        note: "Three columns, or the sides above the result", hint: "Layout"
    )
    static let explain = Shortcut(
        id: "explain", title: "Explain the conflict", section: .editor, key: .character("e"),
        modifiers: [.control, .command], note: "Asks Claude Code, or asks again", hint: "Explain"
    )
    static let suggest = Shortcut(
        id: "suggest", title: "Suggest a resolution", section: .editor, key: .character("g"),
        modifiers: [.control, .command], note: "Claude Code proposes one; you accept it or not", hint: "Suggest"
    )
    static let markAsResolved = Shortcut(
        id: "markAsResolved", title: "Mark as Resolved", section: .editor, key: .return, modifiers: [.command],
        note: "Writes the file; under git mergetool, git moves on"
    )

    // MARK: Editing by hand

    static let applyEdit = Shortcut(
        id: "applyEdit", title: "Resolve with this text", section: .editing, key: .return, modifiers: [.command]
    )
    static let cancelEdit = Shortcut(
        id: "cancelEdit", title: "Cancel", section: .editing, key: .escape, modifiers: [],
        note: "Discards this edit"
    )

    // MARK: Overview

    static let openFile = Shortcut(
        id: "openFile", title: "Open the selected file", section: .overview, key: .return, modifiers: []
    )
    static let refresh = Shortcut(
        id: "refresh", title: "Read the files again", section: .overview, key: .character("r"), modifiers: [.command], hint: "Read again"
    )
    static let continueOperation = Shortcut(
        id: "continueOperation", title: "Continue the operation", section: .overview, key: .return,
        modifiers: [.shift, .command],
        note: "Once every file is staged and, on a reword, the message is not empty", hint: "Continue"
    )

    // MARK: Changes window

    static let previousChange = Shortcut(
        id: "previousChange", title: "Previous change", section: .changes, key: .upArrow, modifiers: [.option, .command],
        note: "Before the first one, press again for the previous file", hint: "Previous"
    )
    static let nextChange = Shortcut(
        id: "nextChange", title: "Next change", section: .changes, key: .downArrow, modifiers: [.option, .command],
        note: "After the last one, press again for the next file", hint: "Next"
    )
    static let previousFile = Shortcut(
        id: "previousFile", title: "Previous file", section: .changes, key: .upArrow, modifiers: [.control, .command]
    )
    static let nextFile = Shortcut(
        id: "nextFile", title: "Next file", section: .changes, key: .downArrow, modifiers: [.control, .command]
    )
    static let changesLayout = Shortcut(
        id: "changesLayout", title: "Unified or split", section: .changes, key: .character("l"),
        modifiers: [.option, .command], note: "One column, or the old side beside the new", hint: "Layout"
    )
    static let viewed = Shortcut(
        id: "viewed", title: "Viewed", section: .changes, key: .character("v"), modifiers: [.option, .command],
        note: "Then the next file that is not viewed", hint: "Viewed"
    )
    static let refreshChanges = Shortcut(
        id: "refreshChanges", title: "Read the files again", section: .changes, key: .character("r"),
        modifiers: [.command], hint: "Read again"
    )
    static let blame = Shortcut(
        id: "blame", title: "Show or hide blame", section: .changes, key: .character("b"),
        modifiers: [.option, .command], note: "Who last wrote each line; click a line for its commit", hint: "Blame"
    )
    static let explainLines = Shortcut(
        id: "explainLines", title: "Explain the selected lines", section: .changes, key: .character("e"),
        modifiers: [.control, .command], note: "Click line numbers to select; asks Claude Code", hint: "Explain"
    )
    static let commentLines = Shortcut(
        id: "commentLines", title: "Comment the selected lines", section: .changes, key: .character("c"),
        modifiers: [.option, .command], note: "In a review: a private draft, kept on this Mac", hint: "Comment"
    )
    static let markCommentDone = Shortcut(
        id: "markCommentDone", title: "Mark the comment done", section: .changes, key: .character("r"),
        modifiers: [.option, .command], note: "The comment on the selected lines, or the file's only one",
        hint: "Done"
    )
    static let reviewWithClaude = Shortcut(
        id: "reviewWithClaude", title: "Review with Claude", section: .changes, key: .character("p"),
        modifiers: [.control, .command], note: "In a review: Claude Code proposes findings on the range on screen",
        hint: "Review"
    )
    static let keepFinding = Shortcut(
        id: "keepFinding", title: "Keep the finding as my comment", section: .changes, key: .character("y"),
        modifiers: [.option, .command], note: "The finding on the selected lines, or the file's only one",
        hint: "Keep"
    )
    static let dismissFinding = Shortcut(
        id: "dismissFinding", title: "Dismiss the finding", section: .changes, key: .delete,
        modifiers: [.option, .command], hint: "Dismiss"
    )
    static let nextItem = Shortcut(
        id: "nextItem", title: "Next comment or finding", section: .changes, key: .downArrow,
        modifiers: [.shift, .option, .command], hint: "Next comment"
    )
    static let previousItem = Shortcut(
        id: "previousItem", title: "Previous comment or finding", section: .changes, key: .upArrow,
        modifiers: [.shift, .option, .command], hint: "Previous comment"
    )
    static let history = Shortcut(
        id: "history", title: "History of the file", section: .changes, key: .character("y"),
        modifiers: [.command], note: "Again for the changed files", hint: "History"
    )
    static let olderPoint = Shortcut(
        id: "olderPoint", title: "Older point of the history", section: .changes, key: .leftArrow,
        modifiers: [.option, .command], note: "In a review, the previous commit", hint: "Older"
    )
    static let newerPoint = Shortcut(
        id: "newerPoint", title: "Newer point of the history", section: .changes, key: .rightArrow,
        modifiers: [.option, .command], note: "In a review, the next commit", hint: "Newer"
    )
    static let pinPoint = Shortcut(
        id: "pinPoint", title: "Pin the selected point", section: .changes, key: .character("p"),
        modifiers: [.option, .command], note: "Every point is then compared with it; again to unpin", hint: "Pin"
    )
    static let filterFiles = Shortcut(
        id: "filterFiles", title: "Filter the files", section: .changes, key: .character("f"),
        modifiers: [.option, .command], note: "By part of a path", hint: "Filter"
    )
    static let hideNoise = Shortcut(
        id: "hideNoise", title: "Hide or show noise", section: .changes, key: .character("f"),
        modifiers: [.shift, .option, .command],
        note: "Lock files, generated and vendored code, test data, binaries, your rules", hint: "Noise"
    )
    static let reviewRange = Shortcut(
        id: "reviewRange", title: "Choose the range of a review", section: .changes, key: .character("k"),
        modifiers: [.option, .command], note: "All changes, one commit, or shift-click for several", hint: "Range"
    )
    /// The keys of older and newer point: a review's commits and a file's
    /// history are never on screen together.
    static let previousCommit = Shortcut(
        id: "previousCommit", title: "Previous commit of the review", section: .changes, key: .leftArrow,
        modifiers: [.option, .command], hint: "Previous commit"
    )
    static let nextCommit = Shortcut(
        id: "nextCommit", title: "Next commit of the review", section: .changes, key: .rightArrow,
        modifiers: [.option, .command], hint: "Next commit"
    )
    static let goBack = Shortcut(
        id: "goBack", title: "Back", section: .changes, key: .character("["), modifiers: [.command],
        note: "To the change, the history or the commit shown before; also \(goBackSecond.keys)"
    )
    static let goForward = Shortcut(
        id: "goForward", title: "Forward", section: .changes, key: .character("]"), modifiers: [.command],
        note: "Also \(goForwardSecond.keys)"
    )
    /// Back and Forward's second keys, beside those that change file
    /// (⌃⌘↑, ⌃⌘↓): said in the first keys' notes, not listed on their own.
    static let goBackSecond = Shortcut(
        id: "goBackSecond", title: "Back", section: .changes, key: .leftArrow, modifiers: [.control, .command]
    )
    static let goForwardSecond = Shortcut(
        id: "goForwardSecond", title: "Forward", section: .changes, key: .rightArrow, modifiers: [.control, .command]
    )

    // MARK: App

    static let openRepository = Shortcut(
        id: "openRepository", title: "Open Repository…", section: .app, key: .character("o"), modifiers: [.command]
    )
    static let openConflictedFile = Shortcut(
        id: "openConflictedFile", title: "Open Conflicted File…", section: .app, key: .character("o"),
        modifiers: [.shift, .command]
    )
    static let reviewBranch = Shortcut(
        id: "reviewBranch", title: "Review a Branch…", section: .app, key: .character("r"),
        modifiers: [.shift, .command], note: "A branch's own commits against its base"
    )
    static let pullRequests = Shortcut(
        id: "pullRequests", title: "Pull Requests…", section: .app, key: .character("p"),
        modifiers: [.shift, .command], note: "The repository's open pull requests on GitHub"
    )
    static let keyboardShortcuts = Shortcut(
        id: "keyboardShortcuts", title: "Keyboard Shortcuts", section: .app, key: .character("/"), modifiers: [.command]
    )

    // MARK: Special file sheets

    static let confirmSheet = Shortcut(
        id: "confirmSheet", title: "Confirm", section: .sheets, key: .return, modifiers: [], isDefaultAction: true
    )
    static let cancelSheet = Shortcut(
        id: "cancelSheet", title: "Cancel", section: .sheets, key: .escape, modifiers: []
    )

    /// Every shortcut, in the order the sheet lists them.
    static let all: [Shortcut] = [
        previousConflict, nextConflict, takeOurs, takeTheirs, takeBoth, takeBase, takeNone, editByHand,
        undo, redo, toggleBase, switchLayout, toggleInspector, explain, suggest, markAsResolved,
        applyEdit, cancelEdit,
        openFile, refresh, continueOperation,
        previousChange, nextChange, previousFile, nextFile, changesLayout, viewed, refreshChanges,
        blame, explainLines, commentLines, markCommentDone,
        reviewWithClaude, keepFinding, dismissFinding, previousItem, nextItem, history, olderPoint, newerPoint, pinPoint, filterFiles, hideNoise, reviewRange,
        goBack, goForward,
        openRepository, openConflictedFile, reviewBranch, pullRequests, keyboardShortcuts,
        confirmSheet, cancelSheet,
    ]
}
