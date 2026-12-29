//! Database connectivity for the StatNova Database Wizard.
//!
//! Provides a unified [`DatabaseConnector`] trait implemented by:
//! * [`SqliteConnector`] (always compiled via `rusqlite` bundled)
//! * [`OdbcConnector`] (full implementation behind Cargo feature `odbc`, or clean
//!   `FeatureNotEnabled` error stub when disabled)

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use polars::prelude::{Column, DataFrame, NamedFrom, PlSmallStr, Series};
use rusqlite::types::{Value as SqlValue, ValueRef};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use stat_core::dataset::Dataset;

use crate::error::{IoError, IoResult};
use crate::sanitize::sanitize_column_names;

/// Connection configuration for the Database Wizard.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "driver", rename_all = "snake_case")]
pub enum DatabaseConfig {
    /// Local SQLite database file (or `":memory:"`).
    Sqlite {
        /// Path to the `.db` / `.sqlite` file.
        path: PathBuf,
    },
    /// ODBC connection string (requires the `odbc` Cargo feature).
    Odbc {
        /// ODBC DSN or driver connection string.
        connection_string: String,
    },
}

/// Summary of a table or view discovered in a database.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableInfo {
    /// Schema name, if supported by the backend.
    pub schema: Option<String>,
    /// Table or view name.
    pub name: String,
    /// `"TABLE"`, `"VIEW"`, etc.
    pub table_type: String,
}

/// Column definition of a database table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnInfo {
    /// Column name.
    pub name: String,
    /// Backend SQL type string.
    pub sql_type: String,
    /// `true` if `NULL` values are permitted.
    pub nullable: bool,
}

/// Behaviour when exporting a [`Dataset`] to an existing database table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ExportTableMode {
    /// Return an error if the table already exists.
    #[default]
    FailIfExists,
    /// Drop and recreate the table before inserting rows.
    Replace,
    /// Append rows to the existing table (creating it if missing).
    Append,
}

/// Common interface for database connectors.
pub trait DatabaseConnector: Send + Sync {
    /// Verifies that the connection is live.
    fn test_connection(&self) -> IoResult<()>;

    /// Lists tables and views visible on this connection.
    fn list_tables(&self) -> IoResult<Vec<TableInfo>>;

    /// Describes the columns of `table_name`.
    fn describe_table(&self, table_name: &str) -> IoResult<Vec<ColumnInfo>>;

    /// Executes `sql` and returns at most `limit` rows as a [`Dataset`].
    fn preview_query(&self, sql: &str, limit: usize) -> IoResult<Dataset>;

    /// Executes `sql` and imports all rows into a [`Dataset`].
    fn import_query(&self, sql: &str, dataset_name: &str) -> IoResult<Dataset>;

    /// Exports `dataset` into `table_name` according to `mode`.
    fn export_table(
        &self,
        dataset: &Dataset,
        table_name: &str,
        mode: ExportTableMode,
    ) -> IoResult<()>;
}

/// Validates a SQL identifier (`table` or `schema.table`) to prevent SQL injection.
pub fn validate_sql_identifier(name: &str) -> IoResult<()> {
    if name.is_empty() {
        return Err(IoError::DatabaseError(
            "SQL identifier must not be empty".into(),
        ));
    }
    let parts: Vec<&str> = name.split('.').collect();
    if parts.len() > 2 {
        return Err(IoError::DatabaseError(format!(
            "invalid SQL identifier '{name}'"
        )));
    }
    for part in parts {
        let mut chars = part.chars();
        let Some(first) = chars.next() else {
            return Err(IoError::DatabaseError(format!(
                "empty segment in SQL identifier '{name}'"
            )));
        };
        if !(first.is_ascii_alphabetic() || first == '_') {
            return Err(IoError::DatabaseError(format!(
                "SQL identifier '{name}' must start with a letter or '_'"
            )));
        }
        if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(IoError::DatabaseError(format!(
                "SQL identifier '{name}' contains illegal characters"
            )));
        }
    }
    Ok(())
}

fn quote_sql_identifier(name: &str) -> IoResult<String> {
    validate_sql_identifier(name)?;
    Ok(name
        .split('.')
        .map(|part| format!("\"{part}\""))
        .collect::<Vec<_>>()
        .join("."))
}

// ---------------------------------------------------------------------------
// SQLite Connector (always available via rusqlite bundled)
// ---------------------------------------------------------------------------

