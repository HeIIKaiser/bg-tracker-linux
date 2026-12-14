//! Battlegrounds leaderboard lookup (MMR display).
//!
//! Blizzard's public leaderboard only lists Battlegrounds players at
//! 8000+ rating, which is why HDT's MMR addon only shows ratings for
//! those players. The whole list is small (a few hundred names per
//! region), so we download all of it and keep it in memory.
//!
//! Names come from OCR of the in-game hover tooltip, so lookups are
//! tolerant of the usual OCR confusions (I/l/1, O/0, stray punctuation)
//! and of one wrong character in longer names.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde::Deserialize;
use tracing::{debug, info, warn};

/// Leaderboard API endpoint (public, no auth).
const API_URL: &str = "https://hearthstone.blizzard.com/en-us/api/community/leaderboardsData";

/// Regions with their own Battlegrounds leaderboard.
pub const ALL_REGIONS: [&str; 3] = ["EU", "US", "AP"];

/// How long a downloaded leaderboard stays fresh.
/// Blizzard's leaderboard ids.
pub const SOLO: &str = "battlegrounds";
pub const DUOS: &str = "battlegroundsduo";

pub const REFRESH_INTERVAL: Duration = Duration::from_secs(5 * 60);

/// Safety cap on pages per region (25 rows per page).
const MAX_PAGES: u32 = 200;

/// One player on the leaderboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeaderboardEntry {
    /// Display name as Blizzard lists it (BattleTag without the #number).
    pub name: String,
    /// Battlegrounds rating (MMR).
    pub rating: u32,
    /// Rank in its region.
    pub rank: u32,
    /// Region code ("EU", "US", "AP").
    pub region: String,
}

/// Result of a name lookup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LookupResult {
    pub entry: LeaderboardEntry,
    /// True when the match needed OCR-tolerant fuzzy matching.
    pub fuzzy: bool,
}

#[derive(Debug, Deserialize)]
struct ApiResponse {
    leaderboard: ApiLeaderboard,
}

#[derive(Debug, Deserialize)]
struct ApiLeaderboard {
    rows: Vec<ApiRow>,
    pagination: Option<ApiPagination>,
}

#[derive(Debug, Deserialize)]
struct ApiRow {
    rank: u32,
    accountid: String,
    rating: u32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiPagination {
    total_pages: u32,
}

/// In-memory copy of the leaderboards with an OCR-tolerant index.
#[derive(Debug, Default)]
pub struct Leaderboard {
    /// Region priority: earlier regions win ties.
    regions: Vec<String>,
    entries: Vec<LeaderboardEntry>,
    /// Exact (case-folded) name -> entry indices.
    exact: HashMap<String, Vec<usize>>,
    /// OCR-folded name -> entry indices.
    folded: HashMap<String, Vec<usize>>,
    fetched_at: Option<Instant>,
}

impl Leaderboard {
    /// Builds a leaderboard from entries; `regions` sets tie-break priority.
    pub fn from_entries(regions: &[String], entries: Vec<LeaderboardEntry>) -> Self {
        let mut lb = Self {
            regions: regions.to_vec(),
            entries,
            ..Default::default()
        };
        for (i, e) in lb.entries.iter().enumerate() {
            lb.exact.entry(exact_key(&e.name)).or_default().push(i);
            lb.folded.entry(ocr_fold(&e.name)).or_default().push(i);
        }
        lb.fetched_at = Some(Instant::now());
        lb
    }

    /// Number of players loaded.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when nothing is loaded.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// True when the data is missing or older than [`REFRESH_INTERVAL`].
    pub fn is_stale(&self) -> bool {
        self.fetched_at.is_none_or(|t| t.elapsed() > REFRESH_INTERVAL)
    }

