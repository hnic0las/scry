import Foundation
import Testing
@testable import Scry

/// "Hide noise": what leaves the list, what the counts say, and the
/// user's own rules.
@MainActor
struct NoiseFilterTests {
    /// Six files of one change: two to read, a lock file, two test data
    /// files and a binary.
    private func sample() -> FakeChanges {
        let source = FakeChanges(files: [
            FakeChanges.file(0, "Cargo.lock", group: nil, noise: (.lock, "lock file: known name")),
            FakeChanges.file(1, "CHANGELOG.md", group: nil),
            FakeChanges.file(2, "Sources/Sync/Queue.swift", group: nil, viewed: .viewed),
            FakeChanges.file(3, "Tests/data/case1.json", group: nil, noise: (.testData, "test data: JSON under Tests/")),
            FakeChanges.file(
                4, "Tests/data/case2.json", group: nil, viewed: .viewed,
                noise: (.testData, "test data: JSON under Tests/")
            ),
            FakeChanges.file(
                5, "logo.png", group: nil, added: nil, removed: nil, binary: true,
                noise: (.binary, "binary: 18 KB → 24 KB")
            ),
        ])
        source.grouped = false
        source.keepsRules = true
        for index in 0..<6 { source.diffs[UInt32(index)] = FakeChanges.text(lines: 4, changesAt: [1]) }
        return source
    }

    /// Off, every file is listed and the switch says how much noise
    /// there is; on, the noise leaves the list, the counts and previous
    /// and next file, and nothing is hidden silently.
    @Test func hidingNoiseLeavesTheFilesToRead() async {
        let viewModel = ChangesViewModel(source: sample(), defaults: .isolated)
        await viewModel.load()
        #expect(viewModel.offersNoise)
        #expect(!viewModel.hidesNoise)
        #expect(viewModel.noiseSummary == "4 files are noise")
        #expect(viewModel.listed.count == 6)
        #expect(viewModel.viewedSummary == "2 of 6 viewed")
        #expect(viewModel.noiseGroups.isEmpty)
        // Off, a noise file still says why it is one.
        #expect(viewModel.noiseReason(viewModel.files[0]) == "lock file: known name")
        #expect(viewModel.noiseReason(viewModel.files[1]) == nil)

        viewModel.toggleNoise()
        #expect(viewModel.noiseSummary == "4 hidden")
        #expect(viewModel.listed.map(\.path) == ["CHANGELOG.md", "Sources/Sync/Queue.swift"])
        #expect(viewModel.viewedSummary == "1 of 2 viewed · 4 hidden")
        #expect(viewModel.viewedShare == 0.5)
        #expect(viewModel.noiseGroups.map(\.title) == ["Lock files", "Test data", "Binary", "Your rules"])
        #expect(viewModel.noiseGroups.map(\.files.count) == [1, 2, 1, 0])

        await viewModel.select(viewModel.files[1])
        #expect(!viewModel.canGoToPreviousFile)
        await viewModel.nextFile()
        #expect(viewModel.selected?.path == "Sources/Sync/Queue.swift")
        #expect(!viewModel.canGoToNextFile)
    }

    /// A category shows its files alone; a file opened from there shows
    /// in the file area and stays out of the list.
    @Test func aCategoryOpensAlone() async {
        let viewModel = ChangesViewModel(source: sample(), defaults: .isolated)
        await viewModel.load()
        viewModel.toggleNoise()
        viewModel.toggle(.testData)
        #expect(viewModel.noiseGroups.filter(\.open).map(\.category) == [.testData])
        viewModel.toggle(.binary)
        #expect(viewModel.noiseGroups.filter(\.open).map(\.category) == [.binary])

        await viewModel.select(viewModel.files[5])
        #expect(viewModel.selected?.path == "logo.png")
        #expect(!viewModel.listed.contains { $0.path == "logo.png" })

        viewModel.toggle(.binary)
        #expect(viewModel.noiseGroups.allSatisfy { !$0.open })
        // Off again, no category stays open for the next time.
        viewModel.toggle(.lock)
        viewModel.toggleNoise()
        viewModel.toggleNoise()
        #expect(viewModel.noiseGroups.allSatisfy { !$0.open })
    }

    /// The filter field narrows the hidden files as it does the list.
    @Test func theFilterNarrowsHiddenFilesToo() async {
        let viewModel = ChangesViewModel(source: sample(), defaults: .isolated)
        await viewModel.load()
        viewModel.toggleNoise()
        viewModel.filterText = "case1"
        #expect(viewModel.visibleFiles.isEmpty)
        #expect(viewModel.noiseGroups.map(\.files.count) == [1, 0])
        #expect(viewModel.noiseGroups.first?.files.first?.path == "Tests/data/case1.json")
    }

