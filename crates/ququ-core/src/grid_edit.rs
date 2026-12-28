//! OSqlGrid 向けのセル・行編集モデル、差分パッチ、および選択統計モジュール。
//!
//! DB バックエンドや GUI フレームワークから独立した純粋なデータ構造として、
//! 行識別キー（ROWID / 主キー）、Undo/Redo 可能なパッチ履歴（`GridPatch`）、
//! および選択範囲の即時集計（`SelectionStats`）を提供する。

use std::collections::{BTreeMap, BTreeSet};

use compact_str::CompactString;

use crate::{CellValue, ColumnMeta, ResultSet};

/// 対象データベースの SQL 方言。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SqlDialect {
    /// SQLite 方言（`?1, ?2, ...` バインドおよび `rowid` 識別）。
    Sqlite,
    /// Oracle Database 方言（`:1, :2, ...` バインドおよび `ROWID` 識別）。
    Oracle,
    /// PostgreSQL 方言（`$1, $2, ...` バインドおよび `ctid` / 主キー識別）。
    Postgres,
    /// MySQL / MariaDB 方言（`?` 位置バインド、バッククォート識別子、主キー識別）。
    Mysql,
    /// SQL Server (MSSQL) 方言（`@P1, @P2, ...` バインド、`[...]` 識別子、主キー識別）。
    Mssql,
}

/// グリッド上の既存行・新規行を一意に識別するためのキー。
#[derive(Debug, Clone, PartialEq)]
pub enum RowKey {
    /// SQLite の `rowid` または Oracle の `ROWIDTOCHAR(ROWID)` 文字列。
    RowId(String),
    /// 主キー列名と値のペアによる識別キー。
    PrimaryKey(Vec<(String, CellValue)>),
    /// まだ DB へ INSERT されていない新規行の一時識別子。
    NewRow(u64),
}

/// OSqlGrid で直接編集するためのテーブル読み込み結果。
#[derive(Debug, Clone)]
pub struct EditableTableData {
    /// 接続先 SQL 方言。
    pub dialect: SqlDialect,
    /// スキーマ（オーナー）名。
    pub owner: String,
    /// 対象テーブル名。
    pub table_name: String,
    /// 適用中の WHERE 句（空文字なら未指定）。
    pub where_clause: String,
    /// 適用中の ORDER BY 句（空文字なら未指定）。
    pub order_by: String,
    /// テーブルのカラム定義メタデータ。
    pub columns: Vec<ColumnMeta>,
    /// 各列が編集可能かどうか（仮想列・更新不可ビュー列は `false`、空の場合は全列編集可能とみなす）。
    pub col_editable: Vec<bool>,
    /// 各既存行の識別キー（ビュー等で取得不可の行は `None`）。
    pub row_keys: Vec<Option<RowKey>>,
    /// 取得したセルデータの本体。
    pub result: ResultSet,
}

impl EditableTableData {
    /// 既存の DB 行がすべて編集可能な識別キー（ROWID 等）を持っているかを返す。
    pub fn all_rows_editable(&self) -> bool {
        !self.columns.is_empty() && self.row_keys.iter().all(Option::is_some)
    }

    /// 指定した既存行が UPDATE / DELETE 用の識別キーを持っているかを返す。
    pub fn can_edit_existing_row(&self, row: usize) -> bool {
        self.row_keys.get(row).is_some_and(Option::is_some)
    }

    /// 指定した列インデックスが編集可能（仮想列・更新不可ビュー列でない）かを返す。
    pub fn is_col_editable(&self, col: usize) -> bool {
        if self.col_editable.is_empty() {
            col < self.columns.len()
        } else {
            self.col_editable.get(col).copied().unwrap_or(false)
        }
    }
}

/// パラメータ化された 1 件の DML 実行命令。
#[derive(Debug, Clone, PartialEq)]
pub struct ParameterizedDml {
    /// バインドプレースホルダ付きの実行 SQL 文。
    pub sql: String,
    /// バインドパラメータ値の配列。
    pub params: Vec<CellValue>,
    /// 確認ダイアログ表示用のリテラル展開済みプレビュー SQL（実行には使用しない）。
    pub preview_sql: String,
    /// 影響行数が厳密に 1 行であることを検証するか（UPDATE / DELETE で `true`）。
    pub expect_one_row: bool,
}

