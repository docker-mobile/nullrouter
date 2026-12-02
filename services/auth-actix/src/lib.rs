#![allow(clippy::future_not_send)]
#![allow(clippy::manual_let_else)]
#![allow(clippy::format_push_string)]
mod clock;
mod config;
pub mod contracts;
pub mod errors;
pub mod lockout;
pub mod oidc;
pub mod password;
pub mod responses;
pub mod routes;
pub mod saml;
pub mod session;
pub mod settings_client;
pub(crate) mod sso_routes;
pub mod state_client;
pub mod users_client;

use std::sync::{Arc, Mutex};
use std::time::Duration;

pub use clock::{Clock, SystemClock};
pub use config::{AuthConfig, AuthConfigError, LockoutConfig, PasswordConfig};
pub use settings_client::{AuthSettings, AuthSettingsProvider, SettingsError};
pub use state_client::{ApiKeyValidation, ApiKeyValidator, StateValidationError};
pub use users_client::{UserDirectory, UsersError, Verdict, VerifiedUser};

use lockout::LockoutStore;
use oidc::OidcHttp;
use password::PasswordVerifier;
use session::{SessionCodec, SessionTuning};
use settings_client::HttpAuthSettingsProvider;
use state_client::HttpApiKeyValidator;
use users_client::HttpUserDirectory;

pub const SERVICE_NAME: &str = "nullrouter-auth";
pub const DEFAULT_HOST: &str = "127.0.0.1";
pub const DEFAULT_PORT: u16 = 20135;

/// A persisted 0 inherits the fallback.
fn inherit<T: Copy + Default + PartialEq>(value: T, fallback: T) -> T {
    if value == T::default() {
        fallback
    } else {
        value
    }
}

#[derive(Clone)]
#[allow(missing_debug_implementations)]
pub struct AuthService {
    inner: Arc<AuthServiceInner>,
}

struct AuthServiceInner {
    config: AuthConfig,
    clock: Arc<dyn Clock>,
    password: PasswordVerifier,
    session: SessionCodec,
    lockout: Mutex<LockoutStore>,
    key_validator: ValidatorBackend,
    settings: SettingsBackend,
    /// The last settings projection, with when it was read.
    ///
    /// Cached so the status path — which every signed-in page polls — does not
    /// put a state round trip on every dashboard request.
    settings_cache: Mutex<Option<(std::time::Instant, AuthSettings)>>,
    directory: DirectoryBackend,
    oidc_http: Option<OidcHttp>,
}

enum ValidatorBackend {
    Http(HttpApiKeyValidator),
    Custom(Arc<dyn ApiKeyValidator>),
}

enum SettingsBackend {
    Http(HttpAuthSettingsProvider),
    Custom(Arc<dyn AuthSettingsProvider>),
}

enum DirectoryBackend {
    Http(HttpUserDirectory),
    Custom(Arc<dyn UserDirectory>),
}

impl AuthService {
    pub fn from_config(config: AuthConfig) -> Result<Self, AuthConfigError> {
        config.validate()?;
        let validator = HttpApiKeyValidator::new(
            config.state_validation_url().clone(),
            config.state_timeout(),
        )?;
        let settings = HttpAuthSettingsProvider::new(
            config.state_auth_settings_url().clone(),
            config.state_timeout(),
        )?;
        let directory = HttpUserDirectory::new(
            config.state_users_verify_url().clone(),
            config.state_timeout(),
        )?;
        Self::new_inner(
            config,
            Arc::new(SystemClock),
            ValidatorBackend::Http(validator),
            SettingsBackend::Http(settings),
            DirectoryBackend::Http(directory),
        )
    }