    /// Looks up an OCR'd tooltip name. Returns `None` for players below
    /// 8000 (not on the leaderboard) or when the match would be ambiguous.
    pub fn lookup(&self, ocr_name: &str) -> Option<LookupResult> {
        let cleaned = clean_ocr_name(ocr_name);
        if cleaned.chars().count() < 2 {
            return None;
        }

        if let Some(idx) = self.exact.get(&exact_key(&cleaned)) {
            return self.pick(idx).map(|entry| LookupResult { entry, fuzzy: false });
        }

        let folded = ocr_fold(&cleaned);
        if let Some(idx) = self.folded.get(&folded) {
            return self.pick(idx).map(|entry| LookupResult { entry, fuzzy: true });
        }

        // One edit away, only for names long enough that this is unlikely
        // to hit a different real player; must be unique.
        if folded.chars().count() >= 6 {
            let hits: Vec<usize> = self
                .folded
                .iter()
                .filter(|(k, _)| edit_distance_le1(k, &folded))
                .flat_map(|(_, v)| v.iter().copied())
                .collect();
            let distinct: std::collections::HashSet<String> =
                hits.iter().map(|&i| ocr_fold(&self.entries[i].name)).collect();
            if distinct.len() == 1 {
                return self.pick(&hits).map(|entry| LookupResult { entry, fuzzy: true });
            }
        }
        None
    }

    /// Chooses among same-name entries by region priority, then rating.
    fn pick(&self, idx: &[usize]) -> Option<LeaderboardEntry> {
        idx.iter()
            .map(|&i| &self.entries[i])
            .min_by_key(|e| {
                let prio = self
                    .regions
                    .iter()
                    .position(|r| r.eq_ignore_ascii_case(&e.region))
                    .unwrap_or(usize::MAX);
                (prio, std::cmp::Reverse(e.rating))
            })
            .cloned()
    }

    /// Downloads all requested regions. Regions that fail are skipped with
    /// a warning; errors only when nothing could be loaded.
    pub async fn fetch(client: &reqwest::Client, regions: &[String]) -> anyhow::Result<Self> {
        Self::fetch_board(client, regions, SOLO).await
    }