/// グリッド上で記録される単一または複合の編集操作（Undo/Redo 用）。
#[derive(Debug, Clone, PartialEq)]
pub enum GridEditOp {
    /// 既存行または新規行の単一セル値変更。
    UpdateCell {
        /// 論理行インデックス（`0..base_row_count` は既存行、それ以降は新規行スロット）。
        row: usize,
        /// 列インデックス。
        col: usize,
        /// 変更前のセル値。
        old_val: CellValue,
        /// 変更後のセル値。
        new_val: CellValue,
    },
    /// 新規行の追加（または追加スロットの有効化）。
    InsertRow {
        /// 新規行スロットに対応する論理行インデックス。
        row: usize,
        /// 初期セル値配列。
        values: Vec<CellValue>,
    },
    /// 新規行スロットの表示無効化（未反映の新規行を削除した操作）。
    DeactivateInsertedRow {
        /// 論理行インデックス。
        row: usize,
    },
    /// 既存行に対する削除マークのトグル。
    ToggleDeleteRow {
        /// 既存行の論理行インデックス。
        row: usize,
        /// 操作前に削除マークが付いていたか。
        deleted_before: bool,
    },
    /// 複数セル貼付や複数行削除などを 1 ステップとして扱う複合操作。
    Batch(Vec<GridEditOp>),
}

/// 新規追加行の内部スロット。
#[derive(Debug, Clone, PartialEq)]
pub struct InsertedRowSlot {
    /// この行の各列の現在値。
    pub values: Vec<CellValue>,
    /// グリッド上および INSERT 対象として有効かどうか（Undo 整合性のため論理保持する）。
    pub active: bool,
}

/// グリッド上の表示行と論理行のマッピング種別。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayRowKind {
    /// DB から取得した既存行（`logical_row` は `0..base_row_count`）。
    Existing {
        /// `EditableTableData::result` 内の行インデックス。
        logical_row: usize,
        /// 削除マークが付与されているか。
        marked_deleted: bool,
    },
    /// 未反映の新規追加行（`logical_row` は `base_row_count + slot_idx`）。
    Inserted {
        /// パッチ内の論理行インデックス。
        logical_row: usize,
    },
}

/// テーブル全体に対する未反映の変更差分と Undo/Redo 履歴。
///
/// # 論理行番号体系
/// - `0..base_row_count`: DB から読み込んだ既存行（変更セルは `cell_edits`、削除予約は `deleted_rows` で保持）。
/// - `base_row_count..`: [`GridPatch::insert_row`] 等で追加された新規行スロット。
///
/// 新規行を削除（[`GridPatch::toggle_delete_row`]）しても `inserted_rows` から物理削除せず
/// `active = false` のまま保持することで、後続の新規行の `logical_row` がずれるのを防ぎ、
/// Undo / Redo 操作の整合性を保ちます。
///
/// # 使用例
///
/// ```
/// use ququ_core::{
///     CellValue, ColumnMeta, EditableTableData, GridPatch, ResultSet, RowKey, SqlDialect,
/// };
///
/// let cols = vec![ColumnMeta {
///     name: "NAME".into(),
///     data_type: "TEXT".into(),
///     nullable: true,
/// }];
/// let mut rs = ResultSet::with_columns(cols.clone());
/// rs.push_row(vec![CellValue::Text("Alice".into())]);
///
/// let table = EditableTableData {
///     dialect: SqlDialect::Sqlite,
///     owner: "main".into(),
///     table_name: "USERS".into(),
///     where_clause: String::new(),
///     order_by: String::new(),
///     columns: cols,
///     col_editable: vec![true],
///     row_keys: vec![Some(RowKey::RowId("1".into()))],
///     result: rs,
/// };
///
/// let mut patch = GridPatch::new(1, 1);
/// assert!(patch.set_cell(&table, 0, 0, CellValue::Text("Bob".into())));
/// assert_eq!(patch.modified_existing_row_count(), 1);
/// assert!(patch.undo(&table));
/// assert!(!patch.has_changes());
/// ```
#[derive(Debug, Clone)]
pub struct GridPatch {
    /// 読み込んだ時点の既存行数。
    base_row_count: usize,
    /// 列数。
    col_count: usize,
    /// 既存行の編集済みセル（元データと異なるセルのみ保持）。
    cell_edits: BTreeMap<(usize, usize), CellValue>,
    /// 削除マークされた既存行インデックスの集合。
    deleted_rows: BTreeSet<usize>,
    /// 追加された新規行スロット一覧。
    inserted_rows: Vec<InsertedRowSlot>,
    /// Undo スタック。
    undo_stack: Vec<GridEditOp>,
    /// Redo スタック。
    redo_stack: Vec<GridEditOp>,
}