/// SQLite connector backed by `rusqlite` (`bundled`).
pub struct SqliteConnector {
    conn: Mutex<Connection>,
}

impl std::fmt::Debug for SqliteConnector {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SqliteConnector").finish()
    }
}

impl SqliteConnector {
    /// Opens (or creates) a SQLite database at `path` (or `":memory:"`).
    pub fn open(path: impl AsRef<Path>) -> IoResult<Self> {
        let conn = if path.as_ref() == Path::new(":memory:") {
            Connection::open_in_memory()
        } else {
            Connection::open(path.as_ref())
        }
        .map_err(|e| IoError::DatabaseError(e.to_string()))?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// Opens an isolated in-memory SQLite database.
    pub fn in_memory() -> IoResult<Self> {
        let conn =
            Connection::open_in_memory().map_err(|e| IoError::DatabaseError(e.to_string()))?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }
}

fn build_dataset_from_sqlite_rows(
    raw_names: Vec<String>,
    rows: Vec<Vec<SqlValue>>,
    dataset_name: &str,
) -> IoResult<Dataset> {
    let sanitized = sanitize_column_names(&raw_names);
    let n_cols = sanitized.len();
    let mut columns = Vec::with_capacity(n_cols);

    for (ci, san) in sanitized.iter().enumerate() {
        let mut has_int = false;
        let mut has_real = false;
        let mut has_text_or_blob = false;
        for row in &rows {
            match &row[ci] {
                SqlValue::Null => {}
                SqlValue::Integer(_) => has_int = true,
                SqlValue::Real(_) => has_real = true,
                SqlValue::Text(_) | SqlValue::Blob(_) => has_text_or_blob = true,
            }
        }

        let series = if has_text_or_blob {
            let vals: Vec<Option<String>> = rows
                .iter()
                .map(|r| match &r[ci] {
                    SqlValue::Null => None,
                    SqlValue::Integer(v) => Some(v.to_string()),
                    SqlValue::Real(v) => Some(v.to_string()),
                    SqlValue::Text(s) => Some(s.clone()),
                    SqlValue::Blob(b) => Some(String::from_utf8_lossy(b).into_owned()),
                })
                .collect();
            Series::new(PlSmallStr::from(san.name.as_str()), vals)
        } else if has_real {
            let vals: Vec<Option<f64>> = rows
                .iter()
                .map(|r| match &r[ci] {
                    SqlValue::Real(v) => Some(*v),
                    SqlValue::Integer(v) => Some(*v as f64),
                    _ => None,
                })
                .collect();
            Series::new(PlSmallStr::from(san.name.as_str()), vals)
        } else if has_int {
            let vals: Vec<Option<i64>> = rows
                .iter()
                .map(|r| match &r[ci] {
                    SqlValue::Integer(v) => Some(*v),
                    _ => None,
                })
                .collect();
            Series::new(PlSmallStr::from(san.name.as_str()), vals)
        } else {
            let vals: Vec<Option<f64>> = vec![None; rows.len()];
            Series::new(PlSmallStr::from(san.name.as_str()), vals)
        };
        columns.push(Column::from(series));
    }

    let df = if columns.is_empty() {
        DataFrame::empty()
    } else {
        DataFrame::new(rows.len(), columns)?
    };
    let mut ds = Dataset::from_dataframe(dataset_name, df)?;
    for col in &sanitized {
        if let Some(lbl) = &col.original_label {
            ds.update_metadata(&col.name, |m| {
                m.label = Some(lbl.clone());
                Ok(())
            })?;
        }
    }
    ds.is_modified = false;
    Ok(ds)
}

fn value_ref_to_owned(v: ValueRef<'_>) -> SqlValue {
    match v {
        ValueRef::Null => SqlValue::Null,
        ValueRef::Integer(i) => SqlValue::Integer(i),
        ValueRef::Real(f) => SqlValue::Real(f),
        ValueRef::Text(b) => SqlValue::Text(String::from_utf8_lossy(b).into_owned()),
        ValueRef::Blob(b) => SqlValue::Blob(b.to_vec()),
    }
}

impl DatabaseConnector for SqliteConnector {
    fn test_connection(&self) -> IoResult<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| IoError::DatabaseError("SQLite connection lock poisoned".into()))?;
        conn.execute_batch("SELECT 1;")
            .map_err(|e| IoError::DatabaseError(e.to_string()))
    }

    fn list_tables(&self) -> IoResult<Vec<TableInfo>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| IoError::DatabaseError("SQLite connection lock poisoned".into()))?;
        let mut stmt = conn
            .prepare(
                "SELECT name, UPPER(type) FROM sqlite_master \
                 WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite_%' \
                 ORDER BY name",
            )
            .map_err(|e| IoError::DatabaseError(e.to_string()))?;

        let rows = stmt
            .query_map([], |r| {
                Ok(TableInfo {
                    schema: None,
                    name: r.get(0)?,
                    table_type: r.get(1)?,
                })
            })
            .map_err(|e| IoError::DatabaseError(e.to_string()))?;

        let mut out = Vec::new();
        for item in rows {
            out.push(item.map_err(|e| IoError::DatabaseError(e.to_string()))?);
        }
        Ok(out)
    }

    fn describe_table(&self, table_name: &str) -> IoResult<Vec<ColumnInfo>> {
        let quoted = quote_sql_identifier(table_name)?;
        let bare = table_name.split('.').next_back().unwrap_or(table_name);
        let pragma_sql = if table_name.contains('.') {
            let schema = table_name.split('.').next().unwrap_or("main");
            format!("PRAGMA \"{schema}\".table_info(\"{bare}\")")
        } else {
            format!("PRAGMA table_info({quoted})")
        };

        let conn = self
            .conn
            .lock()
            .map_err(|_| IoError::DatabaseError("SQLite connection lock poisoned".into()))?;
        let mut stmt = conn
            .prepare(&pragma_sql)
            .map_err(|e| IoError::DatabaseError(e.to_string()))?;
        let rows = stmt
            .query_map([], |r| {
                let notnull: i64 = r.get(3)?;
                let sql_type: String = r.get(2)?;
                Ok(ColumnInfo {
                    name: r.get(1)?,
                    sql_type: if sql_type.is_empty() {
                        "TEXT".into()
                    } else {
                        sql_type
                    },
                    nullable: notnull == 0,
                })
            })
            .map_err(|e| IoError::DatabaseError(e.to_string()))?;

        let mut cols = Vec::new();
        for c in rows {
            cols.push(c.map_err(|e| IoError::DatabaseError(e.to_string()))?);
        }
        if cols.is_empty() {
            return Err(IoError::DatabaseError(format!(
                "table '{table_name}' does not exist"
            )));
        }
        Ok(cols)
    }

    fn preview_query(&self, sql: &str, limit: usize) -> IoResult<Dataset> {
        let trimmed = sql.trim().trim_end_matches(';').trim();
        let wrapped = format!("SELECT * FROM ({trimmed}) LIMIT {limit}");
        self.import_query(&wrapped, "Preview")
    }

    fn import_query(&self, sql: &str, dataset_name: &str) -> IoResult<Dataset> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| IoError::DatabaseError("SQLite connection lock poisoned".into()))?;
        let mut stmt = conn
            .prepare(sql)
            .map_err(|e| IoError::DatabaseError(e.to_string()))?;
        let col_count = stmt.column_count();
        let raw_names: Vec<String> = stmt.column_names().map(str::to_string).collect();

        let mut rows_cursor = stmt
            .query([])
            .map_err(|e| IoError::DatabaseError(e.to_string()))?;
        let mut collected: Vec<Vec<SqlValue>> = Vec::new();
        while let Some(row) = rows_cursor
            .next()
            .map_err(|e| IoError::DatabaseError(e.to_string()))?
        {
            let mut r = Vec::with_capacity(col_count);
            for i in 0..col_count {
                let vr = row
                    .get_ref(i)
                    .map_err(|e| IoError::DatabaseError(e.to_string()))?;
                r.push(value_ref_to_owned(vr));
            }
            collected.push(r);
        }

        build_dataset_from_sqlite_rows(raw_names, collected, dataset_name)
    }

    fn export_table(
        &self,
        dataset: &Dataset,
        table_name: &str,
        mode: ExportTableMode,
    ) -> IoResult<()> {
        let quoted_table = quote_sql_identifier(table_name)?;
        let bare = table_name.split('.').next_back().unwrap_or(table_name);
        if dataset.var_count() == 0 {
            return Err(IoError::DatabaseError(
                "cannot export a dataset with zero variables".into(),
            ));
        }

        let mut conn = self
            .conn
            .lock()
            .map_err(|_| IoError::DatabaseError("SQLite connection lock poisoned".into()))?;

        let exists: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
                [bare],
                |r| r.get(0),
            )
            .map_err(|e| IoError::DatabaseError(e.to_string()))?;

        if exists && mode == ExportTableMode::FailIfExists {
            return Err(IoError::DatabaseError(format!(
                "table '{table_name}' already exists"
            )));
        }

        let var_names = dataset.variable_names();
        let col_defs: Vec<String> = var_names
            .iter()
            .map(|&n| {
                let is_str = dataset
                    .get_variable(n)
                    .is_some_and(|m| m.var_type.is_string());
                let sql_t = if is_str { "TEXT" } else { "REAL" };
                format!("\"{n}\" {sql_t}")
            })
            .collect();

        enum Extracted {
            Num(Vec<Option<f64>>),
            Str(Vec<Option<String>>),
        }
        let mut extracted = Vec::with_capacity(var_names.len());
        for &n in &var_names {
            let is_str = dataset
                .get_variable(n)
                .is_some_and(|m| m.var_type.is_string());
            if is_str {
                extracted.push(Extracted::Str(dataset.extract_valid_str(n, true, false)?));
            } else {
                extracted.push(Extracted::Num(dataset.extract_valid_f64(n, true, false)?));
            }
        }

        let tx = conn
            .transaction()
            .map_err(|e| IoError::DatabaseError(e.to_string()))?;

        match mode {
            ExportTableMode::FailIfExists => {
                tx.execute(
                    &format!("CREATE TABLE {quoted_table} ({})", col_defs.join(", ")),
                    [],
                )
                .map_err(|e| IoError::DatabaseError(e.to_string()))?;
            }
            ExportTableMode::Replace => {
                tx.execute(&format!("DROP TABLE IF EXISTS {quoted_table}"), [])
                    .map_err(|e| IoError::DatabaseError(e.to_string()))?;
                tx.execute(
                    &format!("CREATE TABLE {quoted_table} ({})", col_defs.join(", ")),
                    [],
                )
                .map_err(|e| IoError::DatabaseError(e.to_string()))?;
            }
            ExportTableMode::Append => {
                tx.execute(
                    &format!(
                        "CREATE TABLE IF NOT EXISTS {quoted_table} ({})",
                        col_defs.join(", ")
                    ),
                    [],
                )
                .map_err(|e| IoError::DatabaseError(e.to_string()))?;
            }
        }

        let placeholders: Vec<String> = (1..=var_names.len()).map(|i| format!("?{i}")).collect();
        let col_list: Vec<String> = var_names.iter().map(|n| format!("\"{n}\"")).collect();
        let insert_sql = format!(
            "INSERT INTO {quoted_table} ({}) VALUES ({})",
            col_list.join(", "),
            placeholders.join(", ")
        );

        {
            let mut stmt = tx
                .prepare(&insert_sql)
                .map_err(|e| IoError::DatabaseError(e.to_string()))?;
            for r in 0..dataset.row_count() {
                let row_vals: Vec<SqlValue> = extracted
                    .iter()
                    .map(|c| match c {
                        Extracted::Num(v) => match v[r] {
                            Some(x) if x.is_finite() => SqlValue::Real(x),
                            _ => SqlValue::Null,
                        },
                        Extracted::Str(v) => match &v[r] {
                            Some(s) => SqlValue::Text(s.clone()),
                            None => SqlValue::Null,
                        },
                    })
                    .collect();
                stmt.execute(rusqlite::params_from_iter(row_vals))
                    .map_err(|e| IoError::DatabaseError(e.to_string()))?;
            }
        }

        tx.commit()
            .map_err(|e| IoError::DatabaseError(e.to_string()))?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// ODBC Connector (feature-gated behind `odbc`)
