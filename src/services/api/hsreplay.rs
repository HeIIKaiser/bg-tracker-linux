//! HSReplay/Tier7 API client for Battlegrounds statistics.

use super::auth::{AuthManager, AuthToken, TrialData, TrialStatus};
use super::client::{ApiClient, ApiError};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::Mutex;
use tracing::{info, warn};

/// Base URLs for HSReplay API.
const HSREPLAY_API_BASE: &str = "https://hsreplay.net/api/v1";
const TIER7_API_BASE: &str = "https://api.hsreplay.net/v1/battlegrounds";

/// Trial system identifier.
const TRIAL_NAME: &str = "tier7-overlay";

/// Hero pick stats request parameters.
#[derive(Debug, Clone, Serialize)]
pub struct HeroPickStatsParams {
    pub hero_dbf_ids: Vec<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub battlegrounds_races: Option<Vec<i32>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anomaly_dbf_id: Option<i32>,
    pub language_code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub battlegrounds_rating: Option<i32>,
    #[serde(default)]
    pub is_reroll: bool,
}

impl Default for HeroPickStatsParams {
    fn default() -> Self {
        Self {
            hero_dbf_ids: Vec::new(),
            battlegrounds_races: None,
            anomaly_dbf_id: None,
            language_code: "enUS".to_string(),
            battlegrounds_rating: None,
            is_reroll: false,
        }
    }
}

/// Single hero pick statistics.
#[derive(Debug, Clone, Deserialize)]
pub struct HeroPickStats {
    pub hero_dbf_id: i32,
    #[serde(default)]
    pub tier: i32,
    #[serde(default)]
    pub avg_placement: f64,
    #[serde(default)]
    pub pick_rate: f64,
    #[serde(default)]
    pub placement_distribution: Vec<f64>,
}

/// Response containing stats for all requested heroes.
#[derive(Debug, Clone, Deserialize)]
pub struct HeroPickStatsResponse {
    #[serde(default)]
    pub results: Vec<HeroPickStats>,
}

/// Hero guide from public API (fallback).
#[derive(Debug, Clone, Deserialize)]
pub struct HeroGuide {
    pub id: i32,
    pub hero: i32,
    #[serde(default)]
    pub published_guide: String,
    /// Favorable tribes - API can return null, empty array, or array of tribe IDs
    #[serde(default, deserialize_with = "deserialize_nullable_vec")]
    pub favorable_tribes: Vec<i32>,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub buddy_guide: String,
    #[serde(default)]
    pub ready: bool,
}

/// Deserialize a nullable Vec - handles both null and missing fields as empty Vec.
fn deserialize_nullable_vec<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de>,
{
    Option::<Vec<T>>::deserialize(deserializer).map(|opt| opt.unwrap_or_default())
}

/// Combined hero info with stats and/or guide.
#[derive(Debug, Clone)]
pub struct HeroInfo {
    pub dbf_id: i32,
    pub tier: Option<i32>,
    pub avg_placement: Option<f64>,
    pub pick_rate: Option<f64>,
    pub guide: Option<String>,
}

impl HeroInfo {
    /// Get tier as letter grade (S, A, B, C, D).
    pub fn tier_letter(&self) -> Option<char> {
        self.tier.map(|t| match t {
            1 => 'S',
            2 => 'A',
            3 => 'B',
            4 => 'C',
            _ => 'D',
        })
    }
}

/// Error type for HSReplay API operations.
#[derive(Debug)]
pub enum HSReplayError {
    /// API request failed
    Api(ApiError),
    /// No authentication available
    NoAuth,
    /// Trial tokens exhausted
    TrialsExhausted,
    /// Failed to activate trial
    TrialActivationFailed(String),
}

impl std::fmt::Display for HSReplayError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HSReplayError::Api(e) => write!(f, "API error: {}", e),
            HSReplayError::NoAuth => write!(f, "No authentication available"),
            HSReplayError::TrialsExhausted => write!(f, "Trial tokens exhausted"),
            HSReplayError::TrialActivationFailed(msg) => {
                write!(f, "Trial activation failed: {}", msg)
            }
        }
    }
}

impl std::error::Error for HSReplayError {}

impl From<ApiError> for HSReplayError {
    fn from(e: ApiError) -> Self {
        HSReplayError::Api(e)
    }
}

/// HSReplay/Tier7 API client.
pub struct HSReplayClient {
    client: ApiClient,
    auth: Arc<Mutex<AuthManager>>,
}

impl HSReplayClient {
    /// Create a new HSReplay client.
    pub fn new() -> Self {
        Self {
            client: ApiClient::new(),
            auth: Arc::new(Mutex::new(AuthManager::new())),
        }
    }

    /// Create a client with custom auth manager (for testing).
    pub fn with_auth(auth: AuthManager) -> Self {
        Self {
            client: ApiClient::new(),
            auth: Arc::new(Mutex::new(auth)),
        }
    }