impl GridPatch {
    /// 指定された既存行数・列数に対応する空の差分パッチを作成する。
    pub fn new(base_row_count: usize, col_count: usize) -> Self {
        Self {
            base_row_count,
            col_count,
            cell_edits: BTreeMap::new(),
            deleted_rows: BTreeSet::new(),
            inserted_rows: Vec::new(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    /// 未反映の変更（セル変更・削除マーク・有効な新規追加行）が 1 件以上あるかを返す。
    pub fn has_changes(&self) -> bool {
        !self.cell_edits.is_empty()
            || !self.deleted_rows.is_empty()
            || self.inserted_rows.iter().any(|slot| slot.active)
    }

    /// 変更された既存行の行数（同じ行で複数列を変更しても 1 行として数える）を返す。
    pub fn modified_existing_row_count(&self) -> usize {
        self.cell_edits
            .keys()
            .map(|(r, _)| *r)
            .filter(|r| !self.deleted_rows.contains(r))
            .collect::<BTreeSet<_>>()
            .len()
    }

    /// 削除マークされた既存行の件数を返す。
    pub fn deleted_row_count(&self) -> usize {
        self.deleted_rows.len()
    }

    /// 有効な新規追加行の件数を返す。
    pub fn inserted_row_count(&self) -> usize {
        self.inserted_rows.iter().filter(|s| s.active).count()
    }

    /// Undo 可能かを返す。
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    /// Redo 可能かを返す。
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// 読み込んだ時点の既存行数を返す。
    pub fn base_row_count(&self) -> usize {
        self.base_row_count
    }

    /// 現在のグリッドに表示すべき全行のメタ情報一覧を返す。
    pub fn display_rows(&self) -> Vec<DisplayRowKind> {
        let mut rows = Vec::with_capacity(self.base_row_count + self.inserted_rows.len());
        for r in 0..self.base_row_count {
            rows.push(DisplayRowKind::Existing {
                logical_row: r,
                marked_deleted: self.deleted_rows.contains(&r),
            });
        }
        for (idx, slot) in self.inserted_rows.iter().enumerate() {
            if slot.active {
                rows.push(DisplayRowKind::Inserted {
                    logical_row: self.base_row_count + idx,
                });
            }
        }
        rows
    }

    /// 指定した論理行・列の現在表示すべきセル値を返す。
    pub fn cell_value<'a>(
        &'a self,
        table: &'a EditableTableData,
        logical_row: usize,
        col: usize,
    ) -> &'a CellValue {
        if logical_row < self.base_row_count {
            if let Some(edited) = self.cell_edits.get(&(logical_row, col)) {
                return edited;
            }
            return table
                .result
                .get(logical_row, col)
                .unwrap_or(&CellValue::Null);
        }
        let slot_idx = logical_row - self.base_row_count;
        self.inserted_rows
            .get(slot_idx)
            .and_then(|s| s.values.get(col))
            .unwrap_or(&CellValue::Null)
    }

    /// 指定セルが元データから変更されているかを返す。
    pub fn is_cell_modified(&self, logical_row: usize, col: usize) -> bool {
        logical_row < self.base_row_count && self.cell_edits.contains_key(&(logical_row, col))
    }

    /// 指定した既存行が削除マークされているかを返す。
    pub fn is_row_deleted(&self, logical_row: usize) -> bool {
        logical_row < self.base_row_count && self.deleted_rows.contains(&logical_row)
    }

    /// 既存行ごとの「変更された列番号と新値」の一覧を返す（最小列 UPDATE 生成用）。
    pub fn modified_cells_by_row(&self) -> BTreeMap<usize, Vec<(usize, CellValue)>> {
        let mut grouped: BTreeMap<usize, Vec<(usize, CellValue)>> = BTreeMap::new();
        for (&(row, col), val) in &self.cell_edits {
            if self.deleted_rows.contains(&row) {
                continue;
            }
            grouped.entry(row).or_default().push((col, val.clone()));
        }
        grouped
    }

    /// 削除マークされた既存行の論理行番号一覧を返す。
    pub fn deleted_rows(&self) -> &BTreeSet<usize> {
        &self.deleted_rows
    }

    /// 有効な新規追加行の値配列一覧（スロット昇順）を返す。
    pub fn active_inserted_rows(&self) -> Vec<&[CellValue]> {
        self.inserted_rows
            .iter()
            .filter(|s| s.active)
            .map(|s| s.values.as_slice())
            .collect()
    }

    /// 単一セルを更新し、Undo 履歴へ積む。値に変化がないか列が範囲外の場合は `false` を返して何もしない。
    ///
    /// 新しい編集が確定した時点で Redo スタックはクリアされます。
    pub fn set_cell(
        &mut self,
        table: &EditableTableData,
        logical_row: usize,
        col: usize,
        new_val: CellValue,
    ) -> bool {
        if col >= self.col_count {
            return false;
        }
        let old_val = self.cell_value(table, logical_row, col).clone();
        if old_val == new_val {
            return false;
        }
        let op = GridEditOp::UpdateCell {
            row: logical_row,
            col,
            old_val,
            new_val,
        };
        self.apply_op(table, &op, true);
        self.undo_stack.push(op);
        self.redo_stack.clear();
        true
    }

    /// 複数の編集操作を 1 ステップの Undo 単位として一括適用する。
    ///
    /// 矩形貼り付けや複数行削除などで使用し、`ops` が空の場合は `false` を返します。
    pub fn apply_batch(&mut self, table: &EditableTableData, ops: Vec<GridEditOp>) -> bool {
        if ops.is_empty() {
            return false;
        }
        let batch = GridEditOp::Batch(ops);
        self.apply_op(table, &batch, true);
        self.undo_stack.push(batch);
        self.redo_stack.clear();
        true
    }

    /// 末尾に空（全列 `NULL`）または指定値の新規行を追加し、新しい論理行番号を返す。
    ///
    /// 指定された `initial_values` が列数に満たない場合は `NULL` で埋め、超過分は切り詰めます。
    pub fn insert_row(
        &mut self,
        table: &EditableTableData,
        initial_values: Option<Vec<CellValue>>,
    ) -> usize {
        let mut values = initial_values.unwrap_or_else(|| vec![CellValue::Null; self.col_count]);
        values.resize(self.col_count, CellValue::Null);
        let row = self.base_row_count + self.inserted_rows.len();
        let op = GridEditOp::InsertRow { row, values };
        self.apply_op(table, &op, true);
        self.undo_stack.push(op);
        self.redo_stack.clear();
        row
    }

    /// 指定した論理行を複製して末尾に新規行として追加し、新しい論理行番号を返す。
    pub fn duplicate_row(&mut self, table: &EditableTableData, source_logical_row: usize) -> usize {
        let values = (0..self.col_count)
            .map(|c| {
                if table.is_col_editable(c) {
                    self.cell_value(table, source_logical_row, c).clone()
                } else {
                    CellValue::Null
                }
            })
            .collect();
        self.insert_row(table, Some(values))
    }

    /// 指定した論理行に対して削除マークトグル（既存行）または削除（新規行）を行う。
    pub fn toggle_delete_row(&mut self, table: &EditableTableData, logical_row: usize) -> bool {
        if logical_row < self.base_row_count {
            let deleted_before = self.deleted_rows.contains(&logical_row);
            let op = GridEditOp::ToggleDeleteRow {
                row: logical_row,
                deleted_before,
            };
            self.apply_op(table, &op, true);
            self.undo_stack.push(op);
            self.redo_stack.clear();
            true
        } else {
            let slot_idx = logical_row - self.base_row_count;
            if let Some(slot) = self.inserted_rows.get(slot_idx)
                && slot.active
            {
                let op = GridEditOp::DeactivateInsertedRow { row: logical_row };
                self.apply_op(table, &op, true);
                self.undo_stack.push(op);
                self.redo_stack.clear();
                return true;
            }
            false
        }
    }

    /// 最後の編集操作を 1 ステップ取り消す（Undo）。
    pub fn undo(&mut self, table: &EditableTableData) -> bool {
        let Some(op) = self.undo_stack.pop() else {
            return false;
        };
        self.apply_op(table, &op, false);
        self.redo_stack.push(op);
        true
    }

    /// 取り消した操作を 1 ステップやり直す（Redo）。
    pub fn redo(&mut self, table: &EditableTableData) -> bool {
        let Some(op) = self.redo_stack.pop() else {
            return false;
        };
        self.apply_op(table, &op, true);
        self.undo_stack.push(op);
        true
    }

    /// すべての未反映変更と Undo/Redo 履歴を破棄する。
    pub fn clear(&mut self) {
        self.cell_edits.clear();
        self.deleted_rows.clear();
        self.inserted_rows.clear();
        self.undo_stack.clear();
        self.redo_stack.clear();
    }

    /// 操作を正方向（`forward = true`）または逆方向（`forward = false`）に適用する内部関数。
    fn apply_op(&mut self, table: &EditableTableData, op: &GridEditOp, forward: bool) {
        match op {
            GridEditOp::UpdateCell {
                row,
                col,
                old_val,
                new_val,
            } => {
                let target = if forward { new_val } else { old_val };
                if *row < self.base_row_count {
                    // 既存行では元の結果セットと一致する値に戻った時点で差分マップから削除し、
                    // 「変更あり」ハイライトや不要な UPDATE 生成を防ぐ。
                    let orig = table.result.get(*row, *col).unwrap_or(&CellValue::Null);
                    if target == orig {
                        self.cell_edits.remove(&(*row, *col));
                    } else {
                        self.cell_edits.insert((*row, *col), target.clone());
                    }
                } else {
                    let Some(slot_idx) = row.checked_sub(self.base_row_count) else {
                        return;
                    };
                    if let Some(slot) = self.inserted_rows.get_mut(slot_idx)
                        && *col < slot.values.len()
                    {
                        slot.values[*col] = target.clone();
                    }
                }
            }
            GridEditOp::InsertRow { row, values } => {
                let Some(slot_idx) = row.checked_sub(self.base_row_count) else {
                    return;
                };
                if forward {
                    if slot_idx < self.inserted_rows.len() {
                        // Redo 時など既存スロットを再利用する場合はアクティブ状態と値を復元する
                        self.inserted_rows[slot_idx].active = true;
                        self.inserted_rows[slot_idx].values = values.clone();
                    } else {
                        while self.inserted_rows.len() < slot_idx {
                            self.inserted_rows.push(InsertedRowSlot {
                                values: vec![CellValue::Null; self.col_count],
                                active: false,
                            });
                        }
                        self.inserted_rows.push(InsertedRowSlot {
                            values: values.clone(),
                            active: true,
                        });
                    }
                } else if let Some(slot) = self.inserted_rows.get_mut(slot_idx) {
                    // 論理行インデックスの不変性を保つため、物理削除せず非アクティブ化する
                    slot.active = false;
                }
            }
            GridEditOp::DeactivateInsertedRow { row } => {
                let Some(slot_idx) = row.checked_sub(self.base_row_count) else {
                    return;
                };
                if let Some(slot) = self.inserted_rows.get_mut(slot_idx) {
                    slot.active = !forward;
                }
            }
            GridEditOp::ToggleDeleteRow {
                row,
                deleted_before,
            } => {
                let should_delete = if forward {
                    !deleted_before
                } else {
                    *deleted_before
                };
                if should_delete {
                    self.deleted_rows.insert(*row);
                } else {
                    self.deleted_rows.remove(row);
                }
            }
            GridEditOp::Batch(ops) => {
                if forward {
                    for sub in ops {
                        self.apply_op(table, sub, true);
                    }
                } else {
                    // Undo 時は副作用を正しく巻き戻すため必ず逆順で適用する
                    for sub in ops.iter().rev() {
                        self.apply_op(table, sub, false);
                    }
                }
            }
        }
    }
}

/// グリッドの選択範囲に対するリアルタイム集計結果。
#[derive(Debug, Clone, PartialEq)]
pub struct SelectionStats {
    /// 選択されたセル総数。
    pub cell_count: usize,
    /// NULL 以外のセル数。
    pub non_null_count: usize,
    /// 数値として解釈できたセル数。
    pub numeric_count: usize,
    /// 数値セルの合計値。
    pub sum: f64,
    /// 数値セルの平均値（数値セルがある場合のみ `Some`）。
    pub avg: Option<f64>,
    /// 数値セルの最小値（数値セルがある場合のみ `Some`）。
    pub min: Option<f64>,
    /// 数値セルの最大値（数値セルがある場合のみ `Some`）。
    pub max: Option<f64>,
}

/// セル配列（行×列のイテレータ等）から選択範囲の統計情報を計算する。
///
/// # 引数
/// - `cells`: 選択範囲に含まれる [`CellValue`] 参照のイテレータ
///
/// # 戻り値
/// 件数・非 NULL 数・数値セルの合計/平均/最小/最大をまとめた [`SelectionStats`]。
/// 有限数値セルが 0 件の場合、`avg`・`min`・`max` は `None` になります。
///
/// # 使用例
///
/// ```
/// use ququ_core::{CellValue, compute_selection_stats};
///
/// let cells = [CellValue::Int(10), CellValue::Int(20), CellValue::Null];
/// let stats = compute_selection_stats(cells.iter());
/// assert_eq!(stats.cell_count, 3);
/// assert_eq!(stats.non_null_count, 2);
/// assert_eq!(stats.avg, Some(15.0));
/// ```
pub fn compute_selection_stats<'a, I>(cells: I) -> SelectionStats
where
    I: IntoIterator<Item = &'a CellValue>,
{
    let mut cell_count = 0usize;
    let mut non_null_count = 0usize;
    let mut numeric_count = 0usize;
    let mut sum = 0.0f64;
    let mut min: Option<f64> = None;
    let mut max: Option<f64> = None;

    for cell in cells {
        cell_count += 1;
        if !matches!(cell, CellValue::Null) {
            non_null_count += 1;
        }
        if let Some(val) = cell_as_f64(cell) {
            numeric_count += 1;
            sum += val;
            min = Some(match min {
                Some(cur) => cur.min(val),
                None => val,
            });
            max = Some(match max {
                Some(cur) => cur.max(val),
                None => val,
            });
        }
    }

    let avg = if numeric_count > 0 {
        Some(sum / numeric_count as f64)
    } else {
        None
    };

    SelectionStats {
        cell_count,
        non_null_count,
        numeric_count,
        sum,
        avg,
        min,
        max,
    }
}

/// `CellValue` を統計計算用の有限な `f64` に変換する。
fn cell_as_f64(cell: &CellValue) -> Option<f64> {
    match cell {
        CellValue::Int(n) => Some(*n as f64),
        CellValue::Float(f) if f.is_finite() => Some(*f),
        CellValue::Decimal(s) => s.trim().parse::<f64>().ok().filter(|v| v.is_finite()),
        _ => None,
    }
}

/// カラム型文字列が数値型かどうかを判定する。
fn is_numeric_data_type(data_type: &str) -> bool {
    let upper = data_type.to_ascii_uppercase();
    upper.contains("INT")
        || upper.contains("NUM")
        || upper.contains("DEC")
        || upper.contains("REAL")
        || upper.contains("FLOAT")
        || upper.contains("DOUBLE")
}

/// ユーザーがインラインエディタやペーストで入力した文字列を、列定義に応じて [`CellValue`] に変換する。
///
/// # 引数
/// - `raw`: ユーザー入力文字列
/// - `col_meta`: 対象列のメタデータ（データ型判定に使用）
/// - `treat_empty_as_null`: 空文字列 `""` を [`CellValue::Null`] として扱うかどうか
///
/// # 戻り値
/// 変換された [`CellValue`]。数値型カラムでは `Int` または精度維持のため `Decimal` を優先し、
/// 数値として解釈できない文字列はそのまま `Text` として保持します。
///
/// # 使用例
///
/// ```
/// use ququ_core::{CellValue, ColumnMeta, parse_cell_input};
///
/// let num_col = ColumnMeta {
///     name: "AMOUNT".into(),
///     data_type: "NUMBER".into(),
///     nullable: true,
/// };
/// assert_eq!(parse_cell_input("123", &num_col, true), CellValue::Int(123));
/// assert_eq!(parse_cell_input("12.345", &num_col, true), CellValue::Decimal("12.345".into()));
/// assert_eq!(parse_cell_input("", &num_col, true), CellValue::Null);
/// ```
pub fn parse_cell_input(raw: &str, col_meta: &ColumnMeta, treat_empty_as_null: bool) -> CellValue {
    if treat_empty_as_null && raw.is_empty() {
        return CellValue::Null;
    }
    if is_numeric_data_type(&col_meta.data_type) {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return CellValue::Null;
        }
        if let Ok(n) = trimmed.parse::<i64>() {
            return CellValue::Int(n);
        }
        if let Ok(f) = trimmed.parse::<f64>()
            && f.is_finite()
        {
            return CellValue::Decimal(CompactString::new(trimmed));
        }
    }
    CellValue::Text(CompactString::new(raw))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_table() -> EditableTableData {
        let cols = vec![
            ColumnMeta {
                name: "ID".into(),
                data_type: "INTEGER".into(),
                nullable: false,
            },
            ColumnMeta {
                name: "NAME".into(),
                data_type: "TEXT".into(),
                nullable: true,
            },
        ];
        let mut rs = ResultSet::with_columns(cols.clone());
        rs.push_row(vec![CellValue::Int(1), CellValue::Text("Alice".into())]);
        rs.push_row(vec![CellValue::Int(2), CellValue::Text("Bob".into())]);
        EditableTableData {
            dialect: SqlDialect::Sqlite,
            owner: "main".to_string(),
            table_name: "USERS".to_string(),
            where_clause: String::new(),
            order_by: String::new(),
            columns: cols,
            col_editable: vec![true, true],
            row_keys: vec![
                Some(RowKey::RowId("1".to_string())),
                Some(RowKey::RowId("2".to_string())),
            ],
            result: rs,
        }
    }

