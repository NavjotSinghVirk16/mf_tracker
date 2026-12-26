use mf_tracker::{
    admin_ops::services::sql_runner::execute_sql_on_conn,
    auth::{
        init_auth_db,
        users::repository::{
            admin_users::{admin_reset_user_password_and_rekey, set_user_role},
            credentials::{change_user_password_and_rekey, register_user_with_details, verify_login_and_derive_key},
        },
    },
    portfolio::vault::provider::{init_user_portfolio_db, user_portfolio_db_path},
};
use std::fs;

#[test]
fn test_sqlcipher_vault_rekey_preserves_data_across_user_and_admin_resets() {
    let dir = std::env::temp_dir().join("mf_test_vault_rekey");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    let auth = init_auth_db(dir.join("auth.db"), "root", "AdminRootPass1!").unwrap();
    let (r1, k1) = register_user_with_details(&auth, "alice", "Alice", "a@b.com", "InitialPass123!").unwrap();
    assert_eq!(r1, "admin");
    let (r2, _) = register_user_with_details(&auth, "bob", "Bob", "b@b.com", "BobPass123!").unwrap();
    assert_eq!(r2, "user");

    let db_path = user_portfolio_db_path(&dir, "alice");
    let port = init_user_portfolio_db(&db_path, &k1).unwrap();
    port.execute("INSERT INTO folios (folio_no, amc_name) VALUES ('998877', 'PPFAS')", []).unwrap();

    change_user_password_and_rekey(&auth, &port, "alice", "InitialPass123!", "ChangedPass456!").unwrap();
    drop(port);

    let (_, _, k2) = verify_login_and_derive_key(&auth, "alice", "ChangedPass456!").unwrap();
    let port_reopened = init_user_portfolio_db(&db_path, &k2).unwrap();
    let folio: String = port_reopened.query_row("SELECT folio_no FROM folios", [], |r| r.get(0)).unwrap();
    assert_eq!(folio, "998877");
    drop(port_reopened);

    assert!(admin_reset_user_password_and_rekey(&auth, &db_path, "alice", "AdminOverride789!").unwrap());
    let (_, _, k3) = verify_login_and_derive_key(&auth, "alice", "AdminOverride789!").unwrap();
    let port_final = init_user_portfolio_db(&db_path, &k3).unwrap();
    let folio2: String = port_final.query_row("SELECT folio_no FROM folios", [], |r| r.get(0)).unwrap();
    assert_eq!(folio2, "998877");

    assert!(set_user_role(&auth, "alice", "user").is_err(), "Last admin cannot be demoted");
    let sql_res = execute_sql_on_conn(&port_final, "portfolio", "SELECT folio_no FROM folios").unwrap();
    assert_eq!(sql_res.rows_affected, 1);

    let _ = fs::remove_dir_all(&dir);
}
