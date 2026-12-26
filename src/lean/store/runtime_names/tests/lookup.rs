use super::*;
use tempfile::{TempDir, tempdir};

fn registry() -> (TempDir, Store) {
    let dir = tempdir().unwrap();
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    (dir, store)
}

fn insert(
    store: &Store,
    identity: &str,
    name: &str,
    target: Option<&str>,
    legacy: Option<&str>,
) -> Owner {
    store
        .db()
        .execute(
            "INSERT INTO runtime_names(namespace,identity,name,target,legacy) \
             VALUES('checkout',?1,?2,?3,?4)",
            params![identity, name, target, legacy],
        )
        .unwrap();
    Owner {
        namespace: Namespace::Checkout,
        identity: identity.to_owned(),
        name: name.to_owned(),
        target: target.map(str::to_owned),
        legacy: legacy.map(str::to_owned),
    }
}

fn lookup(store: &Store, namespace: Namespace, name: &str) -> Option<Owner> {
    store.runtime_name_owner(namespace, name).unwrap()
}

#[test]
fn owner_searches_an_index_on_namespace_and_each_name_column() {
    let (_dir, store) = registry();
    let db = store.db();
    let mut statement = db
        .prepare(&format!(
            "EXPLAIN QUERY PLAN {}",
            lookup_query(&NAME_COLUMNS)
        ))
        .unwrap();
    let plan: Vec<String> = statement
        .query_map(["checkout", "name"], |row| row.get(3))
        .unwrap()
        .collect::<std::result::Result<_, _>>()
        .unwrap();
    let reads: Vec<&String> = plan
        .iter()
        .filter(|step| step.contains("runtime_names"))
        .collect();
    assert_eq!(reads.len(), NAME_COLUMNS.len(), "{plan:?}");
    for (read, column) in reads.iter().zip(NAME_COLUMNS) {
        let key = format!("(namespace=? AND {column}=?)");
        assert!(
            read.starts_with("SEARCH") && read.ends_with(&key),
            "{plan:?}"
        );
    }
}

#[test]
fn owner_returns_the_whole_row_for_an_exact_name_only() {
    let (_dir, store) = registry();
    let row = insert(
        &store,
        "identity",
        "current-name",
        Some("target-name"),
        Some("legacy-name"),
    );
    for name in ["current-name", "target-name", "legacy-name"] {
        assert_eq!(lookup(&store, Namespace::Checkout, name), Some(row.clone()));
        let prefix = &name[..name.len() - 1];
        assert_eq!(lookup(&store, Namespace::Checkout, prefix), None);
        assert_eq!(lookup(&store, Namespace::Session, name), None);
    }
    assert_eq!(lookup(&store, Namespace::Checkout, "unknown-name"), None);
}

#[test]
fn owner_prefers_a_current_name_then_a_target_then_a_legacy_name() {
    let (_dir, store) = registry();
    let by_legacy = insert(&store, "a", "a", None, Some("shared"));
    let found = || lookup(&store, Namespace::Checkout, "shared");
    assert_eq!(found(), Some(by_legacy));
    let by_target = insert(&store, "b", "b", Some("shared"), None);
    assert_eq!(found(), Some(by_target));
    let by_name = insert(&store, "c", "shared", None, None);
    assert_eq!(found(), Some(by_name));
}

#[test]
fn opening_a_database_without_the_legacy_index_adds_it_and_keeps_the_rows() {
    let (dir, store) = registry();
    insert(&store, "moved", "new", None, Some("old"));
    insert(&store, "pending", "long", Some("short"), None);
    store
        .db()
        .execute("DROP INDEX runtime_names_legacy", [])
        .unwrap();
    let before = registry_rows(&store);
    drop(store);

    let reopened = Store::open(&dir.path().join("core.db")).unwrap();
    let indexed: bool = reopened
        .db()
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema \
             WHERE type='index' AND name='runtime_names_legacy')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(indexed);
    assert_eq!(registry_rows(&reopened), before);
}