    #[test]
    fn grid_patch_undo_redo_and_revert_to_original() {
        let table = sample_table();
        let mut patch = GridPatch::new(2, 2);
        assert!(!patch.has_changes());

        assert!(patch.set_cell(&table, 0, 1, CellValue::Text("Alice2".into())));
        assert!(patch.has_changes());
        assert_eq!(patch.modified_existing_row_count(), 1);
        assert_eq!(
            patch.cell_value(&table, 0, 1),
            &CellValue::Text("Alice2".into())
        );

        // 元の値に戻すと変更差分が消える
        assert!(patch.set_cell(&table, 0, 1, CellValue::Text("Alice".into())));
        assert!(!patch.has_changes());

        // Undo で "Alice2" に戻り、さらに Undo で元に戻る
        assert!(patch.undo(&table));
        assert_eq!(
            patch.cell_value(&table, 0, 1),
            &CellValue::Text("Alice2".into())
        );
        assert!(patch.undo(&table));
        assert!(!patch.has_changes());

        // Redo で "Alice2"
        assert!(patch.redo(&table));
        assert_eq!(
            patch.cell_value(&table, 0, 1),
            &CellValue::Text("Alice2".into())
        );
    }

    #[test]
    fn grid_patch_insert_duplicate_delete_and_undo() {
        let table = sample_table();
        let mut patch = GridPatch::new(2, 2);

        let new_row = patch.duplicate_row(&table, 1);
        assert_eq!(new_row, 2);
        assert_eq!(patch.inserted_row_count(), 1);
        assert_eq!(patch.cell_value(&table, 2, 0), &CellValue::Int(2));
        assert_eq!(
            patch.cell_value(&table, 2, 1),
            &CellValue::Text("Bob".into())
        );

        // 新規行をさらに編集してから削除 -> Undo で復帰すること
        assert!(patch.set_cell(&table, new_row, 1, CellValue::Text("BobCopy".into())));
        assert!(patch.toggle_delete_row(&table, new_row));
        assert_eq!(patch.inserted_row_count(), 0);
        assert_eq!(patch.display_rows().len(), 2);

        assert!(patch.undo(&table));
        assert_eq!(patch.inserted_row_count(), 1);
        assert_eq!(
            patch.cell_value(&table, new_row, 1),
            &CellValue::Text("BobCopy".into())
        );

        // 既存行の削除マーク
        assert!(patch.toggle_delete_row(&table, 0));
        assert!(patch.is_row_deleted(0));
        assert_eq!(patch.deleted_row_count(), 1);
        assert!(patch.undo(&table));
        assert!(!patch.is_row_deleted(0));
    }

