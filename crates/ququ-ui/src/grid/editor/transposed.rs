//! OSqlGrid 編集グリッドの単票（転置）編集ビュー描画モジュール。

use crate::grid::lob_modal::open_lob_editor_for_cell;
use crate::state::{GridEditorState, GridViewState};
use crate::theme::AppTheme;
use egui::{Align, Color32, RichText, Ui};
use egui_extras::{Column, TableBuilder};
use ququ_core::{CellValue, DisplayRowKind, parse_cell_input};

/// 編集グリッド単票ビューの描画コンテキスト。
pub(super) struct EditorTransposedCtx<'a> {
    pub(super) display_rows: &'a [DisplayRowKind],
    pub(super) can_write_grid: bool,
    pub(super) date_format: &'a str,
    pub(super) theme: &'a AppTheme,
}

/// 編集グリッドの転置表示（単票ビューモード：縦 1 列フォーム直接編集）を描画する。
pub(super) fn render_editor_transposed_view(
    ui: &mut Ui,
    ge: &mut GridEditorState,
    view: &mut GridViewState,
    ctx: EditorTransposedCtx<'_>,
    notice: &mut Option<String>,
) {
    if ctx.display_rows.is_empty() {
        ui.label("表示するレコードがありません（「+ 行追加」で新規行を作成できます）。");
        return;
    }
    view.transposed_row = view.transposed_row.min(ctx.display_rows.len() - 1);
    let disp_r = view.transposed_row;
    let kind = ctx.display_rows[disp_r];
    let (logical_row, is_deleted, is_inserted) = match kind {
        DisplayRowKind::Existing {
            logical_row,
            marked_deleted,
        } => (logical_row, marked_deleted, false),
        DisplayRowKind::Inserted { logical_row } => (logical_row, false, true),
    };
    let row_editable = ctx.can_write_grid
        && (is_inserted || (!is_deleted && ge.table.can_edit_existing_row(logical_row)));

    ui.horizontal(|ui| {
        if ui
            .add_enabled(disp_r > 0, egui::Button::new("◀ 前の行"))
            .clicked()
        {
            view.transposed_row = disp_r.saturating_sub(1);
        }
        let state_tag = if is_deleted {
            " [削除予定]"
        } else if is_inserted {
            " [新規行]"
        } else {
            ""
        };
        ui.label(
            RichText::new(format!(
                "単票編集ビュー: {} / {} 行目{state_tag}",
                disp_r + 1,
                ctx.display_rows.len()
            ))
            .strong(),
        );
        if ui
            .add_enabled(
                disp_r + 1 < ctx.display_rows.len(),
                egui::Button::new("次の行 ▶"),
            )
            .clicked()
        {
            view.transposed_row = (disp_r + 1).min(ctx.display_rows.len() - 1);
        }
    });
    ui.separator();

    let col_count = ge.table.columns.len();
    let mut updates: Vec<(usize, CellValue)> = Vec::new();
    let mut open_lob: Option<(usize, bool)> = None;
    let mut cell_buf = String::with_capacity(64);

    TableBuilder::new(ui)
        .id_salt(("ed_transposed_table", view.layout_version))
        .striped(true)
        .resizable(true)
        .cell_layout(egui::Layout::left_to_right(Align::Center))
        .column(Column::initial(160.0).at_least(80.0).clip(true))
        .column(Column::initial(95.0).at_least(50.0).clip(true))
        .column(Column::remainder().at_least(160.0).clip(true))
        .column(Column::exact(125.0))
        .header(22.0, |mut h| {
            h.col(|ui| {
                ui.strong("カラム名");
            });
            h.col(|ui| {
                ui.strong("型");
            });
            h.col(|ui| {
                ui.strong("値");
            });
            h.col(|ui| {
                ui.strong("操作");
            });
        })
        .body(|body| {
            body.rows(26.0, col_count, |mut row| {
                let col_idx = row.index();
                let col_meta = &ge.table.columns[col_idx];
                let col_ed = row_editable && ge.table.is_col_editable(col_idx);
                let val = ge.patch.cell_value(&ge.table, logical_row, col_idx).clone();
                let is_mod = !is_inserted && ge.patch.is_cell_modified(logical_row, col_idx);

                row.col(|ui| {
                    if is_mod {
                        ui.painter().rect_filled(
                            ui.max_rect(),
                            0.0,
                            Color32::from_rgba_unmultiplied(245, 190, 40, 65),
                        );
                    }
                    let ro = if !ge.table.is_col_editable(col_idx) {
                        " [RO]"
                    } else {
                        ""
                    };
                    ui.strong(format!("{}{ro}", col_meta.name));
                });
                row.col(|ui| {
                    ui.label(
                        RichText::new(col_meta.data_type.as_str())
                            .small()
                            .color(ctx.theme.null_fg),
                    );
                });
                row.col(|ui| {
                    if matches!(val, CellValue::Bytes(_)) {
                        val.write_display_into_with_date_format(&mut cell_buf, ctx.date_format);
                        ui.label(RichText::new(&cell_buf).monospace());
                    } else if col_ed {
                        let mut text = if val.is_null() {
                            String::new()
                        } else {
                            val.copy_str().into_owned()
                        };
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut text)
                                .desired_width(ui.available_width())
                                .hint_text(if val.is_null() { "<NULL>" } else { "" }),
                        );
                        if resp.changed() {
                            updates.push((col_idx, parse_cell_input(&text, col_meta, false)));
                        }
                    } else {
                        val.write_display_into_with_date_format(&mut cell_buf, ctx.date_format);
                        ui.label(RichText::new(&cell_buf).color(ctx.theme.null_fg));
                    }
                });
                row.col(|ui| {
                    if ui
                        .add_enabled(col_ed && !val.is_null(), egui::Button::new("NULL").small())
                        .clicked()
                    {
                        updates.push((col_idx, CellValue::Null));
                    }
                    if ui.small_button("📝詳細/LOB").clicked() {
                        open_lob = Some((col_idx, col_ed));
                    }
                });
            });
        });

    for (col_idx, new_val) in updates {
        ge.patch.set_cell(&ge.table, logical_row, col_idx, new_val);
    }
    if let Some((col_idx, editable)) = open_lob {
        open_lob_editor_for_cell(&mut view.lob_editor, ge, logical_row, col_idx, editable);
    }
    let _ = notice;
}
