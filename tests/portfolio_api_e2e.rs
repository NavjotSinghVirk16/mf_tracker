use axum::{body::Body, http::{Request, StatusCode, header}};
use http_body_util::BodyExt;
use mf_tracker::{auth, build_api_router, nav_sync, portfolio::SqlCipherVaultProvider, state::AppState};
use serde_json::{Value, json};
use std::{fs, path::PathBuf, sync::Arc};
use tower::ServiceExt;

struct E2eEnv { dir: PathBuf, app: axum::Router }
impl E2eEnv {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("mf_e2e_{name}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let nav_p = dir.join("amfi_nav.db");
        let mut nav = nav_sync::init_db(&nav_p).unwrap();
        nav_sync::upsert_nav_batch(
            &mut nav,
            &[(122639, "INF879O01027".into(), String::new(), "Parag Parikh Flexi Cap".into(), "Direct".into(), "Growth".into(), "PPFAS".into(), "Equity".into(), "Open".into(), "{}".into())],
            &[
                (122639, "2024-01-10".into(), 50.0, None, None),
                (122639, "2026-12-24".into(), 95.0, None, None),
                (122639, "2026-12-25".into(), 96.0, None, None),
            ],
        ).unwrap();
        let auth_db = auth::init_auth_db(dir.join("auth.db"), "admin", "RootSecret123!").unwrap();
        let st = AppState::new(dir.clone(), nav_p.clone(), nav, auth_db)
            .with_vault_provider(Arc::new(SqlCipherVaultProvider { data_dir: dir.clone() }))
            .with_nav_provider(Arc::new(nav_sync::SqliteNavProvider { nav_db_path: nav_p }));
        Self { dir, app: build_api_router(st) }
    }
    async fn call(&self, method: &str, uri: &str, tok: Option<&str>, body: Option<Value>) -> (StatusCode, Vec<u8>) {
        let mut b = Request::builder().method(method).uri(uri);
        if let Some(t) = tok { b = b.header(header::AUTHORIZATION, format!("Bearer {t}")); }
        let req = match body {
            Some(v) => b.header(header::CONTENT_TYPE, "application/json").body(Body::from(v.to_string())).unwrap(),
            None => b.body(Body::empty()).unwrap(),
        };
        let res = self.app.clone().oneshot(req).await.unwrap();
        (res.status(), res.into_body().collect().await.unwrap().to_bytes().to_vec())
    }
}
impl Drop for E2eEnv { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.dir); } }
#[tokio::test]
async fn test_full_portfolio_crud_analytics_tax_chart_and_xlsx_pipeline() {
    let env = E2eEnv::new("full_pipeline");
    let (st, reg_b) = env.call("POST", "/api/auth/register", None,
        Some(json!({"user_id":"navjot","display_name":"Navjot","email":"n@t.com","password":"StrongPass123!"}))).await;
    assert_eq!(st, StatusCode::CREATED);
    let tok = serde_json::from_slice::<Value>(&reg_b).unwrap()["token"].as_str().unwrap().to_string();

    let (st_add, add_b) = env.call("POST", "/api/transactions", Some(&tok), Some(json!({
        "folio_no":"112233","amc_name":"PPFAS","isin":"INF879O01027","fund_name":"Parag Parikh Flexi Cap",
        "category":"Equity","tx_date":"2024-01-10","tx_type":"Purchase","units":100.0,"nav":50.0,"gross_amount":5000.0,"stamp_duty":0.25
    }))).await;
    assert_eq!(st_add, StatusCode::OK);
    let tx_id = serde_json::from_slice::<Value>(&add_b).unwrap()["id"].as_i64().unwrap();

    let (_, dash_b) = env.call("GET", "/api/dashboard", Some(&tok), None).await;
    let dash: Value = serde_json::from_slice(&dash_b).unwrap();
    assert_eq!(dash["overall_current_value"].as_f64().unwrap(), 9600.0);
    assert_eq!(dash["overall_todays_gain"].as_f64().unwrap(), 100.0);
    assert_eq!(dash["funds"][0]["latest_nav_date"].as_str().unwrap(), "2026-12-25T23:59:00+05:30");

    let (_, cg_b) = env.call("GET", "/api/capital-gains", Some(&tok), None).await;
    let cg: Value = serde_json::from_slice(&cg_b).unwrap();
    assert_eq!(cg["tax_harvesting"]["candidates"].as_array().unwrap().len(), 1);

    let (st_hist, hist_b) = env.call("GET", "/api/portfolio-history?interval=monthly", Some(&tok), None).await;
    assert_eq!(st_hist, StatusCode::OK);
    assert!(!serde_json::from_slice::<Value>(&hist_b).unwrap()["series"].as_array().unwrap().is_empty());

    let (st_xlsx, xlsx_b) = env.call("GET", "/api/export/xlsx", Some(&tok), None).await;
    assert_eq!(st_xlsx, StatusCode::OK);
    assert!(xlsx_b.starts_with(b"PK"));

    assert_eq!(env.call("DELETE", &format!("/api/transactions/{tx_id}"), Some(&tok), None).await.0, StatusCode::OK);
}