    #[test]
    fn selection_stats_calculates_numeric_aggregates() {
        let cells = [
            CellValue::Int(10),
            CellValue::Float(20.5),
            CellValue::Decimal("9.5".into()),
            CellValue::Text("abc".into()),
            CellValue::Null,
        ];
        let stats = compute_selection_stats(cells.iter());
        assert_eq!(stats.cell_count, 5);
        assert_eq!(stats.non_null_count, 4);
        assert_eq!(stats.numeric_count, 3);
        assert!((stats.sum - 40.0).abs() < 1e-9);
        assert!((stats.avg.unwrap() - (40.0 / 3.0)).abs() < 1e-9);
        assert_eq!(stats.min, Some(9.5));
        assert_eq!(stats.max, Some(20.5));
    }

    #[test]
    fn batch_operations_undo_redo_and_deleted_row_excludes_updates() {
        let table = sample_table();
        let mut patch = GridPatch::new(2, 2);

        // バッチで同じセルを 2 回更新し、Undo 時に逆順で元の値へ戻ることを確認
        let ops = vec![
            GridEditOp::UpdateCell {
                row: 0,
                col: 1,
                old_val: CellValue::Text("Alice".into()),
                new_val: CellValue::Text("Step1".into()),
            },
            GridEditOp::UpdateCell {
                row: 0,
                col: 1,
                old_val: CellValue::Text("Step1".into()),
                new_val: CellValue::Text("Step2".into()),
            },
        ];
        assert!(patch.apply_batch(&table, ops));
        assert!(!patch.apply_batch(&table, vec![]));
        assert_eq!(
            patch.cell_value(&table, 0, 1),
            &CellValue::Text("Step2".into())
        );

        assert!(patch.undo(&table));
        assert_eq!(
            patch.cell_value(&table, 0, 1),
            &CellValue::Text("Alice".into())
        );
        assert!(!patch.has_changes());

        assert!(patch.redo(&table));
        assert_eq!(
            patch.cell_value(&table, 0, 1),
            &CellValue::Text("Step2".into())
        );

        // 削除マークした行は modified_existing_row_count / modified_cells_by_row から除外される
        assert!(patch.toggle_delete_row(&table, 0));
        assert_eq!(patch.modified_existing_row_count(), 0);
        assert!(patch.modified_cells_by_row().is_empty());

        // 新規編集を行うと redo_stack がクリアされ、clear() で全て初期化される
        assert!(patch.undo(&table));
        assert!(patch.can_redo());
        assert!(patch.set_cell(&table, 1, 1, CellValue::Text("Bob2".into())));
        assert!(!patch.can_redo());

        patch.clear();
        assert!(!patch.has_changes());
        assert!(!patch.can_undo());
        assert!(!patch.can_redo());
    }

