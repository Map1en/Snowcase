use diesel::connection::SimpleConnection;
use diesel::prelude::*;
use diesel::sql_types::{BigInt, Text};
use diesel::sqlite::SqliteConnection;

use crate::{Result, Store};

const TABLES: [&str; 15] = [
    "media", "item", "item_source", "root", "blob", "blob_location", "item_file", "facet", "item_image", "tag", "node_tag", "folder",
    "item_folder", "condition", "project",
];

#[derive(QueryableByName)]
struct Column {
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = BigInt)]
    pk: i64,
}

#[derive(QueryableByName)]
struct Logged {
    #[diesel(sql_type = Text)]
    sql: String,
}

#[derive(QueryableByName)]
struct Broken {
    #[diesel(sql_type = BigInt)]
    broken: i64,
}

fn triggers(table: &str, columns: &[Column]) -> String {
    const ON: &str = "WHEN (SELECT active FROM undo_state) = 1";
    let names: Vec<&str> = columns.iter().map(|column| column.name.as_str()).collect();
    let values: Vec<String> = names.iter().map(|name| format!("quote(old.{name})")).collect();
    let keys = columns.iter().filter(|column| column.pk > 0);
    let this_row = keys.map(|key| format!("'{0} = ' || quote(new.{0})", key.name)).collect::<Vec<_>>().join(" || ' AND ' || ");
    let mut sql = format!(
        "CREATE TEMP TRIGGER undo_{table}_insert AFTER INSERT ON main.{table} {ON} BEGIN
             INSERT INTO undo_log (sql) VALUES ('DELETE FROM {table} WHERE ' || {this_row});
         END;
         CREATE TEMP TRIGGER undo_{table}_delete BEFORE DELETE ON main.{table} {ON} BEGIN
             INSERT INTO undo_log (sql) VALUES ('INSERT INTO {table} ({}) VALUES (' || {} || ')');
         END;",
        names.join(", "),
        values.join(" || ', ' || "),
    );
    for column in &names {
        let untouched = match (table, *column) {
            ("item", "note") => " || ' AND note IS ' || quote(new.note)",
            _ => "",
        };
        sql.push_str(&format!(
            "CREATE TEMP TRIGGER undo_{table}_{column} AFTER UPDATE OF {column} ON main.{table}
             {ON} AND old.{column} IS NOT new.{column} BEGIN
                 INSERT INTO undo_log (sql)
                 VALUES ('UPDATE {table} SET {column} = ' || quote(old.{column}) || ' WHERE ' || {this_row}{untouched});
             END;"
        ));
    }
    sql
}

pub(crate) fn prepare(conn: &mut SqliteConnection) -> Result<()> {
    conn.batch_execute(
        "PRAGMA recursive_triggers = ON;
         CREATE TEMP TABLE undo_log (seq INTEGER PRIMARY KEY, sql TEXT NOT NULL);
         CREATE TEMP TABLE undo_state (active INTEGER NOT NULL);
         INSERT INTO undo_state VALUES (0);",
    )?;
    for table in TABLES {
        let columns: Vec<Column> =
            diesel::sql_query("SELECT name, pk FROM pragma_table_info(?)").bind::<Text, _>(table).load(conn)?;
        conn.batch_execute(&triggers(table, &columns))?;
    }
    Ok(())
}

impl Store {
    pub fn start_recording(&mut self) -> Result<()> {
        Ok(self.conn.batch_execute("DELETE FROM undo_log; UPDATE undo_state SET active = 1;")?)
    }

    pub fn stop_recording(&mut self) -> Result<Vec<String>> {
        self.conn.batch_execute("UPDATE undo_state SET active = 0;")?;
        let logged: Vec<Logged> = diesel::sql_query("SELECT sql FROM undo_log ORDER BY seq DESC").load(&mut self.conn)?;
        self.conn.batch_execute("DELETE FROM undo_log;")?;
        Ok(logged.into_iter().map(|logged| logged.sql).collect())
    }

    pub fn revert(&mut self, statements: &[String]) -> Result<()> {
        self.transaction(|store| {
            store.conn.batch_execute("PRAGMA defer_foreign_keys = ON;")?;
            for statement in statements {
                store.conn.batch_execute(statement)?;
            }
            let check: Broken = diesel::sql_query("SELECT COUNT(*) AS broken FROM pragma_foreign_key_check").get_result(&mut store.conn)?;
            if check.broken > 0 {
                return Err(diesel::result::Error::RollbackTransaction.into());
            }
            Ok(())
        })
    }
}
