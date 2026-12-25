//! What reads the whole vault may take longer with more notes, but not with their square:
//! until it is done, everything else that needs the vault waits.

mod common;

use common::{Vault, note, read_all, vault, work};
use notesmith_ops::Ops;

/// Queries of the kit and the documentation that join many notes with their fields.
const QUERIES: [&str; 4] = [
    // Meetings with outsiders and not exactly one customer.
    "SELECT n.path, n.title, COUNT(c.value) AS customer_count
     FROM v_notes n
     JOIN v_field_values a ON a.vault_name = n.vault_name AND a.note_path = n.path
      AND a.key = 'audience' AND a.value = 'external'
     LEFT JOIN v_field_values c ON c.vault_name = n.vault_name AND c.note_path = n.path
      AND c.key = 'customers'
     GROUP BY n.vault_name, n.path, n.title
     HAVING customer_count != 1",
    // Meetings without a customer or an audience.
    "SELECT n.path, n.title
     FROM v_notes n
     JOIN v_field_values k ON k.vault_name = n.vault_name AND k.note_path = n.path
      AND k.key = 'kind' AND k.value = 'meeting'
     WHERE NOT EXISTS (
             SELECT 1 FROM v_field_values c
             WHERE c.vault_name = n.vault_name AND c.note_path = n.path AND c.key = 'customers'
           )
        OR NOT EXISTS (
             SELECT 1 FROM v_field_values a
             WHERE a.vault_name = n.vault_name AND a.note_path = n.path AND a.key = 'audience'
           )
     ORDER BY n.path",
    // Attendees without a note.
    "SELECT fv.value AS person, COUNT(*) AS mentions
     FROM v_field_values fv
     WHERE fv.key = 'attendees'
       AND NOT EXISTS (
         SELECT 1 FROM v_notes p
         WHERE p.vault_name = fv.vault_name
           AND p.title = replace(replace(fv.value, '[[', ''), ']]', '')
       )
     GROUP BY fv.value
     ORDER BY mentions DESC, person",
    // Open tasks by customer.
    "SELECT COALESCE(c.value, 'Unassigned') AS customer, COUNT(*) AS task_count
     FROM v_tasks t
     LEFT JOIN v_task_effective_fields c
       ON c.vault_name = t.vault_name AND c.task_id = t.id AND c.key = 'customers'
     WHERE t.status_group = 'open'
     GROUP BY customer
     ORDER BY task_count DESC, customer",
];

fn meetings(count: usize) -> Vault {
    let notes = (0..count)
        .map(|index| {
            note(
                &format!("Meetings/{index}.md"),
                &format!(
                    "---\nkind: meeting\naudience: external\nstatus: open\n\
                     customers: [\"[[Acme]]\", \"[[Customer {}]]\"]\n\
                     attendees: [\"[[Person {index}]]\", \"[[Jane Doe]]\"]\n---\n\
                     - [ ] One [due:: 2026-01-01]\n- [ ] Two\n",
                    index % 10
                ),
            )
        })
        .collect::<Vec<_>>();
    vault(&notes)
}

#[test]
fn reading_all_notes_or_tasks_grows_with_the_vault_and_not_with_its_square() {
    let (small, large) = (meetings(100), meetings(400));
    let grows_too_fast = |name: &str, run: &dyn Fn(&Vault)| {
        let few = work(&small.cache, || run(&small));
        let many = work(&large.cache, || run(&large));
        (many > few * 6).then(|| format!("{name}: {few}, {many}"))
    };

    let mut slow = Vec::new();
    slow.extend(grows_too_fast("list_notes", &|vault| {
        vault.ops.list_notes(None, None, None).unwrap();
    }));
    slow.extend(grows_too_fast("list_tasks", &|vault| {
        vault.ops.list_tasks(None, None).unwrap();
    }));
    for sql in QUERIES {
        slow.extend(grows_too_fast(sql, &|vault| {
            read_all(&vault.cache, sql);
        }));
    }
    assert!(slow.is_empty(), "{slow:#?}");
}

#[test]
fn a_query_without_an_end_says_that_rows_are_missing() {
    let vault = meetings(1);
    let endless = "WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM c) SELECT n FROM c";
    let answer = vault.ops.query_sql(endless).unwrap();
    assert_eq!(answer["truncated"], true);
    assert_eq!(answer["row_count"], 10_000);
}

#[test]
fn vault_stats_finds_the_notes_of_links_once_and_leaves_nothing_behind() {
    let vault = meetings(200);
    let find = "SELECT COUNT(*) FROM (
        SELECT l.source_path, n.path FROM links l
        JOIN notes n ON n.vault_name = l.vault_name AND n.title = l.target_path
        UNION
        SELECT l.source_path, n.path FROM links l
        JOIN notes n ON n.vault_name = l.vault_name
         AND n.path IN (l.target_path, l.target_path || '.md')
        UNION
        SELECT l.source_path, s.note_path FROM links l
        JOIN note_suffixes s ON s.vault_name = l.vault_name
         AND s.suffix = l.target_path || '.md')";
    let once = work(&vault.cache, || {
        read_all(&vault.cache, find);
    });
    let stats = work(&vault.cache, || {
        vault.ops.vault_stats(None).unwrap();
    });
    assert!(stats < once * 3, "{once}, {stats}");

    let left = vault
        .ops
        .query_sql("SELECT name FROM sqlite_temp_schema")
        .unwrap();
    assert_eq!(left["row_count"], 0, "{left}");
}
