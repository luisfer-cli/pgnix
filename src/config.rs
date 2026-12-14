use std::{
    env,
    error::Error,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Config {
    pub engine_path: String,
    pub engine_depth: u8,
    pub engine_enabled: bool,
    pub engine_threads: u8,
    pub engine_hash_mb: u16,
    pub engine_multipv: u8,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            engine_path: String::new(),
            engine_depth: 18,
            engine_enabled: false,
            engine_threads: 1,
            engine_hash_mb: 64,
            engine_multipv: 3,
        }
    }
}

pub(crate) fn config_base() -> Option<PathBuf> {
    env::var_os("XDG_CONFIG_HOME")
        .filter(|value| Path::new(value).is_absolute())
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("HOME")
                .filter(|value| !value.is_empty())
                .map(|home| PathBuf::from(home).join(".config"))
        })
}

fn config_path() -> Result<PathBuf, Box<dyn Error>> {
    Ok(config_base()
        .ok_or("no se pudo determinar el directorio de configuración")?
        .join("pgnix")
        .join("config.conf"))
}

fn parse_config(text: &str) -> Result<Config, String> {
    let mut config = Config::default();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = line
            .split_once('=')
            .ok_or_else(|| format!("línea {}: se esperaba clave=valor", index + 1))?;
        let value = value.trim();
        match key.trim() {
            "engine_path" => config.engine_path = value.to_owned(),
            "engine_depth" => {
                config.engine_depth = value
                    .parse::<u8>()
                    .ok()
                    .filter(|n| (1..=64).contains(n))
                    .ok_or_else(|| {
                        format!("línea {}: engine_depth debe estar entre 1 y 64", index + 1)
                    })?;
            }
            "engine_enabled" => {
                config.engine_enabled = match value {
                    "true" => true,
                    "false" => false,
                    _ => {
                        return Err(format!(
                            "línea {}: engine_enabled debe ser true o false",
                            index + 1
                        ));
                    }
                };
            }
            "engine_threads" => {
                config.engine_threads = value
                    .parse::<u8>()
                    .ok()
                    .filter(|value| (1..=64).contains(value))
                    .ok_or_else(|| {
                        format!(
                            "línea {}: engine_threads debe estar entre 1 y 64",
                            index + 1
                        )
                    })?;
            }
            "engine_hash_mb" => {
                config.engine_hash_mb = value
                    .parse::<u16>()
                    .ok()
                    .filter(|value| (16..=4096).contains(value))
                    .ok_or_else(|| {
                        format!(
                            "línea {}: engine_hash_mb debe estar entre 16 y 4096",
                            index + 1
                        )
                    })?;
            }
            "engine_multipv" => {
                config.engine_multipv = value
                    .parse::<u8>()
                    .ok()
                    .filter(|value| (1..=8).contains(value))
                    .ok_or_else(|| {
                        format!("línea {}: engine_multipv debe estar entre 1 y 8", index + 1)
                    })?;
            }
            _ => {}
        }
    }
    Ok(config)
}

pub(crate) fn load() -> Result<Config, Box<dyn Error>> {
    let Some(base) = config_base() else {
        return Ok(Config::default());
    };
    load_from(&base.join("pgnix").join("config.conf"))
}

fn load_from(path: &Path) -> Result<Config, Box<dyn Error>> {
    match fs::read_to_string(path) {
        Ok(text) => {
            parse_config(&text).map_err(|error| format!("{}: {error}", path.display()).into())
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Config::default()),
        Err(error) => Err(format!("{}: {error}", path.display()).into()),
    }
}

pub(crate) fn save(config: &Config) -> Result<(), Box<dyn Error>> {
    save_to(&config_path()?, config)
}

fn save_to(path: &Path, config: &Config) -> Result<(), Box<dyn Error>> {
    if config.engine_path.contains(['\n', '\r']) {
        return Err("la ruta del motor no puede contener saltos de línea".into());
    }
    let directory = path.parent().ok_or("ruta de configuración inválida")?;
    fs::create_dir_all(directory)?;
    let previous = match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            return Err("la configuración no puede ser un enlace simbólico".into());
        }
        Ok(_) => {
            let text = fs::read_to_string(path)?;
            parse_config(&text).map_err(|error| format!("{}: {error}", path.display()))?;
            text
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error.into()),
    };
    let mut output = String::new();
    for line in previous.lines() {
        let key = line.split_once('=').map(|(key, _)| key.trim());
        if matches!(
            key,
            Some(
                "engine_path"
                    | "engine_depth"
                    | "engine_enabled"
                    | "engine_threads"
                    | "engine_hash_mb"
                    | "engine_multipv"
            )
        ) {
            continue;
        }
        output.push_str(line);
        output.push('\n');
    }
    output.push_str(&format!(
        "engine_path={}\nengine_depth={}\nengine_enabled={}\nengine_threads={}\nengine_hash_mb={}\nengine_multipv={}\n",
        config.engine_path,
        config.engine_depth,
        config.engine_enabled,
        config.engine_threads,
        config.engine_hash_mb,
        config.engine_multipv
    ));
    let (temp, mut file) = crate::temporary_file(directory)?;
    let result = (|| -> io::Result<()> {
        if let Ok(metadata) = fs::metadata(path) {
            file.set_permissions(metadata.permissions())?;
        }
        file.write_all(output.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn round_trip_preserves_unrelated_settings() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = env::temp_dir().join(format!("pgnix-config-{}-{nonce}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.conf");
        fs::write(&path, "# ajustes\nfuture_option=abc\nengine_depth=5\n").unwrap();
        let config = Config {
            engine_path: "/path/with spaces/engine".into(),
            engine_depth: 24,
            engine_enabled: false,
            engine_threads: 1,
            engine_hash_mb: 64,
            engine_multipv: 3,
        };
        save_to(&path, &config).unwrap();
        assert_eq!(load_from(&path).unwrap(), config);
        let output = fs::read_to_string(&path).unwrap();
        assert!(output.contains("# ajustes\nfuture_option=abc\n"));
        assert_eq!(output.matches("engine_depth=").count(), 1);
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn validates_configuration_and_defaults() {
        assert_eq!(parse_config("# vacío").unwrap(), Config::default());
        assert!(parse_config("engine_depth=0").is_err());
        assert!(parse_config("engine_depth=65").is_err());
        assert!(parse_config("engine_depth=no").is_err());
        assert!(parse_config("engine_enabled=yes").is_err());
        assert!(parse_config("engine_enabled=true").unwrap().engine_enabled);
        assert!(parse_config("engine_threads=0").is_err());
        assert!(parse_config("engine_hash_mb=8").is_err());
        assert!(parse_config("engine_multipv=9").is_err());
        assert!(parse_config("línea inválida").is_err());
    }
}