    pub fn with_dependencies(
        config: AuthConfig,
        clock: Arc<dyn Clock>,
        key_validator: Arc<dyn ApiKeyValidator>,
    ) -> Result<Self, AuthConfigError> {
        let settings = HttpAuthSettingsProvider::new(
            config.state_auth_settings_url().clone(),
            config.state_timeout(),
        )?;
        let directory = HttpUserDirectory::new(
            config.state_users_verify_url().clone(),
            config.state_timeout(),
        )?;
        Self::new_inner(
            config,
            clock,
            ValidatorBackend::Custom(key_validator),
            SettingsBackend::Http(settings),
            DirectoryBackend::Http(directory),
        )
    }

    /// Build a service with a caller-supplied settings source.
    ///
    /// Lets a test drive the OIDC and SAML routes without a running state
    /// service, which is what makes the "callback rejects a bad state" and
    /// "metadata contains the configured issuer" cases testable at all.
    pub fn with_settings_provider(
        config: AuthConfig,
        clock: Arc<dyn Clock>,
        key_validator: Arc<dyn ApiKeyValidator>,
        settings: Arc<dyn AuthSettingsProvider>,
    ) -> Result<Self, AuthConfigError> {
        let directory = HttpUserDirectory::new(
            config.state_users_verify_url().clone(),
            config.state_timeout(),
        )?;
        Self::new_inner(
            config,
            clock,
            ValidatorBackend::Custom(key_validator),
            SettingsBackend::Custom(settings),
            DirectoryBackend::Http(directory),
        )
    }

    /// Build a service with a caller-supplied credential directory.
    ///
    /// The sign-in path is the one place where "the credential store is down" and "that password is
    /// wrong" must not look alike, and that distinction is only testable with a directory a test
    /// controls.
    pub fn with_directory(
        config: AuthConfig,
        clock: Arc<dyn Clock>,
        key_validator: Arc<dyn ApiKeyValidator>,
        settings: Arc<dyn AuthSettingsProvider>,
        directory: Arc<dyn UserDirectory>,
    ) -> Result<Self, AuthConfigError> {
        Self::new_inner(
            config,
            clock,
            ValidatorBackend::Custom(key_validator),
            SettingsBackend::Custom(settings),
            DirectoryBackend::Custom(directory),
        )
    }

    fn new_inner(
        config: AuthConfig,
        clock: Arc<dyn Clock>,
        key_validator: ValidatorBackend,
        settings: SettingsBackend,
        directory: DirectoryBackend,
    ) -> Result<Self, AuthConfigError> {
        config.validate()?;
        Ok(Self {
            inner: Arc::new(AuthServiceInner {
                password: PasswordVerifier::new(config.password().clone()),
                session: SessionCodec::new(
                    config.session_secret(),
                    config.session_ttl(),
                    config.secure_cookie(),
                ),
                lockout: Mutex::new(LockoutStore::new(config.lockout().clone())),
                settings_cache: Mutex::new(None),
                oidc_http: OidcHttp::new(config.oidc_timeout()).ok(),
                config,
                clock,
                key_validator,
                settings,
                directory,
            }),
        })
    }

    pub(crate) fn config(&self) -> &AuthConfig {
        &self.inner.config
    }

    pub(crate) fn now(&self) -> u64 {
        self.inner.clock.now_seconds()
    }

    pub(crate) fn password(&self) -> &PasswordVerifier {
        &self.inner.password
    }

    pub(crate) fn session(&self) -> &SessionCodec {
        &self.inner.session
    }

    pub(crate) fn lockout(&self) -> &Mutex<LockoutStore> {
        &self.inner.lockout
    }

    pub(crate) async fn validate_api_key(
        &self,
        api_key: &str,
    ) -> Result<ApiKeyValidation, StateValidationError> {
        match &self.inner.key_validator {
            ValidatorBackend::Http(validator) => validator.validate(api_key).await,
            ValidatorBackend::Custom(validator) => validator.validate(api_key).await,
        }
    }

    /// Check a username and password against the managed accounts.
    pub(crate) async fn verify_user(
        &self,
        username: &str,
        password: &str,
    ) -> Result<Verdict, UsersError> {
        match &self.inner.directory {
            DirectoryBackend::Http(directory) => directory.verify(username, password).await,
            DirectoryBackend::Custom(directory) => directory.verify(username, password).await,
        }
    }

