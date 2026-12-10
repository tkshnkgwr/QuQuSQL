//! 長文テキスト（CLOB / JSON / XML）および BLOB バイナリ表示・編集モーダル。
//!
//! グリッドセルの 16 進ダンプ表示、バイナリファイルのインポート／エクスポート、
//! JSON 整形、テキスト編集ダイアログを提供する。

use crate::state::{GridEditorState, LobEditorState};
use egui::{Align, Color32, Key, RichText};
use ququ_core::CellValue;
use std::fs;

/// 編集グリッドの指定セル内容で長文・LOB 編集ダイアログを開く。
pub(super) fn open_lob_editor_for_cell(
    lob: &mut LobEditorState,
    ge: &GridEditorState,
    logical_row: usize,
    col: usize,
    editable: bool,
) {
    let val = ge.patch.cell_value(&ge.table, logical_row, col);
    let col_meta = &ge.table.columns[col];
    let is_blob = matches!(val, CellValue::Bytes(_))
        || col_meta.data_type.to_ascii_uppercase().contains("BLOB")
        || col_meta.data_type.to_ascii_uppercase().contains("RAW");

    lob.open = true;
    lob.logical_row = logical_row;
    lob.col = col;
    lob.col_name = col_meta.name.to_string();
    lob.editable = editable;
    lob.is_blob = is_blob;
    match val {
        CellValue::Bytes(b) => {
            lob.blob_bytes = b.to_vec();
            lob.text_buffer.clear();
        }
        CellValue::Null => {
            lob.blob_bytes.clear();
            lob.text_buffer.clear();
        }
        other => {
            lob.blob_bytes.clear();
            lob.text_buffer = other.copy_str().into_owned();
        }
    }
}

/// 読み取り専用セルの詳細表示用に LOB ダイアログを開く。
pub(super) fn open_lob_editor_readonly(lob: &mut LobEditorState, col_name: &str, val: &CellValue) {
    lob.open = true;
    lob.logical_row = 0;
    lob.col = 0;
    lob.col_name = col_name.to_string();
    lob.editable = false;
    match val {
        CellValue::Bytes(b) => {
            lob.is_blob = true;
            lob.blob_bytes = b.to_vec();
            lob.text_buffer.clear();
        }
        CellValue::Null => {
            lob.is_blob = false;
            lob.blob_bytes.clear();
            lob.text_buffer = "<NULL>".to_string();
        }
        other => {
            lob.is_blob = false;
            lob.blob_bytes.clear();
            lob.text_buffer = other.copy_str().into_owned();
        }
    }
}