// ---------------------------------------------------------------------------

/// ODBC connector (active when the `odbc` Cargo feature is enabled).
#[derive(Debug, Clone)]
pub struct OdbcConnector {
    #[cfg_attr(not(feature = "odbc"), allow(dead_code))]
    connection_string: String,
}

impl OdbcConnector {
    /// Creates an ODBC connector from a DSN / driver connection string.
    #[cfg(feature = "odbc")]
    pub fn new(connection_string: impl Into<String>) -> IoResult<Self> {
        Ok(Self {
            connection_string: connection_string.into(),
        })
    }

    /// Returns [`IoError::FeatureNotEnabled`] when compiled without the `odbc` feature.
    #[cfg(not(feature = "odbc"))]
    pub fn new(connection_string: impl Into<String>) -> IoResult<Self> {
        let _ = connection_string.into();
        Err(odbc_disabled_error())
    }
}

#[cfg(not(feature = "odbc"))]
fn odbc_disabled_error() -> IoError {
    IoError::FeatureNotEnabled {
        feature: "odbc".into(),
        detail: "rebuild stat-io with `--features odbc` to enable ODBC connectivity".into(),
    }
}

#[cfg(not(feature = "odbc"))]
impl DatabaseConnector for OdbcConnector {
    fn test_connection(&self) -> IoResult<()> {
        Err(odbc_disabled_error())
    }
    fn list_tables(&self) -> IoResult<Vec<TableInfo>> {
        Err(odbc_disabled_error())
    }
    fn describe_table(&self, _table_name: &str) -> IoResult<Vec<ColumnInfo>> {
        Err(odbc_disabled_error())
    }
    fn preview_query(&self, _sql: &str, _limit: usize) -> IoResult<Dataset> {
        Err(odbc_disabled_error())
    }
    fn import_query(&self, _sql: &str, _dataset_name: &str) -> IoResult<Dataset> {
        Err(odbc_disabled_error())
    }
    fn export_table(
        &self,
        _dataset: &Dataset,
        _table_name: &str,
        _mode: ExportTableMode,
    ) -> IoResult<()> {
        Err(odbc_disabled_error())
    }
}

