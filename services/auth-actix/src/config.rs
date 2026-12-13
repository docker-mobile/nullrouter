use std::{env, net::IpAddr, time::Duration};

use rand::random;
use reqwest::Url;
use thiserror::Error;

const MIN_SESSION_SECRET_BYTES: usize = 32;
/// Fallback public origin, used to build the OIDC `redirect_uri` and the SAML ACS
/// URL when the request carries no usable host. Matches the dashboard's port.
const DEFAULT_PUBLIC_ORIGIN: &str = "http://localhost:20128";

#[derive(Clone)]
#[allow(missing_debug_implementations)]
pub enum PasswordConfig {
    BcryptHash(String),
    Plaintext(String),
}

#[derive(Debug, Clone)]
pub struct LockoutConfig {
    pub threshold: u32,
    pub window: Duration,
    pub lock_duration: Duration,
    pub capacity: usize,
}

impl Default for LockoutConfig {
    fn default() -> Self {
        Self {
            threshold: 5,
            window: Duration::from_secs(15 * 60),
            lock_duration: Duration::from_secs(15 * 60),
            capacity: 4_096,
        }
    }
}

#[derive(Clone)]
#[allow(missing_debug_implementations)]
pub struct AuthConfig {
    session_secret: Vec<u8>,
    password: PasswordConfig,
    session_ttl: Duration,
    secure_cookie: bool,
    lockout: LockoutConfig,
    state_validation_url: Url,
    state_auth_settings_url: Url,
    state_users_verify_url: Url,
    state_timeout: Duration,
    /// Timeout for calls out to an identity provider. Longer than the loopback
    /// state timeout, since discovery and the token exchange cross the internet.
    oidc_timeout: Duration,
    /// Explicit public origin, when the deployment knows it. Overrides whatever
    /// the request's `Host`/`X-Forwarded-*` headers claim, which matters because
    /// the OIDC `redirect_uri` must match what the provider has registered.
    public_origin: Option<String>,
}

/// The password a local development run gets when the operator sets nothing.
///
/// Named rather than inlined because two places have to agree on it: the value handed to a dev
/// instance, and the production guard that refuses to start when this is what is in force.
const DEFAULT_DEV_PASSWORD: &str = "123456";
#[derive(Debug, Error)]
pub enum AuthConfigError {
    #[error("session secret must contain at least 32 bytes")]
    SessionSecretTooShort,
    #[error("session TTL must be greater than zero")]
    InvalidSessionTtl,
    #[error("lockout configuration must have positive limits and durations")]
    InvalidLockout,
    #[error("state validation URL is invalid")]
    InvalidStateValidationUrl,
    #[error("state validation URL must use loopback HTTP")]
    NonLoopbackStateValidationUrl,
    #[error("invalid environment value for {0}")]
    InvalidEnvironment(&'static str),
    #[error(
        "NULLROUTER_ENV=production requires an explicit dashboard password: set \
         NULLROUTER_AUTH_PASSWORD_HASH to a bcrypt hash, or INITIAL_PASSWORD to a value that is \
         not the built-in default"
    )]
    DefaultPasswordInProduction,
    #[error(
        "NULLROUTER_ENV=production requires a persistent session secret: set \
         NULLROUTER_AUTH_SESSION_SECRET, or every restart signs all operators out"
    )]
    EphemeralSecretInProduction,
    #[error("state HTTP client could not be created")]
    StateClient,
}

impl AuthConfig {
    pub fn new(session_secret: Vec<u8>, password: PasswordConfig) -> Result<Self, AuthConfigError> {
        Self::with_state_env(session_secret, password, |_| None)
    }

    fn with_state_env(
        session_secret: Vec<u8>,
        password: PasswordConfig,
        get: impl Fn(&str) -> Option<String>,
    ) -> Result<Self, AuthConfigError> {
        let addr = state_addr(&get);
        let endpoint = |name, path| {
            parse_state_url(
                &get(name).unwrap_or_else(|| format!("http://{addr}/internal/v1/{path}")),
            )
        };
        let state_validation_url = endpoint("NULLROUTER_STATE_VALIDATE_URL", "keys/validate")?;
        let state_auth_settings_url =
            endpoint("NULLROUTER_STATE_AUTH_SETTINGS_URL", "auth-settings")?;
        let state_users_verify_url = endpoint("NULLROUTER_STATE_USERS_VERIFY_URL", "users/verify")?;
        let config = Self {
            session_secret,
            password,
            session_ttl: Duration::from_secs(24 * 60 * 60),
            secure_cookie: false,
            lockout: LockoutConfig::default(),
            state_validation_url,
            state_auth_settings_url,
            state_users_verify_url,
            state_timeout: Duration::from_secs(2),
            oidc_timeout: Duration::from_secs(10),
            public_origin: None,
        };
        config.validate()?;
        Ok(config)
    }