    /// Whether any managed account exists.
    ///
    /// Asked with an empty credential, which can never match: the answer that matters is the
    /// `sharedPasswordActive` flag the directory returns alongside the refusal. An unreachable store
    /// reports `true` -- the safe reading, because it makes the dashboard show the migration notice
    /// rather than claim accounts are configured when that could not be checked.
    pub(crate) async fn users_configured(&self) -> bool {
        !matches!(
            self.verify_user("", "").await,
            Ok(Verdict::NoUsersConfigured) | Err(_)
        )
    }

    /// The stored SSO configuration, secrets included.
    ///
    /// Cached for 250ms so this read — which is on the status path — does not
    /// put a state round trip on every dashboard request. A failed refresh
    /// serves the last good projection: "state is down" must not read as "SSO
    /// is not configured", and the stale value says what was actually
    /// configured. A fresh read also reconfigures the session codec, the
    /// lockout limits, and the settings-driven public origin.
    pub(crate) async fn auth_settings(&self) -> Result<AuthSettings, SettingsError> {
        const SETTINGS_TTL: Duration = Duration::from_millis(250);

        if let Ok(cache) = self.inner.settings_cache.lock()
            && let Some((read_at, settings)) = cache.as_ref()
            && read_at.elapsed() <= SETTINGS_TTL
        {
            return Ok(settings.clone());
        }
        let fetched = match &self.inner.settings {
            SettingsBackend::Http(provider) => provider.settings().await,
            SettingsBackend::Custom(provider) => provider.settings().await,
        };
        match fetched {
            Ok(settings) => {
                if let Ok(mut cache) = self.inner.settings_cache.lock() {
                    *cache = Some((std::time::Instant::now(), settings.clone()));
                }
                self.reconfigure(&settings);
                Ok(settings)
            }
            Err(error) => {
                if let Ok(cache) = self.inner.settings_cache.lock()
                    && let Some((_, settings)) = cache.as_ref()
                {
                    return Ok(settings.clone());
                }
                Err(error)
            }
        }
    }

    /// Apply the settings the cache just refreshed.
    ///
    /// Each knob falls back to the boot configuration per 0/unset key, so an
    /// env-configured deployment keeps working until a value is saved.
    fn reconfigure(&self, settings: &AuthSettings) {
        let ttl = if settings.auth_session_ttl_seconds == 0 {
            self.inner.config.session_ttl()
        } else {
            Duration::from_secs(settings.auth_session_ttl_seconds)
        };
        let secure_cookie = settings
            .auth_secure_cookie
            .unwrap_or_else(|| self.inner.config.secure_cookie());
        self.inner
            .session
            .set_tuning(SessionTuning { ttl, secure_cookie });
        if let Ok(mut store) = self.inner.lockout.lock() {
            store.set_config(self.lockout_config(settings));
        }
    }

    /// The lockout limits the settings describe.
    fn lockout_config(&self, settings: &AuthSettings) -> LockoutConfig {
        let boot = self.inner.config.lockout();
        LockoutConfig {
            threshold: inherit(settings.auth_lockout_threshold, boot.threshold),
            window: Duration::from_secs(inherit(
                settings.auth_lockout_window_seconds,
                boot.window.as_secs(),
            )),
            lock_duration: Duration::from_secs(inherit(
                settings.auth_lockout_duration_seconds,
                boot.lock_duration.as_secs(),
            )),
            capacity: usize::try_from(inherit(
                settings.auth_lockout_capacity,
                u64::try_from(boot.capacity).unwrap_or(u64::MAX),
            ))
            .unwrap_or(usize::MAX),
        }
    }