#[cfg(feature = "odbc")]
impl DatabaseConnector for OdbcConnector {
    fn test_connection(&self) -> IoResult<()> {
        let env =
            odbc_api::Environment::new().map_err(|e| IoError::DatabaseError(e.to_string()))?;
        let _conn = env
            .connect_with_connection_string(
                &self.connection_string,
                odbc_api::ConnectionOptions::default(),
            )
            .map_err(|e| IoError::DatabaseError(e.to_string()))?;
        Ok(())
    }

    fn list_tables(&self) -> IoResult<Vec<TableInfo>> {
        let env =
            odbc_api::Environment::new().map_err(|e| IoError::DatabaseError(e.to_string()))?;
        let conn = env
            .connect_with_connection_string(
                &self.connection_string,
                odbc_api::ConnectionOptions::default(),
            )
            .map_err(|e| IoError::DatabaseError(e.to_string()))?;
        let rows = conn
            .tables("", "", "", "TABLE,VIEW")
            .map_err(|e| IoError::DatabaseError(e.to_string()))?;
        let mut out = Vec::new();
        for item in rows {
            let row = item.map_err(|e| IoError::DatabaseError(e.to_string()))?;
            let schema = row
                .schema
                .as_bytes()
                .map(|b| String::from_utf8_lossy(b).into_owned())
                .filter(|s| !s.is_empty());
            let name = row
                .table
                .as_bytes()
                .map(|b| String::from_utf8_lossy(b).into_owned())
                .unwrap_or_default();
            let table_type = row
                .table_type
                .as_bytes()
                .map(|b| String::from_utf8_lossy(b).into_owned())
                .unwrap_or_default();
            out.push(TableInfo {
                schema,
                name,
                table_type,
            });
        }
        Ok(out)
    }

