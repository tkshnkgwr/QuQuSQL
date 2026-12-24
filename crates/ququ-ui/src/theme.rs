//! アプリ全体の配色テーマ（ライト / ダーク）および環境区分カラー定義モジュール。

use egui::{Color32, Visuals};
use ququ_core::{ConnectionProfile, CustomThemeFile, EnvironmentTier};

/// SQL シンタックスハイライト、エディタ、グリッド、ログで使用する配色セット。
#[derive(Debug, Clone)]
pub struct AppTheme {
    /// ダークテーマかどうか
    pub dark_mode: bool,
    /// エディタ背景色
    pub editor_bg: Color32,
    /// 行番号ガター背景色
    pub editor_gutter_bg: Color32,
    /// 行番号文字色
    pub editor_gutter_fg: Color32,
    /// SQL キーワード文字色
    pub keyword: Color32,
    /// 文字列リテラル文字色
    pub string_lit: Color32,
    /// 数値リテラル文字色
    pub number_lit: Color32,
    /// コメント文字色
    pub comment: Color32,
    /// バインド変数文字色
    pub bind_var: Color32,
    /// 通常識別子文字色
    pub identifier: Color32,
    /// 演算子・記号文字色
    pub operator: Color32,
    /// `<NULL>` や補助テキストの文字色
    pub null_fg: Color32,
    /// ログのタイムスタンプ文字色
    pub log_timestamp: Color32,
    /// ログのエラーメッセージ文字色
    pub log_error: Color32,
    /// グリッドの交互行背景色
    pub grid_stripe: Color32,
    /// グリッド・一覧の選択セル／行背景色
    pub grid_selected_bg: Color32,
    /// スプリッタ（境界ドラッグバー）背景色
    pub splitter_bg: Color32,
}

impl AppTheme {
    /// OSqlEdit 風の視認性重視ライトテーマを返す。
    pub fn light() -> Self {
        Self {
            dark_mode: false,
            editor_bg: Color32::WHITE,
            editor_gutter_bg: Color32::from_rgb(245, 246, 248),
            editor_gutter_fg: Color32::from_rgb(120, 130, 145),
            keyword: Color32::from_rgb(0, 64, 196),
            string_lit: Color32::from_rgb(163, 21, 21),
            number_lit: Color32::from_rgb(9, 134, 88),
            comment: Color32::from_rgb(0, 128, 0),
            bind_var: Color32::from_rgb(152, 0, 160),
            identifier: Color32::from_rgb(24, 24, 24),
            operator: Color32::from_rgb(80, 80, 80),
            null_fg: Color32::from_rgb(145, 150, 160),
            log_timestamp: Color32::from_rgb(0, 128, 0),
            log_error: Color32::from_rgb(200, 20, 30),
            grid_stripe: Color32::from_rgb(248, 250, 252),
            grid_selected_bg: Color32::from_rgb(214, 234, 255),
            splitter_bg: Color32::from_rgb(220, 224, 230),
        }
    }

    /// 夜間作業や暗色環境向けのダークテーマを返す。
    pub fn dark() -> Self {
        Self {
            dark_mode: true,
            editor_bg: Color32::from_rgb(24, 26, 31),
            editor_gutter_bg: Color32::from_rgb(30, 33, 40),
            editor_gutter_fg: Color32::from_rgb(125, 135, 150),
            keyword: Color32::from_rgb(110, 168, 254),
            string_lit: Color32::from_rgb(235, 155, 120),
            number_lit: Color32::from_rgb(145, 210, 145),
            comment: Color32::from_rgb(106, 153, 85),
            bind_var: Color32::from_rgb(215, 145, 240),
            identifier: Color32::from_rgb(228, 232, 240),
            operator: Color32::from_rgb(180, 190, 200),
            null_fg: Color32::from_rgb(130, 136, 148),
            log_timestamp: Color32::from_rgb(110, 190, 110),
            log_error: Color32::from_rgb(255, 115, 115),
            grid_stripe: Color32::from_rgb(32, 35, 42),
            grid_selected_bg: Color32::from_rgb(44, 78, 122),
            splitter_bg: Color32::from_rgb(50, 54, 64),
        }
    }