    /// The origin used to build a `redirect_uri` or an ACS URL.
    ///
    /// The settings projection wins over the boot configuration: both are
    /// operator-explicit, and the settings one changes without a restart. The
    /// request's own host and the loopback default follow, as before.
    pub(crate) fn public_origin_or(&self, from_request: Option<&str>) -> String {
        if let Ok(cache) = self.inner.settings_cache.lock()
            && let Some((_, settings)) = cache.as_ref()
        {
            let origin = settings.auth_public_origin.trim().trim_end_matches('/');
            if !origin.is_empty() {
                return origin.to_owned();
            }
        }
        self.inner.config.public_origin_or(from_request)
    }

    /// The OIDC HTTP client, absent only when it could not be constructed.
    pub(crate) fn oidc_http(&self) -> Option<&OidcHttp> {
        self.inner.oidc_http.as_ref()
    }
}

pub fn configure(service: AuthService) -> impl FnOnce(&mut actix_web::web::ServiceConfig) {
    move |config| routes::configure(config, service)
}

#[cfg(test)]
mod settings_cache_tests {
    use super::{
        AuthConfig, AuthSettings, AuthSettingsProvider, PasswordConfig, SettingsError, inherit,
    };
    use crate::state_client::{ApiKeyValidation, ApiKeyValidator, StateValidationError};
    use crate::{AuthService, SystemClock};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct ScriptedSettings(AtomicU64);

    #[async_trait::async_trait]
    impl AuthSettingsProvider for ScriptedSettings {
        async fn settings(&self) -> Result<AuthSettings, SettingsError> {
            Ok(AuthSettings {
                auth_session_ttl_seconds: self.0.load(Ordering::SeqCst),
                auth_secure_cookie: Some(true),
                ..AuthSettings::default()
            })
        }
    }

    struct DenyingValidator;

    #[async_trait::async_trait]
    impl ApiKeyValidator for DenyingValidator {
        async fn validate(&self, _: &str) -> Result<ApiKeyValidation, StateValidationError> {
            Ok(ApiKeyValidation {
                valid: false,
                active: false,
                key_id: None,
            })
        }
    }

    fn config() -> AuthConfig {
        AuthConfig::new(vec![b'x'; 32], PasswordConfig::Plaintext("pw".to_owned())).expect("config")
    }

    #[actix_rt::test]
    async fn a_settings_refresh_reconfigures_the_session_codec() {
        let scripted = Arc::new(ScriptedSettings(AtomicU64::new(3_600)));
        let service = AuthService::with_settings_provider(
            config(),
            Arc::new(SystemClock),
            Arc::new(DenyingValidator),
            scripted.clone(),
        )
        .expect("service");

        // The boot TTL is 86400; the settings say 3600 and secure.
        let stored = service.auth_settings().await.expect("settings");
        assert_eq!(stored.auth_session_ttl_seconds, 3_600);

        let cookie = service
            .session()
            .session_cookie(service.session().create_token(1_000).expect("mints"));
        assert_eq!(
            cookie.max_age().map(|age| age.whole_seconds()),
            Some(3_600),
            "the mint used the boot constant, not the settings TTL"
        );
        assert_eq!(cookie.secure(), Some(true));

        // A changed settings value reaches the next mint once the cache goes
        // stale: the 250ms TTL is what is under test here.
        scripted.0.store(7_200, Ordering::SeqCst);
        std::thread::sleep(std::time::Duration::from_millis(260));
        service.auth_settings().await.expect("settings");
        let cookie = service
            .session()
            .session_cookie(service.session().create_token(1_000).expect("mints"));
        assert_eq!(
            cookie.max_age().map(|age| age.whole_seconds()),
            Some(7_200),
            "the changed settings TTL did not reach the next mint"
        );
    }

    #[test]
    fn a_persisted_zero_inherits_the_fallback() {
        assert_eq!(inherit(0_u64, 5), 5);
        assert_eq!(inherit(7_u64, 5), 7);
        assert_eq!(inherit(0_u32, 5), 5);
    }
}
