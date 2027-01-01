use axum::{body::Body, http::{Request, StatusCode, header}};
use http_body_util::BodyExt;
use mf_tracker::{auth as auth_repo, build_api_router, nav_sync as nav_repo, state::AppState};
use serde_json::{Value, json};
use std::{fs, path::PathBuf};
use tower::ServiceExt;

struct TestEnv { dir: PathBuf, app: axum::Router }
impl TestEnv {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("mf_api_test_{name}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let nav_p = dir.join("amfi_nav.db");
        let auth_p = dir.join("auth.db");
        let nav = nav_repo::init_db(&nav_p).unwrap();
        let auth = auth_repo::init_auth_db(&auth_p, "admin", "RootSecret123!").unwrap();
        let vault = std::sync::Arc::new(mf_tracker::portfolio::SqlCipherVaultProvider { data_dir: dir.clone() });
        let nav_prov = std::sync::Arc::new(nav_repo::SqliteNavProvider { nav_db_path: nav_p.clone() });
        let st = AppState::new(dir.clone(), nav_p, nav, auth).with_vault_provider(vault).with_nav_provider(nav_prov);
        Self { dir, app: build_api_router(st) }
    }
    async fn req(&self, method: &str, uri: &str, token: Option<&str>, owner: Option<&str>, body: Option<Value>) -> (StatusCode, Value) {
        let mut b = Request::builder().method(method).uri(uri);
        if let Some(t) = token { b = b.header(header::AUTHORIZATION, format!("Bearer {t}")); }
        if let Some(o) = owner { b = b.header("x-portfolio-owner", o); }
        let mut req = if let Some(v) = body {
            b.header(header::CONTENT_TYPE, "application/json").body(Body::from(v.to_string())).unwrap()
        } else { b.body(Body::empty()).unwrap() };
        req.extensions_mut().insert(axum::extract::ConnectInfo(std::net::SocketAddr::from(([127, 0, 0, 1], 12345))));
        let res = self.app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let json = serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({}));
        (status, json)
    }
}
impl Drop for TestEnv { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.dir); } }
#[tokio::test]
async fn test_view_request_credential_approval_and_granular_scopes() {
    let env = TestEnv::new("scopes_and_approval");

    // 1. Register Owner (Alice) & Viewer (Bob)
    let (s1, alice) = env.req("POST", "/api/auth/register", None, None,
        Some(json!({"user_id":"alice","display_name":"Alice","email":"a@t.com","password":"VaultOwner99!"}))).await;
    assert_eq!(s1, StatusCode::CREATED);
    let alice_tok = alice["token"].as_str().unwrap();

    let (s2, bob) = env.req("POST", "/api/auth/register", None, None,
        Some(json!({"user_id":"bob","display_name":"Bob","email":"b@t.com","password":"ViewerKey88!"}))).await;
    assert_eq!(s2, StatusCode::CREATED);
    let bob_tok = bob["token"].as_str().unwrap();

    // 2. Unauthorized X-Portfolio-Owner header must return 403 Forbidden
    let (s_unauth, _) = env.req("GET", "/api/dashboard", Some(bob_tok), Some("alice"), None).await;
    assert_eq!(s_unauth, StatusCode::FORBIDDEN);

    // 3. Bob submits view request with chart=true, tax=false, transactions=true, export=false
    let scopes = json!({"can_chart":true,"can_tax":false,"can_transactions":true,"can_export":false});
    let (s_req, _) = env.req("POST", "/api/auth/share-requests", Some(bob_tok), None,
        Some(json!({"owner_user_id":"alice","scopes":scopes}))).await;
    assert_eq!(s_req, StatusCode::OK);

    // 4. Wrong username or wrong password on approval must fail with 401 Unauthorized
    let (s_bad_u, _) = env.req("POST", "/api/auth/share-requests/bob/approve", Some(alice_tok), None,
        Some(json!({"username":"wronguser","password":"VaultOwner99!","scopes":scopes}))).await;
    assert_eq!(s_bad_u, StatusCode::UNAUTHORIZED);

    let (s_bad_p, _) = env.req("POST", "/api/auth/share-requests/bob/approve", Some(alice_tok), None,
        Some(json!({"username":"alice","password":"WrongPassword!","scopes":scopes}))).await;
    assert_eq!(s_bad_p, StatusCode::UNAUTHORIZED);

    // 5. Valid credentials approve the request
    let (s_ok, _) = env.req("POST", "/api/auth/share-requests/bob/approve", Some(alice_tok), None,
        Some(json!({"username":"alice","password":"VaultOwner99!","scopes":scopes}))).await;
    assert_eq!(s_ok, StatusCode::OK);

    // 6. Verify allowed vs blocked scopes on Alice's vault
    assert_eq!(env.req("GET", "/api/dashboard", Some(bob_tok), Some("alice"), None).await.0, StatusCode::OK);
    assert_eq!(env.req("GET", "/api/transactions", Some(bob_tok), Some("alice"), None).await.0, StatusCode::OK);
    assert_eq!(env.req("GET", "/api/capital-gains", Some(bob_tok), Some("alice"), None).await.0, StatusCode::FORBIDDEN);
    assert_eq!(env.req("GET", "/api/export/xlsx", Some(bob_tok), Some("alice"), None).await.0, StatusCode::FORBIDDEN);
}
#[tokio::test]
async fn test_write_isolation_and_immediate_revocation_eviction() {
    let env = TestEnv::new("isolation_and_revoke");

    let (_, alice) = env.req("POST", "/api/auth/register", None, None,
        Some(json!({"user_id":"alice","password":"VaultOwner99!"}))).await;
    let alice_tok = alice["token"].as_str().unwrap();

    let (_, bob) = env.req("POST", "/api/auth/register", None, None,
        Some(json!({"user_id":"bob","password":"ViewerKey88!"}))).await;
    let bob_tok = bob["token"].as_str().unwrap();

    // Alice grants Bob full read-only access
    assert_eq!(env.req("POST", "/api/auth/shares", Some(alice_tok), None,
        Some(json!({"viewer_user_id":"bob"}))).await.0, StatusCode::OK);

    // Bob views Alice's dashboard (populates session shared_dbs cache)
    assert_eq!(env.req("GET", "/api/dashboard", Some(bob_tok), Some("alice"), None).await.0, StatusCode::OK);

    // When X-Portfolio-Owner is set, both POST /api/transactions and POST /api/cas/upload
    // must be rejected with 403 Forbidden so viewers never corrupt their own or owner's vault.
    let tx_body = json!({
        "folio_no":"555/01","amc_name":"PPFAS","isin":"INF879O01027","fund_name":"Parag Parikh Flexi Cap",
        "category":"Equity","tx_date":"2026-02-01","tx_type":"Purchase","units":10.0,"nav":100.0,"gross_amount":1000.0
    });
    assert_eq!(env.req("POST", "/api/transactions", Some(bob_tok), Some("alice"), Some(tx_body)).await.0, StatusCode::FORBIDDEN);
    assert_eq!(env.req("POST", "/api/cas/upload", Some(bob_tok), Some("alice"), None).await.0, StatusCode::FORBIDDEN);

    let (_, alice_txs) = env.req("GET", "/api/transactions?days=0", Some(alice_tok), None, None).await;
    let (_, bob_txs) = env.req("GET", "/api/transactions?days=0", Some(bob_tok), None, None).await;
    assert_eq!(alice_txs.as_array().unwrap().len(), 0, "Alice's vault must remain untouched");
    assert_eq!(bob_txs.as_array().unwrap().len(), 0, "Bob's vault must also remain untouched");

    // Alice revokes Bob's share -> cached connection evicted immediately -> next read returns 403
    assert_eq!(env.req("DELETE", "/api/auth/shares/bob", Some(alice_tok), None, None).await.0, StatusCode::OK);
    assert_eq!(env.req("GET", "/api/dashboard", Some(bob_tok), Some("alice"), None).await.0, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn test_self_account_deletion_password_check_last_admin_guard_and_vault_cleanup() {
    let env = TestEnv::new("self_delete_account");

    // 1. Register first user (auto-promoted to sole admin) & second standard user
    let (_, alice) = env.req("POST", "/api/auth/register", None, None,
        Some(json!({"user_id":"alice","password":"VaultOwner99!"}))).await;
    let alice_tok = alice["token"].as_str().unwrap();

    let (_, bob) = env.req("POST", "/api/auth/register", None, None,
        Some(json!({"user_id":"bob","password":"ViewerKey88!"}))).await;
    let bob_tok = bob["token"].as_str().unwrap();
    let bob_vault = env.dir.join("users").join("portfolio_bob.db");
    assert!(bob_vault.exists(), "Bob's encrypted vault file must exist");

    // 2. Last remaining admin cannot self-delete
    assert_eq!(env.req("DELETE", "/api/auth/account", Some(alice_tok), None,
        Some(json!({"password":"VaultOwner99!"}))).await.0, StatusCode::BAD_REQUEST);

    // 3. Wrong password on self-deletion must fail and leave vault intact
    assert_eq!(env.req("DELETE", "/api/auth/account", Some(bob_tok), None,
        Some(json!({"password":"WrongPassword!"}))).await.0, StatusCode::BAD_REQUEST);
    assert!(bob_vault.exists());

    // 4. Correct password over HTTPS Forwarded header clears cookie with Secure flag and deletes vault
    let mut del_req = Request::builder()
        .method("DELETE")
        .uri("/api/auth/account")
        .header(header::AUTHORIZATION, format!("Bearer {bob_tok}"))
        .header("forwarded", "for=10.0.0.1;proto=https")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({"password":"ViewerKey88!"}).to_string()))
        .unwrap();

    del_req.extensions_mut().insert(axum::extract::ConnectInfo(std::net::SocketAddr::from(([127, 0, 0, 1], 12345))));
    let del_res = env.app.clone().oneshot(del_req).await.unwrap();
    assert_eq!(del_res.status(), StatusCode::OK);
    let set_cookie = del_res.headers().get(header::SET_COOKIE).unwrap().to_str().unwrap();
    assert!(set_cookie.contains("Max-Age=0") && set_cookie.contains("; Secure"));
    assert!(!bob_vault.exists(), "Bob's encrypted vault file must be permanently deleted");
    assert_eq!(env.req("GET", "/api/auth/me", Some(bob_tok), None, None).await.0, StatusCode::UNAUTHORIZED);
}
