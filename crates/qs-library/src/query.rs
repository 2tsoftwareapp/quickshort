//! Filtering and sorting: pure functions over the entry list.
//!
//! Kept free of I/O and UI so re-filtering on every keystroke cannot rescan the
//! folder or re-decode a thumbnail.

use crate::entry::{EntryKind, LibraryEntry};
use jiff::tz::TimeZone;
use jiff::Timestamp;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sort {
    #[default]
    Newest,
    Oldest,
    Name,
}

impl Sort {
    pub fn label(self) -> &'static str {
        match self {
            Sort::Newest => "Newest",
            Sort::Oldest => "Oldest",
            Sort::Name => "Name",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DateFilter {
    #[default]
    All,
    Today,
    Last7Days,
    Last30Days,
}

impl DateFilter {
    pub fn label(self) -> &'static str {
        match self {
            DateFilter::All => "All time",
            DateFilter::Today => "Today",
            DateFilter::Last7Days => "Last 7 days",
            DateFilter::Last30Days => "Last 30 days",
        }
    }

    /// Oldest calendar day in `zone` the filter admits, if it is bounded.
    fn cutoff_day(self, now_unix: i64, zone: &TimeZone) -> Option<i64> {
        let today = day_in(zone, now_unix);
        match self {
            DateFilter::All => None,
            DateFilter::Today => Some(today),
            DateFilter::Last7Days => Some(today - 6),
            DateFilter::Last30Days => Some(today - 29),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct FilterState {
    pub search: String,
    pub kind: Option<EntryKind>,
    pub date: DateFilter,
    pub tag: Option<String>,
    pub favorites_only: bool,
    pub sort: Sort,
    /// File names whose *contents* matched the search text (filled by the
    /// OCR index — `search` still matches names/tags for everything else).
    /// `None` = content search off; an empty set = on but nothing matched.
    pub content_hits: Option<std::collections::BTreeSet<String>>,
}

/// The calendar day `unix` falls on in `zone`, counted in days since
/// 1970-01-01.
fn day_in(zone: &TimeZone, unix: i64) -> i64 {
    let offset = Timestamp::from_second(unix)
        .map(|at| i64::from(zone.to_offset(at).seconds()))
        .unwrap_or(0);
    unix.saturating_add(offset).div_euclid(86_400)
}

/// `YYYY-MM-DD` in the system's time zone, for display.
pub fn format_date(unix: i64) -> String {
    format_date_in(unix, &TimeZone::system())
}

/// [`format_date`] in a given time zone.
pub fn format_date_in(unix: i64, zone: &TimeZone) -> String {
    if unix <= 0 {
        return "—".to_string();
    }
    let (y, m, d) = civil_from_days(day_in(zone, unix));
    format!("{y:04}-{m:02}-{d:02}")
}

/// Howard Hinnant's civil-from-days: days since 1970-01-01 to a calendar date.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

impl FilterState {
    /// Entries admitted by the current search, kind, date and tag filters, in
    /// the selected order. Date filters count days in the system's time zone.
    pub fn apply<'a>(
        &self,
        entries: impl IntoIterator<Item = &'a LibraryEntry>,
        now_unix: i64,
    ) -> Vec<&'a LibraryEntry> {
        self.apply_in(entries, now_unix, &TimeZone::system())
    }

    /// [`FilterState::apply`] with the time zone given, so date buckets are
    /// testable.
    pub fn apply_in<'a>(
        &self,
        entries: impl IntoIterator<Item = &'a LibraryEntry>,
        now_unix: i64,
        zone: &TimeZone,
    ) -> Vec<&'a LibraryEntry> {
        let cutoff = self.date.cutoff_day(now_unix, zone);
        let needle = self.search.trim();
        let hits = self.content_hits.as_ref();
        let mut out: Vec<&LibraryEntry> = entries
            .into_iter()
            .filter(|e| {
                e.matches(needle) || hits.is_some_and(|h| h.contains(&e.file_name))
            })
            .filter(|e| self.kind.is_none_or(|k| e.kind == k))
            .filter(|e| !self.favorites_only || e.favorite)
            .filter(|e| match &self.tag {
                Some(tag) => e.has_tag(tag),
                None => true,
            })
            .filter(|e| match cutoff {
                Some(min_day) => day_in(zone, e.modified_unix) >= min_day,
                None => true,
            })
            .collect();

        match self.sort {
            Sort::Newest => out.sort_by(|a, b| {
                b.modified_unix
                    .cmp(&a.modified_unix)
                    .then_with(|| a.file_name.cmp(&b.file_name))
            }),
            Sort::Oldest => out.sort_by(|a, b| {
                a.modified_unix
                    .cmp(&b.modified_unix)
                    .then_with(|| a.file_name.cmp(&b.file_name))
            }),
            Sort::Name => {
                out.sort_by_key(|a| a.file_name.to_lowercase())
            }
        }
        out
    }
}
