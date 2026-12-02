import Foundation

/// How Scry says when something happened: "12 min ago", or the exact
/// date in a tooltip. Times come from the core in milliseconds since
/// 1970.
enum Moment {
    /// "just now" under a minute, then "12 min ago", "2 days ago".
    static func relative(_ milliseconds: UInt64, now: Date = Date()) -> String {
        let date = Date(timeIntervalSince1970: Double(milliseconds) / 1000)
        // The formatter says "in 0 seconds" for two equal dates.
        guard now.timeIntervalSince(date) >= 60 else { return "just now" }
        return RelativeDateTimeFormatter().localizedString(for: date, relativeTo: now)
    }

    /// "3 Dec 2026 at 09:14:05".
    static func exact(_ milliseconds: UInt64) -> String {
        Date(timeIntervalSince1970: Double(milliseconds) / 1000)
            .formatted(date: .abbreviated, time: .standard)
    }
}