    /// Set the current game ID for trial token management.
    pub async fn set_game_id(&self, game_id: u32) {
        let mut auth = self.auth.lock().await;
        auth.set_game_id(game_id);
    }

    /// Clear the current game (game ended).
    pub async fn clear_game(&self) {
        let mut auth = self.auth.lock().await;
        auth.clear_game();
    }

    /// Set account IDs extracted from Power.log for trial activation.
    ///
    /// This allows trial token activation without OAuth.
    /// Called when we parse the local player's GameAccountId from the log.
    pub async fn set_account_ids(&self, hi: u64, lo: u64) {
        let mut auth = self.auth.lock().await;
        auth.set_account_ids_from_log(hi, lo);
    }

    /// Check if account IDs are available for trial activation.
    pub async fn has_account_ids(&self) -> bool {
        let mut auth = self.auth.lock().await;
        auth.has_account_ids()
    }

    /// Get hero pick statistics from Tier7 API.
    ///
    /// Requires Tier7 Premium or trial token.
    pub async fn get_hero_pick_stats(
        &self,
        params: &HeroPickStatsParams,
    ) -> Result<Vec<HeroInfo>, HSReplayError> {
        let token = self.get_auth_token().await?;

        let url = format!("{}/hero-picking/", TIER7_API_BASE);

        // Build request with auth header
        let request = self.client.inner().post(&url).json(params);

        let request = match &token {
            AuthToken::OAuth(t) => request.bearer_auth(t),
            AuthToken::Trial(t) => request.header("X-Trial-Token", t),
            AuthToken::None => return Err(HSReplayError::NoAuth),
        };

        let response = request
            .send()
            .await
            .map_err(|e| ApiError::Network(e.to_string()))?;

        if response.status() == reqwest::StatusCode::UNAUTHORIZED {
            return Err(HSReplayError::NoAuth);
        }

        let stats: HeroPickStatsResponse = response
            .json()
            .await
            .map_err(|e| ApiError::ParseError(e.to_string()))?;

        Ok(stats
            .results
            .into_iter()
            .map(|s| HeroInfo {
                dbf_id: s.hero_dbf_id,
                tier: Some(s.tier),
                avg_placement: Some(s.avg_placement),
                pick_rate: Some(s.pick_rate),
                guide: None,
            })
            .collect())
    }

    /// Get hero guides from public API (no auth required).
    ///
    /// This is the fallback when Tier7 access is unavailable.
    pub async fn get_hero_guides(&self, language: &str) -> Result<Vec<HeroGuide>, HSReplayError> {
        let url = format!(
            "{}/battlegrounds/hero_guides/?game_language={}",
            HSREPLAY_API_BASE, language
        );

        // The API returns an array directly, not wrapped in a results field
        let guides: Vec<HeroGuide> = self.client.get(&url).await?;
        Ok(guides)
    }

    /// Get hero info using public guides (no authentication required).
    ///
    /// Note: Premium tier stats require OAuth authentication which is not
    /// currently implemented. This function uses the public hero guides
    /// endpoint which provides text guides but not tier ratings.
    pub async fn get_hero_info(
        &self,
        hero_dbf_ids: &[i32],
        language: &str,
    ) -> Result<Vec<HeroInfo>, HSReplayError> {
        // Use public guides (no auth required)
        let guides = self.get_hero_guides(language).await?;
        info!("Fetched {} hero guides from public API", guides.len());

        let hero_infos: Vec<HeroInfo> = hero_dbf_ids
            .iter()
            .map(|&dbf_id| {
                let guide_data = guides.iter().find(|g| g.hero == dbf_id && !g.hidden);

                HeroInfo {
                    dbf_id,
                    tier: None,
                    avg_placement: None,
                    pick_rate: None,
                    guide: guide_data.map(|g| g.published_guide.clone()),
                }
            })
            .collect();

        Ok(hero_infos)
    }

    /// Get the best available auth token, activating trial if needed.
    async fn get_auth_token(&self) -> Result<AuthToken, HSReplayError> {
        let mut auth = self.auth.lock().await;
        let token = auth.get_token();

        if token.is_authenticated() {
            return Ok(token);
        }

        // Try to activate a trial
        if let Some((account_hi, account_lo)) = auth.account_ids() {
            match self.activate_trial(account_hi, account_lo).await {
                Ok(trial_data) => {
                    if let Err(e) = auth.save_trial(trial_data.clone()) {
                        warn!("Failed to save trial data: {}", e);
                    }
                    return Ok(AuthToken::Trial(trial_data.token));
                }
                Err(e) => {
                    warn!("Failed to activate trial: {}", e);
                }
            }
        }

        Err(HSReplayError::NoAuth)
    }

