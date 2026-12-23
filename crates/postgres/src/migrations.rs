use crate::Database;
use anyhow::Context;
use cyberarche_application::AppResult;
use include_dir::{Dir, File, include_dir};
use sqlx::{Connection, PgConnection};

static MIGRATIONS: Dir<'_> = include_dir!("$CARGO_MANIFEST_DIR/../../db/migrations");
/// Replicas that start together must not migrate at the same time.
const LOCK: i64 = 0x6379_6265_7261;

const CREATE_TABLE: &str = "
    CREATE TABLE IF NOT EXISTS schema_migrations (
        name       TEXT PRIMARY KEY,
        applied_at TIMESTAMPTZ NOT NULL DEFAULT now()
    )";

/// Applies the pending migrations in order of their names, which it returns.
pub async fn migrate(url: &str) -> AppResult<Vec<String>> {
    // A connection of its own: closing it releases the lock in every case.
    let connection = PgConnection::connect(url).await;
    let mut connection = connection.context("cannot connect to PostgreSQL")?;
    let applied = apply_pending(&mut connection).await;
    // The result matters more than a failure to say goodbye.
    let _ = connection.close().await;
    Ok(applied?)
}

async fn apply_pending(connection: &mut PgConnection) -> anyhow::Result<Vec<String>> {
    let lock = sqlx::query("SELECT pg_advisory_lock($1)").bind(LOCK);
    lock.execute(&mut *connection).await?;
    sqlx::raw_sql(CREATE_TABLE)
        .execute(&mut *connection)
        .await?;
    let done = sqlx::query_scalar("SELECT name FROM schema_migrations");
    let done: Vec<String> = done.fetch_all(&mut *connection).await?;

    let mut applied = Vec::new();
    for (name, sql) in migrations()? {
        if done.iter().any(|known| known == name) {
            continue;
        }
        tracing::info!(migration = name, "applying migration");
        let run = sqlx::raw_sql(sql).execute(&mut *connection).await;
        run.with_context(|| format!("migration {name} failed"))?;
        let record = sqlx::query("INSERT INTO schema_migrations (name) VALUES ($1)").bind(name);
        record.execute(&mut *connection).await?;
        applied.push(name.to_owned());
    }
    Ok(applied)
}

fn migrations() -> anyhow::Result<Vec<(&'static str, &'static str)>> {
    let files = MIGRATIONS.files().filter(|file| is_sql(file));
    let mut migrations = files
        .map(|file| {
            let name = file.path().to_str().context("migration name")?;
            Ok((name, file.contents_utf8().context("migration text")?))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    migrations.sort_unstable();
    Ok(migrations)
}

fn is_sql(file: &File<'_>) -> bool {
    file.path()
        .extension()
        .is_some_and(|extension| extension == "sql")
}

impl Database {
    /// The names of the migrations this database has.
    pub async fn applied_migrations(&self) -> AppResult<Vec<String>> {
        let names = sqlx::query_scalar("SELECT name FROM schema_migrations ORDER BY name");
        Ok(names
            .fetch_all(self.pool())
            .await
            .map_err(anyhow::Error::from)?)
    }
}
