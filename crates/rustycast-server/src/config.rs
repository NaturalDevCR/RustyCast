//! What has to be known before the database can be opened. Everything else is set in the panel.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use rustycast_downloads::memory::Memory;
use rustycast_downloads::web::Sites;
use serde::Deserialize;

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub data_dir: PathBuf,
    pub media_dir: PathBuf,
    pub listen: SocketAddr,
    /// Files analyzed at the same time.
    pub analysis_threads: usize,
    pub mdns: bool,
    /// Where the releases of the tools for downloads are read. Tests have their own.
    pub releases: String,
    /// The sites that are asked without yt-dlp. Tests have their own.
    pub sites: Sites,
    /// This program, if it can be run as `rustycast unpack`. Without it, the server itself unpacks
    /// archives, which can take 256 MB of memory.
    pub unpacker: Option<PathBuf>,
    /// Tells how much memory is left for the tools for downloads. Tests have their own.
    pub memory: Memory,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    media_dir: Option<PathBuf>,
    listen: Option<SocketAddr>,
    analysis_threads: Option<usize>,
    mdns: Option<bool>,
}

fn variable<T: std::str::FromStr>(
    env: &impl Fn(&str) -> Option<String>,
    name: &str,
) -> Result<Option<T>, String> {
    match env(name).filter(|v| !v.is_empty()) {
        Some(value) => {
            value.parse().map(Some).map_err(|_| format!("{name}: `{value}` is not valid"))
        }
        None => Ok(None),
    }
}

impl Config {
    /// Reads `config.toml` in the data folder. Environment variables take precedence.
    pub fn load(data_dir: &Path, env: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let path = data_dir.join("config.toml");
        let file: File = match std::fs::read_to_string(&path) {
            Ok(text) => toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => File::default(),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        Ok(Self {
            data_dir: data_dir.to_owned(),
            media_dir: variable(&env, "RUSTYCAST_MEDIA_DIR")?
                .or(file.media_dir)
                .map_or_else(|| data_dir.join("media"), |p: PathBuf| data_dir.join(p)),
            listen: variable(&env, "RUSTYCAST_LISTEN")?
                .or(file.listen)
                .unwrap_or_else(|| SocketAddr::from(([0, 0, 0, 0], 8000))),
            analysis_threads: variable(&env, "RUSTYCAST_ANALYSIS_THREADS")?
                .or(file.analysis_threads)
                .unwrap_or(cores.div_ceil(4))
                .clamp(1, 32),
            mdns: variable(&env, "RUSTYCAST_MDNS")?.or(file.mdns).unwrap_or(true),
            releases: variable(&env, "RUSTYCAST_RELEASES_URL")?
                .unwrap_or_else(|| "https://api.github.com".to_owned()),
            sites: variable(&env, "RUSTYCAST_SITES_URL")?
                .map_or_else(Sites::default, |url: String| Sites::at(&url)),
            unpacker: None,
            memory: Memory::system(),
        })
    }

    pub fn database(&self) -> PathBuf {
        self.data_dir.join("rustycast.db")
    }

    pub fn cache_dir(&self) -> PathBuf {
        self.data_dir.join("cache")
    }

    pub fn backup_dir(&self) -> PathBuf {
        self.data_dir.join("backups")
    }

    /// Deleted tracks. Outside the media folder, so that a scan does not find them.
    pub fn trash_dir(&self) -> PathBuf {
        self.data_dir.join("trash")
    }

    /// Programs and secrets of optional modules. Not part of backups.
    pub fn modules_dir(&self) -> PathBuf {
        self.data_dir.join("modules")
    }

    /// Where long downloads wait until they are split.
    pub fn recordings_dir(&self) -> PathBuf {
        self.data_dir.join("recordings")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn environment_wins_over_file_and_file_over_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let c = Config::load(dir.path(), |_| None).unwrap();
        assert_eq!((c.releases.as_str(), &c.unpacker), ("https://api.github.com", &None));
        assert_eq!((c.listen.port(), c.media_dir), (8000, dir.path().join("media")));
        std::fs::write(
            dir.path().join("config.toml"),
            "listen = \"[::]:9000\"\nmedia_dir = \"/music\"\n",
        )
        .unwrap();
        let env = |n: &str| (n == "RUSTYCAST_LISTEN").then(|| "127.0.0.1:7000".to_owned());
        let c = Config::load(dir.path(), env).unwrap();
        assert_eq!((c.listen.port(), c.media_dir), (7000, PathBuf::from("/music")));
        let env = |n: &str| (n == "RUSTYCAST_RELEASES_URL").then(|| "http://localhost:1".into());
        assert_eq!(Config::load(dir.path(), env).unwrap().releases, "http://localhost:1");
        assert!(
            Config::load(dir.path(), |n| (n == "RUSTYCAST_MDNS").then(|| "perhaps".into()))
                .is_err()
        );
        std::fs::write(dir.path().join("config.toml"), "lisen = 1").unwrap();
        assert!(Config::load(dir.path(), |_| None).unwrap_err().contains("lisen"));
    }
}
