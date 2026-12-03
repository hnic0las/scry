import SwiftUI

/// "Ask Claude" in a comment's or a thread's footer: its opinion on the
/// remark, or a plan to fix what it asks. Both go to the Claude Code
/// session watching the repository; nothing is posted.
struct AdviceMenu: View {
    let session: ReviewSessionModel
    let subject: String

    var body: some View {
        if session.canAskAgent {
            Menu {
                Button("Its Opinion on This Comment") { Task { await session.askOpinion(subject) } }
                    .disabled(session.adviceIsAsked(subject, plan: false))
                Button("A Plan to Fix It") { Task { await session.askPlan(subject) } }
                    .disabled(session.adviceIsAsked(subject, plan: true))
            } label: {
                Label("Ask Claude", systemImage: "sparkle")
            }
            .menuStyle(.borderlessButton)
            .controlSize(.small)
            .fixedSize()
            .help("Ask Claude Code what it thinks of this comment, or for a plan to fix what it asks. The opinion is for you alone; you approve the plan in your Claude Code session.")
        }
    }
}

/// Under a comment: the agent's opinion on it, then its plan, each where
/// it stands.
struct AdviceBlocks: View {
    let session: ReviewSessionModel
    let subject: String

    var body: some View {
        if let shown = session.adviceShown(subject, plan: false) {
            AdviceBlock(session: session, subject: subject, plan: false, shown: shown)
        }
        if let shown = session.adviceShown(subject, plan: true) {
            AdviceBlock(session: session, subject: subject, plan: true, shown: shown)
        }
        if let failure = session.adviceError, failure.subject == subject {
            Text(failure.message)
                .font(Metrics.caption)
                .foregroundStyle(Theme.Severity.error)
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}

/// One opinion, or one plan: waiting, answered, or failed.
struct AdviceBlock: View {
    let session: ReviewSessionModel
    let subject: String
    let plan: Bool
    let shown: ReviewSessionModel.AdviceShown
    /// A long plan shows whole.
    @State private var expanded = false

    /// The lines of a plan shown before Show All.
    static let foldedLines = 12

    var body: some View {
        switch shown {
        case .waiting(let seconds):
            ReviewBox(strip: .dashed, padding: 8) {
                HStack(spacing: 6) {
                    ProgressView().controlSize(.small)
                    Text(plan ? "Claude Code is writing a plan…" : "Claude Code is forming an opinion…")
                        .font(Metrics.captionBold)
                        .lineLimit(1)
                    Spacer(minLength: 4)
                    Text(AgentReviewBlock.elapsed(seconds))
                        .font(Metrics.caption)
                        .monospacedDigit()
                        .foregroundStyle(Theme.Surfaces.textSecondary)
                    cancel
                }
                if plan {
                    detail("It shows the plan in your Claude Code session, where you approve it or not.")
                }
                earlier
            }
        case .noSession:
            ReviewBox(strip: nil, padding: 8) {
                HStack(spacing: 6) {
                    PresenceDot(watching: false)
                    Text("Waiting for Claude Code").font(Metrics.captionBold).lineLimit(1)
                    Spacer(minLength: 4)
                    cancel
                }
                detail("The ask is queued. Open Claude Code in this repository and it starts right away.")
                earlier
            }
        case .noAnswer:
            ReviewBox(strip: nil, padding: 8) {
                HStack(spacing: 6) {
                    Image(systemName: "exclamationmark.triangle").foregroundStyle(Theme.Severity.warning)
                    Text("No answer from Claude Code").font(Metrics.captionBold).lineLimit(1)
                    Spacer(minLength: 4)
                    cancel
                }
                detail(plan
                    ? "Nothing came back after half an hour. Look at your Claude Code session: it writes the plan when what it was doing can be paused. A session opened now would not pick this ask up: cancel it and ask again."
                    : "Nothing came back after ten minutes. Look at your Claude Code session: it may be busy or waiting for you. A session opened now would not pick this ask up: cancel it and ask again.")
                earlier
            }
        case .failed(let answer):
            ReviewBox(strip: nil, padding: 8) {
                HStack(spacing: 6) {
                    Image(systemName: "exclamationmark.triangle").foregroundStyle(Theme.Severity.warning)
                    Text("Claude Code reported a problem").font(Metrics.captionBold).lineLimit(1)
                }
                Text(answer.text)
                    .font(Metrics.code)
                    .foregroundStyle(Theme.Surfaces.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
                HStack(spacing: 12) {
                    by(answer)
                    Spacer(minLength: 4)
                    again
                    remove
                }
                .font(Metrics.caption)
            }
        case .answered(let answer):
            ReviewBox(strip: .solid, padding: 8) {
                HStack(spacing: 6) {
                    Image(systemName: "sparkle")
                        .font(.system(size: 11))
                        .foregroundStyle(Theme.Provenance.agent)
                    Text(plan ? "Plan" : "Opinion").font(Metrics.captionBold).lineLimit(1).fixedSize()
                    tag(for: answer)
                    by(answer)
                    Spacer(minLength: 0)
                }
                text(answer)
                HStack(spacing: 12) {
                    Text(Self.note(plan: plan, standing: answer.standing))
                        .font(Metrics.caption)
                        .foregroundStyle(Theme.Surfaces.textSecondary)
                        .lineLimit(2)
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 4)
                    if !plan, session.adviceShown(subject, plan: true) == nil {
                        Button("Plan Fix") { Task { await session.askPlan(subject) } }
                            .controlSize(.small)
                            .fixedSize()
                            .help("Ask Claude Code for a plan to fix what this comment asks; you approve it in your Claude Code session")
                    }
                    again
                    remove
                }
                .font(Metrics.caption)
            }
            .accessibilityElement(children: .contain)
            .accessibilityLabel(plan ? "Plan by \(answer.byName)" : "Opinion of \(answer.byName)")
        }
    }

    /// The answer's Markdown; a long plan folded until Show All.
    @ViewBuilder
    private func text(_ answer: AdviceAnswer) -> some View {
        let long = plan && answer.text.split(separator: "\n", omittingEmptySubsequences: false).count > Self.foldedLines
        Group {
            if long && !expanded {
                Text(MarkdownText.flat(answer.text))
                    .lineLimit(Self.foldedLines)
                    .fixedSize(horizontal: false, vertical: true)
            } else {
                MarkdownText(text: answer.text)
            }
        }
        .font(.system(size: 13))
        .textSelection(.enabled)
        if long {
            Button(expanded ? "Show Less" : "Show All") { expanded.toggle() }
                .buttonStyle(.link)
                .font(Metrics.caption)
        }
    }

    /// While asked again: the last answer, quiet.
    @ViewBuilder
    private var earlier: some View {
        if let answer = session.adviceEarlier(subject, plan: plan) {
            Text(MarkdownText.flat(answer.text))
                .font(Metrics.callout)
                .foregroundStyle(Theme.Surfaces.textSecondary)
                .lineLimit(4)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private var cancel: some View {
        Button("Cancel") { Task { await session.cancelAdvice(subject, plan: plan) } }
            .controlSize(.small)
            .fixedSize()
            .help("Take the ask back")
    }

    private var again: some View {
        Button("Ask Again") {
            Task { plan ? await session.askPlan(subject) : await session.askOpinion(subject) }
        }
        .buttonStyle(.plain)
        .fixedSize()
        .help(plan ? "Ask Claude Code for another plan" : "Ask Claude Code for its opinion again")
    }

    private var remove: some View {
        Button("Remove") { Task { await session.forgetAdvice(subject, plan: plan) } }
            .buttonStyle(.plain)
            .fixedSize()
            .help(plan ? "Remove this plan from Scry; what the session did stays" : "Remove this opinion")
    }

    /// "Claude Code · 2 min ago".
    private func by(_ answer: AdviceAnswer) -> some View {
        Text("\(answer.byName) · \(Moment.relative(answer.at, now: session.adviceNow))")
            .font(Metrics.caption)
            .foregroundStyle(Theme.Surfaces.textSecondary)
            .monospacedDigit()
            .lineLimit(1)
            .help(Moment.exact(answer.at))
    }

    private func detail(_ text: String) -> some View {
        Text(text)
            .font(Metrics.caption)
            .foregroundStyle(Theme.Surfaces.textSecondary)
            .fixedSize(horizontal: false, vertical: true)
    }

    @ViewBuilder
    private func tag(for answer: AdviceAnswer) -> some View {
        if let word = Self.word(answer) {
            let waits = answer.standing == .proposed
            let color = waits ? Theme.States.needsReview : Theme.Surfaces.textSecondary
            Text(word)
                .font(.system(size: 10, weight: .medium))
                .foregroundStyle(color)
                .padding(.horizontal, 5)
                .frame(height: 16)
                .overlay(Capsule().stroke(color.opacity(0.6)))
                .fixedSize()
        }
    }

    /// The verdict of an opinion, or where a plan stands, in a word.
    static func word(_ answer: AdviceAnswer) -> String? {
        if let standing = answer.standing {
            return switch standing {
            case .proposed: "Waits for you"
            case .approved: "Approved"
            case .done: "Done"
            case .dropped: "Dropped"
            }
        }
        return switch answer.verdict {
        case .agree: "Agrees"
        case .partly: "Agrees in part"
        case .disagree: "Disagrees"
        case .cannotTell: "Cannot tell"
        case nil: nil
        }
    }

    /// What the block's last line says.
    static func note(plan: Bool, standing: PlanStanding?) -> String {
        guard plan else { return "Only you see it" }
        return switch standing {
        case .proposed: "Approve it in Claude Code, or not."
        case .approved: "Claude Code is carrying it out."
        case .done: "Carried out in Claude Code."
        case .dropped: "Not carried out."
        case nil: ""
        }
    }
}
