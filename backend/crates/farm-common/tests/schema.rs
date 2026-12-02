//! Migration runner tests against a live ScyllaDB. Ignored by a plain `cargo test`; run with
//! `make it`. Each test works in its own new keyspace and drops it when it passes.

use farm_common::{
    Config, SchemaConfig, Uses,
    schema::{self, MIGRATIONS, Migration, State},
};
use scylla::client::{session::Session, session_builder::SessionBuilder};

const fn m(version: u32, cql: &'static str) -> Migration {
    Migration {
        version,
        name: "test",
        cql,
    }
}

/// A session and a fresh keyspace (created with the local replication default).
async fn fresh() -> (Session, String) {
    let cfg = Config::from_env(Uses::default()).expect("config");
    let mut builder = SessionBuilder::new().known_nodes(&cfg.scylla_nodes);
    if let Some(auth) = &cfg.scylla_auth {
        builder = builder.user(&auth.username, auth.password.expose());
    }
    let session = builder.build().await.expect("connect");
    let keyspace = format!("it_{}", uuid::Uuid::new_v4().simple());
    let created = schema::create_keyspace(
        &session,
        &keyspace,
        &SchemaConfig::from_env().expect("schema config"),
    )
    .await
    .expect("create keyspace");
    assert!(created);
    (session, keyspace)
}

async fn drop_keyspace(session: &Session, keyspace: &str) {
    session
        .query_unpaged(format!("DROP KEYSPACE IF EXISTS {keyspace}"), ())
        .await
        .expect("drop keyspace");
}

async fn tables(session: &Session, keyspace: &str) -> Vec<String> {
    let rows = session
        .query_unpaged(
            "SELECT table_name FROM system_schema.tables WHERE keyspace_name = ?",
            (keyspace,),
        )
        .await
        .expect("tables")
        .into_rows_result()
        .expect("rows");
    let mut names: Vec<String> = rows
        .rows::<(String,)>()
        .expect("typed")
        .map(|r| r.expect("row").0)
        .collect();
    names.sort();
    names
}

fn states(statuses: &[schema::Status]) -> Vec<String> {
    statuses
        .iter()
        .map(|s| match s.state {
            State::Applied { .. } => "applied".to_owned(),
            State::Changed { .. } => "changed".to_owned(),
            State::Partial { done } => format!("partial {done}/{}", s.statements),
            State::Pending => "pending".to_owned(),
        })
        .collect()
}

#[tokio::test]
#[ignore = "needs ScyllaDB: run `make it`"]
async fn applies_schema_dir_once_then_is_a_no_op() {
    let (session, ks) = fresh().await;
    assert!(
        schema::check(&session, &ks, MIGRATIONS).await.is_err(),
        "an empty keyspace fails the startup check"
    );

    let applied = schema::migrate(&session, &ks, MIGRATIONS)
        .await
        .expect("migrate");
    assert_eq!(applied.len(), MIGRATIONS.len());
    let names = tables(&session, &ks).await;
    for table in [
        "field_state",
        "sensor_readings",
        "decision_log",
        "field_counters",
        "feed_by_farmer",
        "outbreaks_by_region",
        "users",
        "devices",
        "schema_migrations",
        "schema_lock",
    ] {
        assert!(
            names.iter().any(|n| n == table),
            "{table} missing: {names:?}"
        );
    }

    let again = schema::migrate(&session, &ks, MIGRATIONS)
        .await
        .expect("migrate again");
    assert!(again.is_empty(), "nothing left to apply");
    schema::check(&session, &ks, MIGRATIONS)
        .await
        .expect("startup check passes");
    let st = schema::status(&session, &ks, MIGRATIONS)
        .await
        .expect("status");
    assert!(states(&st).iter().all(|s| s == "applied"), "{st:?}");
    drop_keyspace(&session, &ks).await;
}

#[tokio::test]
#[ignore = "needs ScyllaDB: run `make it`"]
async fn resumes_a_failed_migration_at_the_failed_statement() {
    let (session, ks) = fresh().await;
    // Statement 1 is deliberately not re-runnable: running it twice would fail.
    let broken = [m(
        1,
        "CREATE TABLE a (k int PRIMARY KEY); ALTER TABLE a ADD v text; ALTER TABLE nope ADD v text;",
    )];
    let err = schema::migrate(&session, &ks, &broken)
        .await
        .expect_err("third statement fails");
    assert!(format!("{err:#}").contains("statement 3/3"), "{err:#}");
    let st = schema::status(&session, &ks, &broken)
        .await
        .expect("status");
    assert_eq!(states(&st), ["partial 2/3"]);
    assert!(schema::check(&session, &ks, &broken).await.is_err());

    let fixed = [m(
        1,
        "CREATE TABLE a (k int PRIMARY KEY); ALTER TABLE a ADD v text; ALTER TABLE a ADD w text;",
    )];
    let applied = schema::migrate(&session, &ks, &fixed)
        .await
        .expect("resumes at statement 3");
    assert_eq!(applied.len(), 1);
    session
        .query_unpaged(format!("SELECT k, v, w FROM {ks}.a"), ())
        .await
        .expect("all three statements took effect");
    drop_keyspace(&session, &ks).await;
}