/// 長文テキスト（CLOB / JSON / XML）および BLOB バイナリ編集モーダルを描画する。
pub(super) fn render_lob_editor_dialog(
    ctx: &egui::Context,
    lob: &mut LobEditorState,
    notice: &mut Option<String>,
) -> Option<CellValue> {
    let mut open = lob.open;
    let mut result: Option<CellValue> = None;

    let title = if lob.is_blob {
        format!("BLOB バイナリビューア / 編集: {}", lob.col_name)
    } else {
        format!("長文 / CLOB / JSON エディタ: {}", lob.col_name)
    };

    egui::Window::new(title)
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_size([560.0, 400.0])
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            if lob.is_blob {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("サイズ: {} bytes", lob.blob_bytes.len())).strong(),
                    );
                    if lob.editable
                        && ui.button("ファイルからインポート...").clicked()
                        && let Some(path) = rfd::FileDialog::new().pick_file()
                        && let Ok(bytes) = fs::read(&path)
                    {
                        lob.blob_bytes = bytes;
                        *notice = Some(format!("BLOB を読み込みました: {}", path.display()));
                    }
                    if !lob.blob_bytes.is_empty()
                        && ui.button("ファイルへエクスポート...").clicked()
                        && let Some(path) = rfd::FileDialog::new()
                            .set_file_name(format!("{}.bin", lob.col_name))
                            .save_file()
                    {
                        match fs::write(&path, &lob.blob_bytes) {
                            Ok(()) => {
                                *notice = Some(format!("BLOB を保存しました: {}", path.display()));
                            }
                            Err(e) => {
                                *notice = Some(format!("BLOB 保存に失敗しました: {e}"));
                            }
                        }
                    }
                });
                ui.separator();
                let mut dump = format_hex_dump(&lob.blob_bytes, 4096);
                egui::ScrollArea::both()
                    .id_salt("lob_hex_dump_scroll")
                    .max_height(280.0)
                    .show(ui, |ui| {
                        ui.add(
                            egui::TextEdit::multiline(&mut dump)
                                .code_editor()
                                .desired_width(f32::INFINITY),
                        );
                    });
            } else {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "{} 文字 / {} 行 / {} bytes",
                            lob.text_buffer.chars().count(),
                            lob.text_buffer.lines().count().max(1),
                            lob.text_buffer.len()
                        ))
                        .small()
                        .color(Color32::GRAY),
                    );
                    if lob.editable && ui.small_button("JSON 整形").clicked() {
                        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&lob.text_buffer)
                            && let Ok(pretty) = serde_json::to_string_pretty(&v)
                        {
                            lob.text_buffer = pretty;
                        } else {
                            *notice = Some(
                                "有効な JSON 形式ではないため整形できませんでした。".to_string(),
                            );
                        }
                    }
                    if ui.small_button("コピー").clicked() {
                        ui.ctx().copy_text(lob.text_buffer.clone());
                        *notice = Some("テキストをコピーしました。".to_string());
                    }
                });
                ui.separator();
                egui::ScrollArea::both()
                    .id_salt("lob_text_scroll")
                    .max_height(280.0)
                    .show(ui, |ui| {
                        if lob.editable {
                            ui.add(
                                egui::TextEdit::multiline(&mut lob.text_buffer)
                                    .code_editor()
                                    .desired_width(f32::INFINITY)
                                    .desired_rows(15),
                            );
                        } else {
                            let mut ro = lob.text_buffer.as_str();
                            ui.add(
                                egui::TextEdit::multiline(&mut ro)
                                    .code_editor()
                                    .desired_width(f32::INFINITY)
                                    .desired_rows(15),
                            );
                        }
                    });
            }

            ui.separator();
            ui.horizontal(|ui| {
                if lob.editable {
                    if ui.button("NULL を設定").clicked() {
                        result = Some(CellValue::Null);
                    }
                    if ui.button("適用 (OK)").clicked() {
                        if lob.is_blob {
                            result = Some(CellValue::Bytes(lob.blob_bytes.clone().into()));
                        } else {
                            result = Some(CellValue::Text(lob.text_buffer.as_str().into()));
                        }
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("閉じる").clicked() || ui.input(|i| i.key_pressed(Key::Escape))
                    {
                        lob.open = false;
                    }
                });
            });
        });

    if result.is_some() || !open {
        lob.open = false;
    }
    result
}

/// バイト列を 16 バイト幅の 16 進ダンプ＋ASCII プレビュー文字列へ整形する。
pub fn format_hex_dump(bytes: &[u8], max_bytes: usize) -> String {
    if bytes.is_empty() {
        return "(0 bytes)".to_string();
    }
    use std::fmt::Write as _;
    let limit = bytes.len().min(max_bytes);
    let mut out = String::new();
    for (row_idx, chunk) in bytes[..limit].chunks(16).enumerate() {
        let _ = write!(out, "{:08X}: ", row_idx * 16);
        for i in 0..16 {
            if let Some(&b) = chunk.get(i) {
                let _ = write!(out, "{b:02X} ");
            } else {
                out.push_str("   ");
            }
        }
        out.push('|');
        for &b in chunk {
            if (0x20..=0x7E).contains(&b) {
                out.push(b as char);
            } else {
                out.push('.');
            }
        }
        out.push_str("|\n");
    }
    if bytes.len() > limit {
        let _ = writeln!(out, "... ({} bytes 省略)", bytes.len() - limit);
    }
    out
}