    pub fn from_env() -> Result<Self, AuthConfigError> {
        // `NULLROUTER_ENV=production` is an explicit assertion by the operator that this instance is
        // not a laptop. It does not change any default silently: it refuses to start on the two
        // settings that are safe locally and indefensible in production, and it flips the cookie
        // default to secure. Local development keeps working untouched.
        let production = env::var("NULLROUTER_ENV")
            .is_ok_and(|value| value.trim().eq_ignore_ascii_case("production"));

        let session_secret = match env::var("NULLROUTER_AUTH_SESSION_SECRET") {
            Ok(secret) => secret.into_bytes(),
            Err(env::VarError::NotPresent) if production => {
                return Err(AuthConfigError::EphemeralSecretInProduction);
            }
            Err(env::VarError::NotPresent) => random::<[u8; 32]>().to_vec(),
            Err(env::VarError::NotUnicode(_)) => {
                return Err(AuthConfigError::InvalidEnvironment(
                    "NULLROUTER_AUTH_SESSION_SECRET",
                ));
            }
        };
        let password = match env::var("NULLROUTER_AUTH_PASSWORD_HASH") {
            Ok(hash) if !hash.trim().is_empty() => PasswordConfig::BcryptHash(hash),
            Ok(_) | Err(env::VarError::NotPresent) => {
                let configured = env::var("INITIAL_PASSWORD").ok();
                let password = configured
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .unwrap_or(DEFAULT_DEV_PASSWORD);
                // Compared against the default rather than merely checking that the variable is
                // set: `INITIAL_PASSWORD=123456` is the same exposure as not setting it at all, and
                // an operator who has pasted the documented example into their deployment has not
                // chosen a password.
                if production && password == DEFAULT_DEV_PASSWORD {
                    return Err(AuthConfigError::DefaultPasswordInProduction);
                }
                PasswordConfig::Plaintext(password.to_owned())
            }
            Err(env::VarError::NotUnicode(_)) => {
                return Err(AuthConfigError::InvalidEnvironment(
                    "NULLROUTER_AUTH_PASSWORD_HASH",
                ));
            }
        };
        let mut config =
            Self::with_state_env(session_secret, password, |name| env::var(name).ok())?;
        // Defaults to on in production, so a session cookie is never sent over plaintext HTTP
        // unless an operator explicitly asks for that. Still overridable either way: a deployment
        // terminating TLS at a proxy that speaks HTTP to this service internally needs `false`.
        config.secure_cookie = env_bool("AUTH_COOKIE_SECURE", production)?;
        config.session_ttl = Duration::from_secs(env_u64(
            "NULLROUTER_AUTH_SESSION_TTL_SECONDS",
            24 * 60 * 60,
        )?);
        config.lockout = LockoutConfig {
            threshold: env_u32("NULLROUTER_AUTH_LOCKOUT_THRESHOLD", 5)?,
            window: Duration::from_secs(env_u64(
                "NULLROUTER_AUTH_LOCKOUT_WINDOW_SECONDS",
                15 * 60,
            )?),
            lock_duration: Duration::from_secs(env_u64(
                "NULLROUTER_AUTH_LOCKOUT_DURATION_SECONDS",
                15 * 60,
            )?),
            capacity: env_usize("NULLROUTER_AUTH_LOCKOUT_CAPACITY", 4_096)?,
        };
        config.state_timeout =
            Duration::from_secs(env_u64("NULLROUTER_AUTH_STATE_TIMEOUT_SECONDS", 2)?);
        config.oidc_timeout =
            Duration::from_secs(env_u64("NULLROUTER_AUTH_OIDC_TIMEOUT_SECONDS", 10)?);
        // Upstream reads BASE_URL for the same purpose.
        config.public_origin = ["NULLROUTER_PUBLIC_ORIGIN", "BASE_URL"]
            .into_iter()
            .filter_map(|name| env::var(name).ok())
            .map(|value| value.trim().trim_end_matches('/').to_owned())
            .find(|value| !value.is_empty());
        config.validate()?;
        Ok(config)
    }

    #[must_use]
    pub const fn with_session_ttl(mut self, session_ttl: Duration) -> Self {
        self.session_ttl = session_ttl;
        self
    }

    #[must_use]
    pub const fn with_secure_cookie(mut self, secure_cookie: bool) -> Self {
        self.secure_cookie = secure_cookie;
        self
    }

    #[must_use]
    pub const fn with_lockout(mut self, lockout: LockoutConfig) -> Self {
        self.lockout = lockout;
        self
    }