    /// Downloads one leaderboard (`SOLO` or `DUOS`).
    pub async fn fetch_board(client: &reqwest::Client, regions: &[String], board: &str) -> anyhow::Result<Self> {
        let mut all = Vec::new();
        for region in regions {
            match fetch_region(client, region, board).await {
                Ok(rows) => {
                    info!("Leaderboard {} {}: {} players", board, region, rows.len());
                    all.extend(rows);
                }
                Err(e) => warn!("Leaderboard {} fetch failed: {:#}", region, e),
            }
        }
        if all.is_empty() {
            anyhow::bail!("no leaderboard data could be downloaded");
        }
        Ok(Self::from_entries(regions, all))
    }
}

async fn fetch_region(client: &reqwest::Client, region: &str, board: &str) -> anyhow::Result<Vec<LeaderboardEntry>> {
    let mut out = Vec::new();
    let mut page = 1;
    let mut total_pages = 1;
    while page <= total_pages && page <= MAX_PAGES {
        let resp: ApiResponse = client
            .get(API_URL)
            .query(&[
                ("region", region),
                ("leaderboardId", board),
                ("page", &page.to_string()),
            ])
            .timeout(Duration::from_secs(15))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if let Some(p) = resp.leaderboard.pagination {
            total_pages = p.total_pages;
        }
        if resp.leaderboard.rows.is_empty() {
            break;
        }
        out.extend(resp.leaderboard.rows.into_iter().map(|r| LeaderboardEntry {
            name: r.accountid,
            rating: r.rating,
            rank: r.rank,
            region: region.to_string(),
        }));
        debug!("Leaderboard {} page {}/{}", region, page, total_pages);
        page += 1;
    }
    Ok(out)
}

/// Strips what OCR adds around a tooltip name: quotes, stray marks,
/// a trailing `#1234`, surrounding whitespace.
pub fn clean_ocr_name(raw: &str) -> String {
    let s = raw.trim();
    let s = s.split('#').next().unwrap_or(s);
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

fn exact_key(name: &str) -> String {
    name.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Folds characters OCR commonly confuses onto one symbol, so
/// "HeIIKaiser", "HellKaiser" and "He11Kaiser" share a key.
pub fn ocr_fold(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'i' | 'l' | '1' | '|' | 'í' | 'ì' => 'l',
            'o' | '0' | 'о' => 'o', // includes Cyrillic о
            'а' => 'a',             // Cyrillic а
            'е' => 'e',             // Cyrillic е
            'с' => 'c',             // Cyrillic с
            'р' => 'p',             // Cyrillic р
            'х' => 'x',             // Cyrillic х
            'у' => 'y',             // Cyrillic у
            '5' => 's',
            other => other,
        })
        .collect()
}

/// True when `a` and `b` differ by at most one insertion, deletion or
/// substitution.
fn edit_distance_le1(a: &str, b: &str) -> bool {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let (la, lb) = (a.len(), b.len());
    if la.abs_diff(lb) > 1 {
        return false;
    }
    let (mut i, mut j, mut edits) = (0, 0, 0);
    while i < la && j < lb {
        if a[i] == b[j] {
            i += 1;
            j += 1;
            continue;
        }
        edits += 1;
        if edits > 1 {
            return false;
        }
        match la.cmp(&lb) {
            std::cmp::Ordering::Greater => i += 1,
            std::cmp::Ordering::Less => j += 1,
            std::cmp::Ordering::Equal => {
                i += 1;
                j += 1;
            }
        }
    }
    edits + (la - i) + (lb - j) <= 1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(name: &str, rating: u32, region: &str) -> LeaderboardEntry {
        LeaderboardEntry {
            name: name.into(),
            rating,
            rank: 1,
            region: region.into(),
        }
    }

    fn sample() -> Leaderboard {
        let regions: Vec<String> = ["EU", "US", "AP"].iter().map(|s| s.to_string()).collect();
        Leaderboard::from_entries(
            &regions,
            vec![
                e("Леший", 17526, "EU"),
                e("Mathrais", 17120, "EU"),
                e("HeIIKaiser", 9001, "EU"),
                e("SuperJJ", 13752, "EU"),
                e("SuperJJ", 12000, "US"),
                e("Dejlity", 8001, "EU"),
                e("Bananabg", 13768, "EU"),
                e("Bananabf", 9000, "EU"),
            ],
        )
    }

    #[test]
    fn exact_case_insensitive() {
        let r = sample().lookup("mathrais").unwrap();
        assert_eq!(r.entry.rating, 17120);
        assert!(!r.fuzzy);
    }

    #[test]
    fn cyrillic_exact() {
        assert_eq!(sample().lookup("Леший").unwrap().entry.rating, 17526);
    }

    #[test]
    fn ocr_quote_and_il_confusion() {
        let r = sample().lookup("‘HellKaiser").unwrap();
        assert_eq!(r.entry.name, "HeIIKaiser");
        assert!(r.fuzzy);
    }

    #[test]
    fn region_priority_breaks_ties() {
        assert_eq!(sample().lookup("SuperJJ").unwrap().entry.region, "EU");
    }

    #[test]
    fn one_edit_fuzzy() {
        assert_eq!(sample().lookup("Dejlitv").unwrap().entry.rating, 8001);
    }

    #[test]
    fn ambiguous_one_edit_rejected() {
        // "Bananabh" is one edit from both Bananabg and Bananabf.
        assert!(sample().lookup("Bananabh").is_none());
    }

    #[test]
    fn unknown_or_short_is_none() {
        let lb = sample();
        assert!(lb.lookup("SomeoneAt6000").is_none());
        assert!(lb.lookup("x").is_none());
    }

    #[test]
    fn battletag_suffix_stripped() {
        assert_eq!(clean_ocr_name(" Mathrais#2455 "), "Mathrais");
    }

    #[test]
    fn edit_distance() {
        assert!(edit_distance_le1("abc", "abc"));
        assert!(edit_distance_le1("abc", "abd"));
        assert!(edit_distance_le1("abc", "ab"));
        assert!(edit_distance_le1("abc", "xabc"));
        assert!(!edit_distance_le1("abc", "axd"));
        assert!(!edit_distance_le1("abc", "a"));
    }

    /// Hits the real API; run with `cargo test -- --ignored live_fetch`.
    #[tokio::test]
    #[ignore]
    async fn live_fetch() {
        let client = reqwest::Client::new();
        let regions = vec!["EU".to_string()];
        let lb = Leaderboard::fetch(&client, &regions).await.unwrap();
        assert!(lb.len() > 10);
        assert!(lb.entries.iter().all(|e| e.rating >= 8000));
    }
}