#[tokio::test]
#[ignore = "needs ScyllaDB: run `make it`"]
async fn refuses_an_edited_applied_migration_before_changing_anything() {
    let (session, ks) = fresh().await;
    let v1 = m(1, "CREATE TABLE IF NOT EXISTS a (k int PRIMARY KEY);");
    schema::migrate(&session, &ks, &[v1]).await.expect("v1");

    let edited = m(
        1,
        "CREATE TABLE IF NOT EXISTS a (k int PRIMARY KEY, v text);",
    );
    let v2 = m(2, "CREATE TABLE IF NOT EXISTS b (k int PRIMARY KEY);");
    let err = schema::migrate(&session, &ks, &[edited, v2])
        .await
        .expect_err("edited");
    assert!(
        err.to_string().contains("was changed after it was applied"),
        "{err}"
    );
    assert!(
        !tables(&session, &ks).await.contains(&"b".to_owned()),
        "V002 was not applied"
    );
    let st = schema::status(&session, &ks, &[edited, v2])
        .await
        .expect("status");
    assert_eq!(states(&st), ["changed", "pending"]);
    drop_keyspace(&session, &ks).await;
}

#[tokio::test]
#[ignore = "needs ScyllaDB: run `make it`"]
async fn refuses_a_migration_numbered_before_an_applied_one() {
    let (session, ks) = fresh().await;
    let v1 = m(1, "CREATE TABLE IF NOT EXISTS a (k int PRIMARY KEY);");
    let v3 = m(3, "CREATE TABLE IF NOT EXISTS c (k int PRIMARY KEY);");
    schema::migrate(&session, &ks, &[v1, v3])
        .await
        .expect("v1 + v3");

    let v2 = m(2, "CREATE TABLE IF NOT EXISTS b (k int PRIMARY KEY);");
    let err = schema::migrate(&session, &ks, &[v1, v2, v3])
        .await
        .expect_err("out of order");
    assert!(err.to_string().contains("renumber V002"), "{err}");
    drop_keyspace(&session, &ks).await;
}

#[tokio::test]
#[ignore = "needs ScyllaDB: run `make it`"]
async fn a_held_lock_stops_a_second_runner() {
    let (session, ks) = fresh().await;
    let v1 = m(1, "CREATE TABLE IF NOT EXISTS a (k int PRIMARY KEY);");
    schema::migrate(&session, &ks, &[v1])
        .await
        .expect("creates the lock table");

    session
        .query_unpaged(
            format!(
                "INSERT INTO {ks}.schema_lock (name, owner, acquired_at) \
                 VALUES ('migrate', 'other-host:42', toTimestamp(now())) USING TTL 60"
            ),
            (),
        )
        .await
        .expect("hold the lock");
    let v2 = m(2, "CREATE TABLE IF NOT EXISTS b (k int PRIMARY KEY);");
    let err = schema::migrate(&session, &ks, &[v1, v2])
        .await
        .expect_err("locked");
    assert!(err.to_string().contains("other-host:42"), "{err}");

    session
        .query_unpaged(
            format!("DELETE FROM {ks}.schema_lock WHERE name = 'migrate'"),
            (),
        )
        .await
        .expect("release");
    let applied = schema::migrate(&session, &ks, &[v1, v2])
        .await
        .expect("runs once the lock is free");
    assert_eq!(applied.len(), 1);
    drop_keyspace(&session, &ks).await;
}

#[tokio::test]
#[ignore = "needs ScyllaDB: run `make it`"]
async fn adopts_versions_recorded_by_the_old_cqlsh_script() {
    let (session, ks) = fresh().await;
    // What scripts/migrate.sh left behind: the table, applied, and a two-column record.
    session
        .query_unpaged(format!("CREATE TABLE {ks}.a (k int PRIMARY KEY)"), ())
        .await
        .expect("table");
    session
        .query_unpaged(
            format!(
                "CREATE TABLE {ks}.schema_migrations (version text PRIMARY KEY, applied_at timestamp)"
            ),
            (),
        )
        .await
        .expect("old bookkeeping");
    session
        .query_unpaged(
            format!(
                "INSERT INTO {ks}.schema_migrations (version, applied_at) VALUES ('V001', toTimestamp(now()))"
            ),
            (),
        )
        .await
        .expect("old record");

    // Not re-runnable: if the runner ran V001 again, it would fail.
    let v1 = m(1, "CREATE TABLE a (k int PRIMARY KEY);");
    let applied = schema::migrate(&session, &ks, &[v1]).await.expect("adopts");
    assert!(applied.is_empty());
    let st = schema::status(&session, &ks, &[v1]).await.expect("status");
    assert_eq!(states(&st), ["applied"]);

    // The checksum is now recorded, so an edit is caught from here on.
    let edited = m(1, "CREATE TABLE a (k int PRIMARY KEY, v text);");
    assert!(schema::migrate(&session, &ks, &[edited]).await.is_err());
    drop_keyspace(&session, &ks).await;
}
