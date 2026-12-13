use std::{env, error::Error, fs, io, path::PathBuf};

use ratatui::style::Color as UiColor;

use crate::AnnotationColor;

#[derive(Clone, Debug)]
pub(crate) struct Theme {
    pub(crate) foreground: UiColor,
    pub(crate) background: UiColor,
    pub(crate) border: UiColor,
    pub(crate) title: UiColor,
    pub(crate) status: UiColor,
    pub(crate) selection_foreground: UiColor,
    pub(crate) selection_background: UiColor,
    pub(crate) light_square: UiColor,
    pub(crate) dark_square: UiColor,
    pub(crate) white_piece: UiColor,
    pub(crate) black_piece: UiColor,
    pub(crate) annotation_green: UiColor,
    pub(crate) annotation_red: UiColor,
    pub(crate) annotation_yellow: UiColor,
    pub(crate) annotation_blue: UiColor,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            foreground: UiColor::Reset,
            background: UiColor::Reset,
            border: UiColor::Reset,
            title: UiColor::Reset,
            status: UiColor::Reset,
            selection_foreground: UiColor::Reset,
            selection_background: UiColor::Reset,
            light_square: UiColor::Indexed(6),
            dark_square: UiColor::Indexed(4),
            white_piece: UiColor::Indexed(15),
            black_piece: UiColor::Indexed(0),
            annotation_green: UiColor::Indexed(2),
            annotation_red: UiColor::Indexed(1),
            annotation_yellow: UiColor::Indexed(3),
            annotation_blue: UiColor::Indexed(4),
        }
    }
}

impl Theme {
    pub(crate) fn parse(text: &str) -> Result<Self, String> {
        let mut theme = Self::default();
        for (index, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (key, value) = line
                .split_once('=')
                .ok_or_else(|| format!("línea {}: se esperaba clave=valor", index + 1))?;
            let value = value.trim();
            let invalid = || {
                format!(
                    "línea {}: usa un índice ANSI de 0 a 255, #RRGGBB o default",
                    index + 1
                )
            };
            let color = if value == "default" {
                UiColor::Reset
            } else if let Some(hex) = value.strip_prefix('#') {
                if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(invalid());
                }
                let rgb = u32::from_str_radix(hex, 16).map_err(|_| invalid())?;
                UiColor::Rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
            } else {
                UiColor::Indexed(value.parse::<u8>().map_err(|_| invalid())?)
            };
            let target = match key.trim() {
                "foreground" => &mut theme.foreground,
                "background" => &mut theme.background,
                "border" => &mut theme.border,
                "title" => &mut theme.title,
                "status" => &mut theme.status,
                "selection_foreground" => &mut theme.selection_foreground,
                "selection_background" => &mut theme.selection_background,
                "light_square" => &mut theme.light_square,
                "dark_square" => &mut theme.dark_square,
                "white_piece" => &mut theme.white_piece,
                "black_piece" => &mut theme.black_piece,
                "annotation_green" => &mut theme.annotation_green,
                "annotation_red" => &mut theme.annotation_red,
                "annotation_yellow" => &mut theme.annotation_yellow,
                "annotation_blue" => &mut theme.annotation_blue,
                _ => {
                    return Err(format!(
                        "línea {}: color desconocido: {}",
                        index + 1,
                        key.trim()
                    ));
                }
            };
            *target = color;
        }
        Ok(theme)
    }

    pub(crate) fn annotation(&self, color: AnnotationColor) -> UiColor {
        match color {
            AnnotationColor::Green => self.annotation_green,
            AnnotationColor::Red => self.annotation_red,
            AnnotationColor::Yellow => self.annotation_yellow,
            AnnotationColor::Blue => self.annotation_blue,
        }
    }
}

pub(crate) fn load_theme() -> Result<Theme, Box<dyn Error>> {
    let base = env::var_os("XDG_CONFIG_HOME")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".config")));
    let Some(base) = base else {
        return Ok(Theme::default());
    };
    load_theme_from(&base)
}

fn load_theme_from(base: &std::path::Path) -> Result<Theme, Box<dyn Error>> {
    for directory in ["pgnix", "chessdb"] {
        let path = base.join(directory).join("colors.conf");
        match fs::read_to_string(&path) {
            Ok(text) => {
                return Theme::parse(&text).map_err(|e| format!("{}: {e}", path.display()).into());
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("{}: {e}", path.display()).into()),
        }
    }
    Ok(Theme::default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn new_theme_takes_precedence_and_legacy_theme_is_supported() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = env::temp_dir().join(format!("pgnix-theme-{}-{nonce}", std::process::id()));
        fs::create_dir_all(base.join("chessdb")).unwrap();
        fs::write(base.join("chessdb/colors.conf"), "foreground=1").unwrap();
        assert_eq!(
            load_theme_from(&base).unwrap().foreground,
            UiColor::Indexed(1)
        );

        fs::create_dir_all(base.join("pgnix")).unwrap();
        fs::write(base.join("pgnix/colors.conf"), "foreground=2").unwrap();
        assert_eq!(
            load_theme_from(&base).unwrap().foreground,
            UiColor::Indexed(2)
        );
        fs::write(base.join("pgnix/colors.conf"), "foreground=invalid").unwrap();
        assert!(load_theme_from(&base).is_err());

        fs::remove_file(base.join("pgnix/colors.conf")).unwrap();
        fs::remove_file(base.join("chessdb/colors.conf")).unwrap();
        fs::remove_dir(base.join("pgnix")).unwrap();
        fs::remove_dir(base.join("chessdb")).unwrap();
        fs::remove_dir(base).unwrap();
    }
}
