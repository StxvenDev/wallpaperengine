//! Catálogo local, destinos de reproducción y configuración persistente.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    #[default]
    PerMonitor,
    Span,
}

/// Configuración del usuario. Las rutas del catálogo apuntan a los archivos originales.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub version: u32,
    pub library: Vec<PathBuf>,
    pub layout: Layout,
    pub assignments: BTreeMap<String, PathBuf>,
    pub span: Option<PathBuf>,
    pub fps: u32,
    pub quality: u32,
    pub pause_fullscreen: bool,
    pub low_battery: Option<u8>,
    pub autostart: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: 1,
            library: Vec::new(),
            layout: Layout::default(),
            assignments: BTreeMap::new(),
            span: None,
            fps: 30,
            quality: 100,
            pause_fullscreen: true,
            low_battery: Some(20),
            autostart: false,
        }
    }
}

impl Config {
    /// Devuelve la configuración predeterminada en la primera ejecución.
    pub fn load(path: &Path) -> Result<Self> {
        match fs::read(path) {
            Ok(bytes) => {
                let config: Self = serde_json::from_slice(&bytes)
                    .with_context(|| format!("Configuración JSON inválida: {}", path.display()))?;
                config.validate()?;
                Ok(config)
            }
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error).with_context(|| format!("No se pudo leer {}", path.display())),
        }
    }

    /// Reemplaza el JSON completo mediante un archivo temporal en el mismo volumen.
    pub fn save(&self, path: &Path) -> Result<()> {
        self.validate()?;
        let parent = path
            .parent()
            .context("Ruta de configuración sin directorio")?;
        fs::create_dir_all(parent)?;
        let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer_pretty(&mut temporary, self)?;
        temporary.write_all(b"\n")?;
        temporary.as_file().sync_all()?;
        temporary
            .persist(path)
            .with_context(|| format!("No se pudo guardar {}", path.display()))?;
        Ok(())
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            self.version == 1,
            "Versión de configuración no compatible: {}",
            self.version
        );
        ensure!(
            (1..=120).contains(&self.fps),
            "El límite de FPS debe estar entre 1 y 120"
        );
        ensure!(
            (25..=100).contains(&self.quality),
            "La calidad debe estar entre 25 y 100 %"
        );
        if self.low_battery.is_some_and(|value| value > 100) {
            bail!("El umbral de batería debe ser un porcentaje");
        }
        Ok(())
    }

    pub fn add(&mut self, file: PathBuf) {
        if !self.library.contains(&file) {
            self.library.push(file);
        }
    }

    /// Elimina referencias del catálogo y sus asignaciones. El archivo sigue en disco.
    pub fn remove(&mut self, file: &Path) {
        self.library.retain(|p| p != file);
        self.assignments.retain(|_, p| p != file);
        if self.span.as_deref() == Some(file) {
            self.span = None;
        }
    }
}

/// Ubicación por usuario que también usa el inicio automático.
pub fn config_path() -> Result<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA").context("No se encontró LOCALAPPDATA")?;
    Ok(PathBuf::from(base)
        .join("WallpaperEngine")
        .join("config.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_replaces_previous_file_and_removal_keeps_original() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let config_path = temp.path().join("preferences/config.json");
        let source = temp.path().join("fondo.png");
        fs::write(&source, b"fixture")?;
        let mut c = Config::load(&config_path)?;
        c.add(source.clone());
        c.add(source.clone());
        c.assignments.insert("monitor".into(), source.clone());
        c.span = Some(source.clone());
        c.save(&config_path)?;
        assert_eq!(Config::load(&config_path)?, c);
        c.remove(&source);
        c.save(&config_path)?;
        assert_eq!(Config::load(&config_path)?, Config::default());
        assert!(source.exists());
        Ok(())
    }

    #[test]
    fn refuses_unknown_version_and_invalid_json() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("config.json");
        for bytes in [r#"{"version":2}"#, "{"] {
            fs::write(&path, bytes)?;
            assert!(Config::load(&path).is_err());
            assert_eq!(fs::read_to_string(&path)?, bytes);
        }
        Ok(())
    }
}