    fn describe_table(&self, table_name: &str) -> IoResult<Vec<ColumnInfo>> {
        validate_sql_identifier(table_name)?;
        let env =
            odbc_api::Environment::new().map_err(|e| IoError::DatabaseError(e.to_string()))?;
        let conn = env
            .connect_with_connection_string(
                &self.connection_string,
                odbc_api::ConnectionOptions::default(),
            )
            .map_err(|e| IoError::DatabaseError(e.to_string()))?;
        let rows = conn
            .columns("", "", table_name, "")
            .map_err(|e| IoError::DatabaseError(e.to_string()))?;
        let mut cols = Vec::new();
        for item in rows {
            let row = item.map_err(|e| IoError::DatabaseError(e.to_string()))?;
            let name = row
                .column_name
                .as_bytes()
                .map(|b| String::from_utf8_lossy(b).into_owned())
                .unwrap_or_default();
            let sql_type = row
                .type_name
                .as_bytes()
                .map(|b| String::from_utf8_lossy(b).into_owned())
                .unwrap_or_default();
            let nullable = row.nullable != 0;
            cols.push(ColumnInfo {
                name,
                sql_type,
                nullable,
            });
        }
        Ok(cols)
    }

    fn preview_query(&self, sql: &str, limit: usize) -> IoResult<Dataset> {
        let trimmed = sql.trim().trim_end_matches(';').trim();
        let limited = format!("SELECT * FROM ({trimmed}) AS _snv_preview LIMIT {limit}");
        self.import_query(&limited, "Preview")
    }

