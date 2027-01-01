use std::env;

crate::define_module_config! {
    module: "auth",
    title: "Authentication & Vault Security",
    description: "User signups, session lifetime, and password rules.",
    struct AuthModuleConfig {
        allow_registration: bool = true => { kind: "bool", categories: &["Authentication & Security"], group: "primary", tier: "regular", hot_reload: true, env: Some("AUTH_ALLOW_REGISTRATION"), label: "Allow New User Registration", description: "Allow new users to self-register accounts after the initial administrator account." },
        session_ttl_hours: u64 = 12 => { kind: "int", categories: &["Authentication & Security"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("AUTH_SESSION_TTL_HOURS"), label: "Session TTL", description: "Sliding inactivity timeout before locking an unlocked user vault.", min: 1.0, max: 720.0, unit: "hours" },
        min_password_length: usize = 8 => { kind: "int", categories: &["Authentication & Security"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("AUTH_MIN_PASSWORD_LEN"), label: "Minimum Password Length", description: "Minimum character count enforced for registration, password changes, and resets.", min: 6.0, max: 128.0, unit: "chars" },
        max_share_search_results: usize = 10 => { kind: "int", categories: &["Authentication & Security"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("AUTH_MAX_SHARE_SEARCH"), label: "Max Share Search Results", description: "Maximum user matches returned in portfolio sharing autocomplete.", min: 1.0, max: 100.0 },
        session_cookie_name: String = "mf_session".to_string() => { kind: "string", categories: &["Authentication & Security"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("AUTH_COOKIE_NAME"), label: "Session Cookie Name", description: "Name of the HttpOnly SameSite=Strict session cookie." },
        default_hitl_reversal_level: String = "always".to_string() => { kind: "select", categories: &["Authentication & Security", "Portfolio & FIFO"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("AUTH_DEFAULT_HITL_LEVEL"), label: "Default Reversal HITL Level", description: "Default review sensitivity for reversals.", options: &["always", "high", "medium", "low"] },
        max_user_id_length: usize = 64 => { kind: "int", categories: &["Authentication & Security"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Max User ID Length", description: "Maximum allowed characters in normalized user IDs.", min: 8.0, max: 256.0, unit: "chars" },
        max_display_name_length: usize = 100 => { kind: "int", categories: &["Authentication & Security"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Max Display Name Length", description: "Maximum allowed characters in user display names.", min: 10.0, max: 256.0, unit: "chars" },
        max_email_length: usize = 120 => { kind: "int", categories: &["Authentication & Security"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Max Email Length", description: "Maximum allowed characters in user email addresses.", min: 20.0, max: 320.0, unit: "chars" },
        allowed_user_id_symbols: String = "@._-".to_string() => { kind: "string", categories: &["Authentication & Security"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Allowed User ID Symbols", description: "Non-alphanumeric punctuation characters permitted inside user IDs." },
    }
}

impl AuthModuleConfig {
    pub fn load() -> Self {
        let mut cfg: Self = crate::config_loader::load_module_config("auth");
        if let Ok(v) = env::var("AUTH_ALLOW_REGISTRATION") {
            let t = v.trim();
            if !t.is_empty() { cfg.allow_registration = t.eq_ignore_ascii_case("true"); }
        }
        if let Some(v) = env::var("AUTH_SESSION_TTL_HOURS").ok().and_then(|s| s.parse().ok()) { cfg.session_ttl_hours = v; }
        if let Some(v) = env::var("AUTH_MIN_PASSWORD_LEN").ok().and_then(|s| s.parse().ok()) { cfg.min_password_length = v; }
        if let Some(v) = env::var("AUTH_MAX_SHARE_SEARCH").ok().and_then(|s| s.parse().ok()) { cfg.max_share_search_results = v; }
        if let Some(v) = env::var("AUTH_COOKIE_NAME").ok().filter(|s| !s.trim().is_empty()) { cfg.session_cookie_name = v; }
        cfg
    }
}
