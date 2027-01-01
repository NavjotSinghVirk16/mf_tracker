pub mod config;
mod crypto;
mod guards;
mod identity_provider;
mod routes;
mod sharing;
mod users;

pub use crypto::{derive_sqlcipher_hex_key, init_auth_db, open_encrypted_db, open_service_encrypted_db};
pub use guards::{
    extractors::{AdminUser, AuthenticatedUser, ErrorResponse, OwnerWriteGuard, enforce_password_change_middleware},
    shared_viewer::PortfolioViewer,
};
pub use sharing::ShareScopes;
pub use identity_provider::SqliteIdentityProvider;
pub use routes::router;
pub use users::repository::admin_users::{admin_reset_user_password_and_rekey, set_user_role};
pub use users::repository::credentials::{change_user_password_and_rekey, register_user_with_details, verify_login_and_derive_key};