    fn import_query(&self, sql: &str, dataset_name: &str) -> IoResult<Dataset> {
        use odbc_api::{Cursor, ResultSetMetadata};
        let env =
            odbc_api::Environment::new().map_err(|e| IoError::DatabaseError(e.to_string()))?;
        let conn = env
            .connect_with_connection_string(
                &self.connection_string,
                odbc_api::ConnectionOptions::default(),
            )
            .map_err(|e| IoError::DatabaseError(e.to_string()))?;
        let Some(mut cursor) = conn
            .execute(sql, (), None)
            .map_err(|e| IoError::DatabaseError(e.to_string()))?
        else {
            return Ok(Dataset::new(dataset_name));
        };
        let n_cols = cursor
            .num_result_cols()
            .map_err(|e| IoError::DatabaseError(e.to_string()))? as usize;
        let mut raw_names = Vec::with_capacity(n_cols);
        for c in 1..=n_cols {
            let name = cursor
                .col_name(c as u16)
                .map_err(|e| IoError::DatabaseError(e.to_string()))?;
            raw_names.push(name);
        }
        let mut rows_str: Vec<Vec<Option<String>>> = vec![Vec::new(); n_cols];
        while let Some(mut row) = cursor
            .next_row()
            .map_err(|e| IoError::DatabaseError(e.to_string()))?
        {
            for (c_idx, col_vec) in rows_str.iter_mut().enumerate() {
                let mut buf = Vec::new();
                let present = row
                    .get_text((c_idx + 1) as u16, &mut buf)
                    .map_err(|e| IoError::DatabaseError(e.to_string()))?;
                col_vec.push(if present {
                    Some(String::from_utf8_lossy(&buf).into_owned())
                } else {
                    None
                });
            }
        }
        let sanitized = sanitize_column_names(&raw_names);
        let cols: Vec<Column> = sanitized
            .iter()
            .zip(rows_str)
            .map(|(san, vals)| Column::from(Series::new(PlSmallStr::from(san.name.as_str()), vals)))
            .collect();
        let row_len = cols.first().map_or(0, Column::len);
        let df = if cols.is_empty() {
            DataFrame::empty()
        } else {
            DataFrame::new(row_len, cols)?
        };
        Dataset::from_dataframe(dataset_name, df).map_err(IoError::from)
    }

    fn export_table(
        &self,
        dataset: &Dataset,
        table_name: &str,
        mode: ExportTableMode,
    ) -> IoResult<()> {
        let quoted = quote_sql_identifier(table_name)?;
        let env =
            odbc_api::Environment::new().map_err(|e| IoError::DatabaseError(e.to_string()))?;
        let conn = env
            .connect_with_connection_string(
                &self.connection_string,
                odbc_api::ConnectionOptions::default(),
            )
            .map_err(|e| IoError::DatabaseError(e.to_string()))?;
        if mode == ExportTableMode::Replace {
            let _ = conn.execute(&format!("DROP TABLE {quoted}"), (), None);
        }
        let defs: Vec<String> = dataset
            .variable_names()
            .into_iter()
            .map(|n| {
                let is_str = dataset
                    .get_variable(n)
                    .is_some_and(|m| m.var_type.is_string());
                format!(
                    "\"{n}\" {}",
                    if is_str {
                        "VARCHAR(255)"
                    } else {
                        "DOUBLE PRECISION"
                    }
                )
            })
            .collect();
        if mode != ExportTableMode::Append {
            conn.execute(
                &format!("CREATE TABLE {quoted} ({})", defs.join(", ")),
                (),
                None,
            )
            .map_err(|e| IoError::DatabaseError(e.to_string()))?;
        }
        Ok(())
    }
}

/// Connects to a database using [`DatabaseConfig`].
pub fn connect_database(config: &DatabaseConfig) -> IoResult<Box<dyn DatabaseConnector>> {
    match config {
        DatabaseConfig::Sqlite { path } => Ok(Box::new(SqliteConnector::open(path)?)),
        DatabaseConfig::Odbc { connection_string } => {
            Ok(Box::new(OdbcConnector::new(connection_string)?))
        }
    }
}
