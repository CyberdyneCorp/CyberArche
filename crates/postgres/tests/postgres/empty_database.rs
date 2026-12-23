//! Databases of their own for tests. Other crates' tests include this file too.

use sqlx::{AssertSqlSafe, Connection, PgConnection};
use uuid::Uuid;

/// The server to test against. Without one these tests are skipped, except in
/// CI, where that would hide a missing service.
fn server() -> Option<String> {
    let server = std::env::var("TEST_DATABASE_URL").ok();
    if server.is_none() {
        assert!(
            std::env::var_os("CI").is_none(),
            "TEST_DATABASE_URL is not set"
        );
        eprintln!("skipped: TEST_DATABASE_URL is not set");
    }
    server
}

/// Runs one statement on the server, outside of any pool.
pub async fn run_sql(url: &str, sql: String) {
    let mut connection = PgConnection::connect(url).await.unwrap();
    let run = sqlx::raw_sql(AssertSqlSafe(sql))
        .execute(&mut connection)
        .await;
    run.unwrap();
    connection.close().await.unwrap();
}

/// An empty database of its own for one test, dropped with this value.
pub struct EmptyDatabase {
    server: String,
    name: String,
    pub url: String,
}

impl EmptyDatabase {
    pub async fn create() -> Option<Self> {
        let server = server()?;
        let name = format!("cyberarche_test_{}", Uuid::new_v4().simple());
        run_sql(&server, format!("CREATE DATABASE {name}")).await;
        let (base, _) = server.rsplit_once('/').unwrap();
        let url = format!("{base}/{name}");
        Some(Self { server, name, url })
    }
}

impl Drop for EmptyDatabase {
    fn drop(&mut self) {
        let sql = format!("DROP DATABASE IF EXISTS {} WITH (FORCE)", self.name);
        let server = self.server.clone();
        // The runtime of the test cannot block here, so another one does.
        let drop = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread();
            let runtime = { runtime }.enable_all().build().unwrap();
            runtime.block_on(run_sql(&server, sql));
        });
        if drop.join().is_err() {
            eprintln!("could not drop the test database {}", self.name);
        }
    }
}
