//! Checks that `useSSL=true` encrypts the MySQL connection.
//! Needs `RUSTCFML_MYSQL_TEST_URL` (no query string) for a server with TLS; skipped otherwise.

#![cfg(feature = "mysql_db")]

use cfml_common::dynamic::{CfmlValue, ValueMap};

#[test]
fn use_ssl_true_encrypts_the_connection() {
    let Ok(url) = std::env::var("RUSTCFML_MYSQL_TEST_URL") else {
        eprintln!("skipping: RUSTCFML_MYSQL_TEST_URL not set");
        return;
    };
    let mut options = ValueMap::default();
    options.insert(
        "datasource".to_string(),
        CfmlValue::string(format!("{url}?useSSL=true")),
    );
    let result = cfml_stdlib::fn_query_execute(vec![
        CfmlValue::string("SHOW SESSION STATUS LIKE 'Ssl_cipher'".to_string()),
        CfmlValue::Null,
        CfmlValue::strukt(options),
    ])
    .expect("query over TLS");
    let shown = format!("{result:?}");
    assert!(
        shown.contains("TLS_") || shown.contains("ECDHE"),
        "no TLS cipher in use: {shown}"
    );
}