    /// ダークモードフラグに応じたテーマを返す。
    pub fn for_mode(dark: bool) -> Self {
        if dark { Self::dark() } else { Self::light() }
    }

    /// 外部 TOML テーマ定義（`themes/*.toml`）を既定テーマへ上書き適用して構築する。
    ///
    /// `custom.dark_mode` を基準テーマ（ライトまたはダーク）として採用し、
    /// 指定された色項目だけを上書きする。未指定（`None`）や不正な HEX 文字列の項目は
    /// ベーステーマの色へ安全にフォールバックする。
    pub fn from_custom(custom: &CustomThemeFile) -> Self {
        let mut t = Self::for_mode(custom.dark_mode);
        let apply = |slot: &mut Color32, hex: &Option<String>| {
            if let Some(h) = hex {
                *slot = parse_hex_color(h, *slot);
            }
        };
        apply(&mut t.editor_bg, &custom.editor_bg);
        apply(&mut t.editor_gutter_bg, &custom.editor_gutter_bg);
        apply(&mut t.editor_gutter_fg, &custom.editor_gutter_fg);
        apply(&mut t.keyword, &custom.keyword);
        apply(&mut t.string_lit, &custom.string_lit);
        apply(&mut t.number_lit, &custom.number_lit);
        apply(&mut t.comment, &custom.comment);
        apply(&mut t.bind_var, &custom.bind_var);
        apply(&mut t.operator, &custom.operator);
        apply(&mut t.identifier, &custom.identifier);
        apply(&mut t.null_fg, &custom.null_fg);
        apply(&mut t.grid_selected_bg, &custom.grid_selected_bg);
        t
    }

    /// 外部カスタムテーマが存在すればそれを適用し、なければ既定ライト/ダークを返す。
    ///
    /// 外部テーマファイルが未指定または読込失敗（`None`）の場合でも、
    /// `dark_mode` に応じた標準テーマへ確実にフォールバックする。
    pub fn resolve(dark_mode: bool, custom: Option<&CustomThemeFile>) -> Self {
        match custom {
            Some(c) => Self::from_custom(c),
            None => Self::for_mode(dark_mode),
        }
    }

    /// `egui::Context` のビジュアル設定へテーマを適用する。
    pub fn apply_to_ctx(&self, ctx: &egui::Context) {
        let mut visuals = if self.dark_mode {
            Visuals::dark()
        } else {
            Visuals::light()
        };
        visuals.override_text_color = if self.dark_mode {
            Some(Color32::from_rgb(230, 233, 240))
        } else {
            Some(Color32::from_rgb(24, 24, 24))
        };
        // アプリ全体のタブ表示（selectable_label / selectable_value 等）の角丸をなくす
        visuals.widgets.noninteractive.corner_radius = egui::CornerRadius::ZERO;
        visuals.widgets.inactive.corner_radius = egui::CornerRadius::ZERO;
        visuals.widgets.hovered.corner_radius = egui::CornerRadius::ZERO;
        visuals.widgets.active.corner_radius = egui::CornerRadius::ZERO;
        visuals.widgets.open.corner_radius = egui::CornerRadius::ZERO;
        ctx.set_visuals(visuals);
    }
}

/// 環境区分に対応する識別カラーを返す。
pub fn env_color(env: EnvironmentTier) -> Color32 {
    match env {
        EnvironmentTier::Local => Color32::from_rgb(45, 164, 78),
        EnvironmentTier::Development => Color32::from_rgb(47, 129, 247),
        EnvironmentTier::Staging => Color32::from_rgb(191, 135, 0),
        EnvironmentTier::Production => Color32::from_rgb(209, 36, 47),
    }
}

/// `#RRGGBB` 形式のカラー文字列を `Color32` へ変換する（不正な場合は `fallback`）。
pub fn parse_hex_color(hex: &str, fallback: Color32) -> Color32 {
    let s = hex.trim().trim_start_matches('#');
    if s.len() != 6 || !s.is_ascii() {
        return fallback;
    }
    let Ok(r) = u8::from_str_radix(&s[0..2], 16) else {
        return fallback;
    };
    let Ok(g) = u8::from_str_radix(&s[2..4], 16) else {
        return fallback;
    };
    let Ok(b) = u8::from_str_radix(&s[4..6], 16) else {
        return fallback;
    };
    Color32::from_rgb(r, g, b)
}