    /// Activate a trial token.
    async fn activate_trial(
        &self,
        account_hi: u64,
        account_lo: u64,
    ) -> Result<TrialData, HSReplayError> {
        let url = format!(
            "{}/trial/activate/?trial={}&account_hi={}&account_lo={}",
            TIER7_API_BASE, TRIAL_NAME, account_hi, account_lo
        );

        #[derive(Deserialize)]
        struct ActivateResponse {
            token: String,
            #[serde(default)]
            remaining: i32,
            #[serde(default)]
            reset_hours: f32,
        }

        let response: ActivateResponse = self.client.post(&url, &()).await?;

        if response.remaining == 0 && response.token.is_empty() {
            return Err(HSReplayError::TrialsExhausted);
        }

        Ok(TrialData {
            token: response.token,
            game_id: 0, // Will be set by caller
            remaining_trials: response.remaining,
            hours_until_reset: response.reset_hours,
        })
    }

    /// Check trial status for an account.
    pub async fn get_trial_status(
        &self,
        account_hi: u64,
        account_lo: u64,
    ) -> Result<TrialStatus, HSReplayError> {
        let url = format!(
            "{}/trial/status/?trial={}&account_hi={}&account_lo={}",
            TIER7_API_BASE, TRIAL_NAME, account_hi, account_lo
        );

        let status: TrialStatus = self.client.get(&url).await?;
        Ok(status)
    }

    /// Check if we have any form of authentication available.
    pub async fn is_authenticated(&self) -> bool {
        let mut auth = self.auth.lock().await;
        auth.get_token().is_authenticated()
    }

    /// Check if we have Tier7 Premium access.
    pub async fn has_tier7_premium(&self) -> bool {
        let mut auth = self.auth.lock().await;
        auth.has_tier7_premium()
    }
}

impl Default for HSReplayClient {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_hero_pick_stats_params_default() {
        let params = HeroPickStatsParams::default();
        assert!(params.hero_dbf_ids.is_empty());
        assert_eq!(params.language_code, "enUS");
        assert!(!params.is_reroll);
    }

    #[test]
    fn test_hero_info_tier_letter() {
        let info = HeroInfo {
            dbf_id: 1,
            tier: Some(1),
            avg_placement: Some(3.5),
            pick_rate: Some(0.15),
            guide: None,
        };
        assert_eq!(info.tier_letter(), Some('S'));

        let info_b = HeroInfo {
            dbf_id: 2,
            tier: Some(3),
            avg_placement: None,
            pick_rate: None,
            guide: None,
        };
        assert_eq!(info_b.tier_letter(), Some('B'));

        let info_none = HeroInfo {
            dbf_id: 3,
            tier: None,
            avg_placement: None,
            pick_rate: None,
            guide: Some("Guide text".to_string()),
        };
        assert_eq!(info_none.tier_letter(), None);
    }

    #[test]
    fn test_hsreplay_error_display() {
        let err = HSReplayError::NoAuth;
        assert_eq!(err.to_string(), "No authentication available");

        let err = HSReplayError::TrialsExhausted;
        assert_eq!(err.to_string(), "Trial tokens exhausted");
    }

    #[test]
    fn test_client_creation() {
        let client = HSReplayClient::new();
        // Just verify it doesn't panic
        drop(client);
    }

    #[test]
    fn test_hero_guide_deserialize_with_null_favorable_tribes() {
        // Test that favorable_tribes can be null (as returned by the real API)
        let json = r#"{
            "id": 705,
            "hero": 129173,
            "published_guide": "",
            "last_updated": null,
            "favorable_tribes": null,
            "hidden": false,
            "buddy_guide": "",
            "ready": false
        }"#;

        let guide: HeroGuide = serde_json::from_str(json).expect("Should deserialize");
        assert_eq!(guide.id, 705);
        assert_eq!(guide.hero, 129173);
        assert!(guide.favorable_tribes.is_empty());
    }

    #[test]
    fn test_hero_guide_deserialize_with_empty_array_favorable_tribes() {
        // Test that favorable_tribes can be an empty array
        let json = r#"{
            "id": 696,
            "hero": 117425,
            "published_guide": "Test guide",
            "favorable_tribes": [],
            "hidden": false,
            "buddy_guide": "Buddy guide",
            "ready": true
        }"#;

        let guide: HeroGuide = serde_json::from_str(json).expect("Should deserialize");
        assert_eq!(guide.id, 696);
        assert!(guide.favorable_tribes.is_empty());
    }

    #[test]
    fn test_hero_guide_deserialize_with_populated_favorable_tribes() {
        // Test that favorable_tribes works with actual tribe IDs
        let json = r#"{
            "id": 698,
            "hero": 118510,
            "published_guide": "Test guide",
            "favorable_tribes": [17, 23],
            "hidden": false,
            "buddy_guide": "Buddy guide",
            "ready": true
        }"#;

        let guide: HeroGuide = serde_json::from_str(json).expect("Should deserialize");
        assert_eq!(guide.id, 698);
        assert_eq!(guide.favorable_tribes, vec![17, 23]);
    }
}