    /// The switch is remembered per repository, and per review.
    @Test func theSwitchIsRemembered() async {
        let defaults = UserDefaults.isolated
        let viewModel = ChangesViewModel(source: sample(), defaults: defaults)
        await viewModel.load()
        viewModel.toggleNoise()

        let again = ChangesViewModel(source: sample(), defaults: defaults)
        #expect(again.hidesNoise)

        let review = BranchReviewModel(source: FakeReview(), defaults: defaults)
        let inReview = ChangesViewModel(source: sample(), defaults: defaults, review: review)
        #expect(!inReview.hidesNoise)
    }

    /// No rule hides `.gitattributes`: none is offered for it.
    @Test func gitattributesOffersNoRule() async {
        let source = FakeChanges(files: [
            FakeChanges.file(0, "docs/.gitattributes", group: nil),
            FakeChanges.file(1, "docs/gitattributes.md", group: nil)
        ])
        source.grouped = false
        source.keepsRules = true
        let viewModel = ChangesViewModel(source: source, defaults: .isolated)
        await viewModel.load()
        #expect(!viewModel.canHide(like: viewModel.files[0]))
        #expect(viewModel.canHide(like: viewModel.files[1]))
        viewModel.hide(like: viewModel.files[0])
        #expect(viewModel.ruleDraft == nil)
    }

    /// "Hide files like this one" proposes the file alone, says what
    /// the pattern names, keeps the rule and turns the switch on.
    @Test func hidingFilesLikeOneWritesARule() async {
        let source = sample()
        let viewModel = ChangesViewModel(source: source, defaults: .isolated)
        await viewModel.load()
        let changelog = viewModel.files[1]
        #expect(viewModel.canHide(like: changelog))

        viewModel.hide(like: changelog)
        #expect(viewModel.ruleDraft?.pattern == "/CHANGELOG.md")
        #expect(viewModel.ruleMatchesText == "Matches 1 file in this change: CHANGELOG.md.")
        #expect(viewModel.ruleConfirmTitle == "Hide 1 File")

        viewModel.ruleDraft?.pattern = "*.json"
        #expect(viewModel.ruleConfirmTitle == "Hide 2 Files")
        viewModel.ruleDraft?.pattern = "  "
        #expect(!viewModel.canSaveRule)
        #expect(viewModel.ruleMatchesText == "Matches no file in this change.")

        viewModel.ruleDraft?.pattern = " *.md "
        await viewModel.saveRule()
        #expect(source.rules == ["*.md"])
        #expect(viewModel.ruleDraft == nil)
        #expect(viewModel.hidesNoise)
        #expect(viewModel.noiseRules == [NoiseRule(pattern: "*.md", files: 1)])
        #expect(viewModel.listed.map(\.path) == ["Sources/Sync/Queue.swift"])
        #expect(viewModel.noiseGroups.last?.files.map(\.path) == ["CHANGELOG.md"])
        // A file a rule already names offers no other.
        #expect(!viewModel.canHide(like: viewModel.files[1]))

        await viewModel.remove(viewModel.noiseRules[0])
        #expect(source.rules.isEmpty)
        #expect(viewModel.listed.map(\.path) == ["CHANGELOG.md", "Sources/Sync/Queue.swift"])
    }

    /// "Add a Rule…" starts from nothing; a rule that cannot be kept
    /// says why and stays to be changed.
    @Test func aRuleThatCannotBeKeptSaysWhy() async {
        let source = sample()
        let viewModel = ChangesViewModel(source: source, defaults: .isolated)
        await viewModel.load()
        viewModel.addRule()
        #expect(viewModel.ruleDraft == ChangesViewModel.RuleDraft(file: nil, pattern: "", proposals: nil))
        #expect(viewModel.ruleConfirmTitle == "Add the Rule")

        viewModel.ruleDraft?.pattern = "*.snap"
        source.failure = ScryError.Failed(message: "The disk is full.")
        await viewModel.saveRule()
        #expect(viewModel.ruleError == "The disk is full.")
        #expect(viewModel.ruleDraft?.pattern == "*.snap")
        #expect(!viewModel.hidesNoise)
    }

    /// Without a repository to keep rules in and without noise, there is
    /// no switch; the hint strip names it where there is one.
    @Test func theSwitchShowsWhereThereIsNoiseOrRules() async {
        let plain = FakeChanges(files: [FakeChanges.file(0, "a.swift", group: nil)])
        plain.grouped = false
        plain.diffs[0] = FakeChanges.text(lines: 4, changesAt: [1])
        let without = ChangesViewModel(source: plain, defaults: .isolated)
        await without.load()
        #expect(!without.offersNoise)
        #expect(!without.hintStrip.contains(.hideNoise))
        without.toggleNoise()
        #expect(!without.hidesNoise)

        let with = ChangesViewModel(source: sample(), defaults: .isolated)
        await with.load()
        #expect(with.hintStrip.contains(.hideNoise))
    }
}