    pub fn with_state_validation_url(mut self, url: &str) -> Result<Self, AuthConfigError> {
        self.state_validation_url = parse_state_url(url)?;
        Ok(self)
    }

    pub fn with_state_auth_settings_url(mut self, url: &str) -> Result<Self, AuthConfigError> {
        self.state_auth_settings_url = parse_state_url(url)?;
        Ok(self)
    }

    #[must_use]
    pub fn with_public_origin(mut self, origin: &str) -> Self {
        let origin = origin.trim().trim_end_matches('/');
        self.public_origin = (!origin.is_empty()).then(|| origin.to_owned());
        self
    }

    #[must_use]
    pub const fn with_oidc_timeout(mut self, timeout: Duration) -> Self {
        self.oidc_timeout = timeout;
        self
    }

    #[must_use]
    pub const fn with_state_timeout(mut self, timeout: Duration) -> Self {
        self.state_timeout = timeout;
        self
    }

    pub(crate) const fn validate(&self) -> Result<(), AuthConfigError> {
        if self.session_secret.len() < MIN_SESSION_SECRET_BYTES {
            return Err(AuthConfigError::SessionSecretTooShort);
        }
        if self.session_ttl.is_zero() {
            return Err(AuthConfigError::InvalidSessionTtl);
        }
        if self.lockout.threshold == 0
            || self.lockout.window.is_zero()
            || self.lockout.lock_duration.is_zero()
            || self.lockout.capacity == 0
            || self.state_timeout.is_zero()
            || self.oidc_timeout.is_zero()
        {
            return Err(AuthConfigError::InvalidLockout);
        }
        Ok(())
    }

    pub(crate) fn session_secret(&self) -> &[u8] {
        &self.session_secret
    }

    pub(crate) const fn password(&self) -> &PasswordConfig {
        &self.password
    }

    pub(crate) const fn session_ttl(&self) -> Duration {
        self.session_ttl
    }

    /// Whether the session cookie is marked `Secure`.
    ///
    /// Public so a deployment check can assert it, which is the point of the production guard: a
    /// setting that cannot be observed from outside the crate cannot be tested from outside either.
    pub const fn secure_cookie(&self) -> bool {
        self.secure_cookie
    }

    pub(crate) const fn lockout(&self) -> &LockoutConfig {
        &self.lockout
    }

    pub(crate) const fn state_validation_url(&self) -> &Url {
        &self.state_validation_url
    }

    pub(crate) const fn state_users_verify_url(&self) -> &Url {
        &self.state_users_verify_url
    }

    pub(crate) const fn state_auth_settings_url(&self) -> &Url {
        &self.state_auth_settings_url
    }

    pub(crate) const fn state_timeout(&self) -> Duration {
        self.state_timeout
    }

    pub(crate) const fn oidc_timeout(&self) -> Duration {
        self.oidc_timeout
    }

    pub(crate) fn configured_public_origin(&self) -> Option<&str> {
        self.public_origin.as_deref()
    }

    /// The origin used to build a `redirect_uri` or an ACS URL.
    ///
    /// Prefers the configured origin, then what the request reports, then a
    /// loopback default. Never returns an empty string, so a redirect is always
    /// built against something absolute.
    pub(crate) fn public_origin_or(&self, from_request: Option<&str>) -> String {
        self.configured_public_origin()
            .map(str::to_owned)
            .or_else(|| {
                from_request
                    .map(|origin| origin.trim().trim_end_matches('/').to_owned())
                    .filter(|origin| !origin.is_empty())
            })
            .unwrap_or_else(|| DEFAULT_PUBLIC_ORIGIN.to_owned())
    }

    pub(crate) const fn has_configured_password_hash(&self) -> bool {
        matches!(&self.password, PasswordConfig::BcryptHash(_))
    }
}

fn parse_state_url(value: &str) -> Result<Url, AuthConfigError> {
    let url = Url::parse(value).map_err(|_| AuthConfigError::InvalidStateValidationUrl)?;
    if url.scheme() != "http" {
        return Err(AuthConfigError::NonLoopbackStateValidationUrl);
    }
    let Some(host) = url.host_str() else {
        return Err(AuthConfigError::InvalidStateValidationUrl);
    };
    let is_loopback = host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<IpAddr>()
            .is_ok_and(|address| address.is_loopback());
    if !is_loopback {
        return Err(AuthConfigError::NonLoopbackStateValidationUrl);
    }
    Ok(url)
}

fn env_bool(name: &'static str, default: bool) -> Result<bool, AuthConfigError> {
    match env::var(name) {
        Ok(value) if value.eq_ignore_ascii_case("true") || value == "1" => Ok(true),
        Ok(value) if value.eq_ignore_ascii_case("false") || value == "0" => Ok(false),
        Ok(_) | Err(env::VarError::NotUnicode(_)) => Err(AuthConfigError::InvalidEnvironment(name)),
        Err(env::VarError::NotPresent) => Ok(default),
    }
}

