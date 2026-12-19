pub mod auth;
pub mod gateway;
pub mod media;
pub mod models;
pub mod releases;

use std::sync::{Arc, Mutex};

use reqwest::cookie::Jar;
use reqwest::Client;

use crate::api::auth::Session;
use crate::api::models::DeezerError;

pub(crate) const GW_LIGHT_URL: &str = "https://www.deezer.com/ajax/gw-light.php";

pub struct DeezerClient {
    pub(crate) http: Client,
    pub(crate) cookie_jar: Arc<Jar>,
    pub(crate) session: Mutex<Option<Session>>,
    /// Serializes gateway token refreshes so concurrent calls hitting an
    /// expired `api_token` share a single `deezer.getUserData` round-trip.
    pub(crate) gw_refresh_lock: tokio::sync::Mutex<()>,
    /// Profiles the ARL can switch to, listed at login.
    pub(crate) family_profiles: Vec<crate::api::models::FamilyProfile>,
    // Never serialized or included in Debug: the shared ARL is a credential.
    pub(crate) profile_auth: Option<(u64, String)>,
    /// Cached JWT for pipe.deezer.com GraphQL API. Lazily fetched.
    pub(crate) jwt_cache: Mutex<Option<String>>,
    /// Overridable gateway endpoint for unit tests against a local mock server.
    #[cfg(test)]
    pub(crate) gw_light_url_override: Option<String>,
}

impl DeezerClient {
    pub fn new() -> Result<Self, DeezerError> {
        let cookie_jar = Arc::new(Jar::default());

        let http = Client::builder()
            .cookie_provider(Arc::clone(&cookie_jar))
            .user_agent("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
            .timeout(std::time::Duration::from_secs(30))
            .connect_timeout(std::time::Duration::from_secs(10))
            .build()
            .map_err(|e| DeezerError::Http(e.to_string()))?;

        Ok(Self {
            http,
            cookie_jar,
            session: Mutex::new(None),
            gw_refresh_lock: tokio::sync::Mutex::new(()),
            family_profiles: Vec::new(),
            profile_auth: None,
            jwt_cache: Mutex::new(None),
            #[cfg(test)]
            gw_light_url_override: None,
        })
    }

    pub fn http(&self) -> &Client {
        &self.http
    }

    pub fn is_authenticated(&self) -> bool {
        self.session().is_some()
    }

    pub fn session(&self) -> Option<Session> {
        self.session.lock().ok().and_then(|s| s.clone())
    }

    pub(crate) fn require_session(&self) -> Result<Session, DeezerError> {
        self.session()
            .ok_or_else(|| DeezerError::Auth("Not authenticated".into()))
    }

    pub(crate) fn set_session(&self, session: Option<Session>) {
        if let Ok(mut guard) = self.session.lock() {
            *guard = session;
        }
    }

    pub(crate) fn gw_light_url(&self) -> &str {
        #[cfg(test)]
        if let Some(ref url) = self.gw_light_url_override {
            return url.as_str();
        }
        GW_LIGHT_URL
    }
}