/// プロファイルに設定されたアクセントカラー（未設定・不正時は環境デフォルト色）を返す。
pub fn profile_accent_color(profile: &ConnectionProfile) -> Color32 {
    parse_hex_color(&profile.accent_color, env_color(profile.env))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ququ_core::DbType;

    #[test]
    fn parses_hex_color_with_fallback() {
        assert_eq!(
            parse_hex_color("#D1242F", Color32::BLACK),
            Color32::from_rgb(209, 36, 47)
        );
        // `#` なし・前後空白ありも許容する
        assert_eq!(
            parse_hex_color("  00ff10 ", Color32::BLACK),
            Color32::from_rgb(0, 255, 16)
        );
        // 桁数不正・16進外文字は fallback を返す
        assert_eq!(parse_hex_color("invalid", Color32::WHITE), Color32::WHITE);
        assert_eq!(parse_hex_color("#123", Color32::GRAY), Color32::GRAY);
        assert_eq!(parse_hex_color("#GGGGGG", Color32::RED), Color32::RED);
        // UTF-8 で 6 バイトとなる非 ASCII 文字列でもパニックせず fallback を返す
        assert_eq!(parse_hex_color("ああ", Color32::BLUE), Color32::BLUE);
        assert_eq!(parse_hex_color("#ああ", Color32::GREEN), Color32::GREEN);
    }

    #[test]
    fn resolves_custom_theme_with_partial_overrides_and_fallbacks() {
        // custom が None のときは dark_mode に応じた標準テーマを返す
        let light = AppTheme::resolve(false, None);
        assert!(!light.dark_mode);
        assert_eq!(light.editor_bg, Color32::WHITE);

        let dark = AppTheme::resolve(true, None);
        assert!(dark.dark_mode);
        assert_eq!(dark.editor_bg, AppTheme::dark().editor_bg);

        // custom が Some のときは custom.dark_mode を基準に有効 HEX のみ上書きし、
        // None や不正 HEX はベーステーマ色にフォールバックする
        let custom = CustomThemeFile {
            name: "sample".to_string(),
            dark_mode: true,
            editor_bg: Some("#112233".to_string()),
            keyword: Some("not-a-color".to_string()),
            string_lit: Some("#AABBCC".to_string()),
            ..Default::default()
        };
        let resolved = AppTheme::resolve(false, Some(&custom));
        assert!(resolved.dark_mode);
        assert_eq!(resolved.editor_bg, Color32::from_rgb(0x11, 0x22, 0x33));
        assert_eq!(resolved.keyword, dark.keyword);
        assert_eq!(resolved.string_lit, Color32::from_rgb(0xAA, 0xBB, 0xCC));
        assert_eq!(resolved.comment, dark.comment);
    }

    #[test]
    fn profile_accent_color_falls_back_to_env_tier_color() {
        let mut prof = ConnectionProfile::new_template(EnvironmentTier::Production, DbType::Oracle);
        prof.accent_color = String::new();
        assert_eq!(
            profile_accent_color(&prof),
            env_color(EnvironmentTier::Production)
        );

        prof.accent_color = "bad".to_string();
        assert_eq!(
            profile_accent_color(&prof),
            env_color(EnvironmentTier::Production)
        );

        prof.accent_color = "#123456".to_string();
        assert_eq!(
            profile_accent_color(&prof),
            Color32::from_rgb(0x12, 0x34, 0x56)
        );

        // 環境区分ごとに異なる色が割り当てられていること
        let colors = [
            env_color(EnvironmentTier::Local),
            env_color(EnvironmentTier::Development),
            env_color(EnvironmentTier::Staging),
            env_color(EnvironmentTier::Production),
        ];
        for i in 0..colors.len() {
            for j in (i + 1)..colors.len() {
                assert_ne!(colors[i], colors[j]);
            }
        }
    }
}