    #[test]
    fn parse_cell_input_and_selection_stats_edge_cases() {
        let num_col = ColumnMeta {
            name: "PRICE".into(),
            data_type: "NUMBER(10,2)".into(),
            nullable: true,
        };
        let text_col = ColumnMeta {
            name: "MEMO".into(),
            data_type: "VARCHAR2(100)".into(),
            nullable: true,
        };

        assert_eq!(parse_cell_input("", &text_col, true), CellValue::Null);
        assert_eq!(
            parse_cell_input("", &text_col, false),
            CellValue::Text("".into())
        );
        assert_eq!(parse_cell_input("  ", &num_col, false), CellValue::Null);
        assert_eq!(
            parse_cell_input(" -42 ", &num_col, true),
            CellValue::Int(-42)
        );
        assert_eq!(
            parse_cell_input("3.14159", &num_col, true),
            CellValue::Decimal("3.14159".into())
        );
        assert_eq!(
            parse_cell_input("NaN", &num_col, true),
            CellValue::Text("NaN".into())
        );

        // 空配列や NaN / Infinity のみを含むケース
        let empty_stats = compute_selection_stats([].iter());
        assert_eq!(empty_stats.cell_count, 0);
        assert_eq!(empty_stats.avg, None);

        let non_finite = [
            CellValue::Float(f64::NAN),
            CellValue::Float(f64::INFINITY),
            CellValue::Decimal("inf".into()),
        ];
        let nf_stats = compute_selection_stats(non_finite.iter());
        assert_eq!(nf_stats.cell_count, 3);
        assert_eq!(nf_stats.numeric_count, 0);
        assert_eq!(nf_stats.avg, None);

        let mut tbl = sample_table();
        assert!(tbl.all_rows_editable());
        assert!(tbl.can_edit_existing_row(1));
        assert!(!tbl.can_edit_existing_row(2));
        tbl.col_editable = vec![false, true];
        assert!(!tbl.is_col_editable(0));
        assert!(tbl.is_col_editable(1));
        assert!(!tbl.is_col_editable(2));
    }
}