fn env_u64(name: &'static str, default: u64) -> Result<u64, AuthConfigError> {
    match env::var(name) {
        Ok(value) => value
            .parse::<u64>()
            .map_err(|_| AuthConfigError::InvalidEnvironment(name)),
        Err(env::VarError::NotPresent) => Ok(default),
        Err(env::VarError::NotUnicode(_)) => Err(AuthConfigError::InvalidEnvironment(name)),
    }
}

fn state_addr(get: impl Fn(&str) -> Option<String>) -> String {
    get("NULLROUTER_STATE_ADDR")
        .filter(|addr| !addr.trim().is_empty())
        .unwrap_or_else(|| {
            let base = get("NULLROUTER_BASE_PORT")
                .and_then(|value| value.parse::<u16>().ok())
                .or_else(|| {
                    get("NULLROUTER_AUTH_PORT")
                        .and_then(|value| value.parse::<u16>().ok())
                        .and_then(|port| port.checked_sub(7))
                })
                .unwrap_or(20128);
            format!("127.0.0.1:{}", u32::from(base) + 6)
        })
}

#[cfg(test)]
mod state_endpoint_tests {
    use super::state_addr;

    #[test]
    fn state_address_follows_stack_and_prefers_explicit_override() {
        let settings = [
            ("NULLROUTER_AUTH_PORT", "40007"),
            ("NULLROUTER_BASE_PORT", "41000"),
            ("NULLROUTER_STATE_ADDR", "localhost:42000"),
        ];
        let expected = [
            "127.0.0.1:20134",
            "127.0.0.1:40006",
            "127.0.0.1:41006",
            "localhost:42000",
        ];
        for (count, expected) in expected.into_iter().enumerate() {
            let addr = state_addr(|key| {
                settings
                    .iter()
                    .take(count)
                    .find(|(k, _)| *k == key)
                    .map(|(_, v)| (*v).to_owned())
            });
            assert_eq!(addr, expected);
        }
    }

    #[test]
    fn auth_endpoint_urls_override_state_address_independently() {
        use super::{AuthConfig, PasswordConfig};
        let settings = [
            ("NULLROUTER_STATE_ADDR", "localhost:42000"),
            (
                "NULLROUTER_STATE_VALIDATE_URL",
                "http://localhost:43000/key",
            ),
            (
                "NULLROUTER_STATE_AUTH_SETTINGS_URL",
                "http://localhost:43001/settings",
            ),
            (
                "NULLROUTER_STATE_USERS_VERIFY_URL",
                "http://localhost:43002/user",
            ),
        ];
        for count in 1..=settings.len() {
            let config = AuthConfig::with_state_env(
                vec![0; 32],
                PasswordConfig::Plaintext(String::new()),
                |key| {
                    settings
                        .iter()
                        .take(count)
                        .find(|(k, _)| *k == key)
                        .map(|(_, v)| (*v).to_owned())
                },
            )
            .unwrap();
            assert_eq!(
                config.state_validation_url().as_str(),
                if count >= 2 {
                    "http://localhost:43000/key"
                } else {
                    "http://localhost:42000/internal/v1/keys/validate"
                }
            );
            assert_eq!(
                config.state_auth_settings_url().as_str(),
                if count >= 3 {
                    "http://localhost:43001/settings"
                } else {
                    "http://localhost:42000/internal/v1/auth-settings"
                }
            );
            assert_eq!(
                config.state_users_verify_url().as_str(),
                if count >= 4 {
                    "http://localhost:43002/user"
                } else {
                    "http://localhost:42000/internal/v1/users/verify"
                }
            );
        }
    }
}

fn env_u32(name: &'static str, default: u32) -> Result<u32, AuthConfigError> {
    match env::var(name) {
        Ok(value) => value
            .parse::<u32>()
            .map_err(|_| AuthConfigError::InvalidEnvironment(name)),
        Err(env::VarError::NotPresent) => Ok(default),
        Err(env::VarError::NotUnicode(_)) => Err(AuthConfigError::InvalidEnvironment(name)),
    }
}

fn env_usize(name: &'static str, default: usize) -> Result<usize, AuthConfigError> {
    match env::var(name) {
        Ok(value) => value
            .parse::<usize>()
            .map_err(|_| AuthConfigError::InvalidEnvironment(name)),
        Err(env::VarError::NotPresent) => Ok(default),
        Err(env::VarError::NotUnicode(_)) => Err(AuthConfigError::InvalidEnvironment(name)),
    }
}
