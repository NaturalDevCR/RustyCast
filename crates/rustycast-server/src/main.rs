use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use clap::{Parser, Subcommand};
use rustycast_server::app::{App, ServerSettings, lock, random_token};
use rustycast_server::config::Config;
use rustycast_server::library::{CommentImportAction, import_comments_csv};
use rustycast_server::{backup, http, mdns, start};
use rustycast_store::{AccessPolicy, Store};
use tracing_subscriber::EnvFilter;

type Result<T, E = Box<dyn std::error::Error + Send + Sync>> = std::result::Result<T, E>;

/// Self-hosted radio with many stations.
#[derive(Parser)]
#[command(name = "rustycast", version)]
struct Cli {
    /// Folder for the database, settings and caches.
    #[arg(long, env = "RUSTYCAST_DATA_DIR", default_value = "data", global = true)]
    data_dir: PathBuf,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Start the server. This is what happens without a command.
    Run,
    /// Check whether the server on this machine answers.
    Healthcheck,
    /// Give a user a new random password and end their sessions.
    ResetPassword { name: String },
    /// Remove all access rules of the panel, in case nobody gets in any more.
    ResetAccess,
    /// Save the database, even while the server is running.
    Backup {
        /// Default: a new file in the folder for backups.
        file: Option<PathBuf>,
    },
    /// Replace the database with a backup. Stop the server first.
    Restore { file: PathBuf },
    /// Preview or import editorial comments of tracks from a CSV file.
    ImportComments {
        file: PathBuf,
        /// Write the comments to the database. Without this flag, only a preview is shown.
        #[arg(long)]
        apply: bool,
        /// Replace existing editorial comments that differ from the CSV.
        #[arg(long)]
        overwrite: bool,
        /// Import valid rows even if other rows fail validation.
        #[arg(long)]
        skip_invalid: bool,
    },
    /// Print the description of the API.
    Openapi,
    /// Used by the server itself, so that large archives do not take its memory.
    #[command(hide = true)]
    Unpack { archive: PathBuf, folder: PathBuf },
}

fn main() {
    let cli = Cli::parse();
    if let Some(Command::Unpack { archive, folder }) = &cli.command {
        // The server reads the reason from the last line. See `Tools::new`.
        if let Err(e) = rustycast_downloads::archive::unpack(archive, folder) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    if let Err(e) = run(cli) {
        eprintln!("Error: {e}");
        std::process::exit(1);
    }
}

fn run(cli: Cli) -> Result<()> {
    if matches!(cli.command, Some(Command::Openapi)) {
        println!("{}", http::openapi());
        return Ok(());
    }
    let mut config = Config::load(&cli.data_dir, |name| std::env::var(name).ok())?;
    match cli.command.unwrap_or(Command::Run) {
        Command::Run => {
            config.unpacker = std::env::current_exe().ok();
            serve(config)
        }
        Command::Healthcheck => healthcheck(&config),
        Command::ResetPassword { name } => {
            let store = existing(&config)?;
            let (user, _) = store.credentials(&name)?.ok_or("there is no user with this name")?;
            let password = random_token()[..16].to_owned();
            store.set_password(user.id, &http::hash_password(&password).map_err(|e| e.message)?)?;
            println!("New password for {}: {password}", user.name);
            Ok(())
        }
        Command::ResetAccess => {
            let store = existing(&config)?;
            let mut settings: ServerSettings = store.setting("server")?.unwrap_or_default();
            settings.panel_access = AccessPolicy::default();
            store.set_setting("server", &settings)?;
            println!("The panel accepts all addresses again as soon as the server is restarted.");
            Ok(())
        }
        Command::Backup { file } => {
            let store = existing(&config)?;
            let path = match file {
                Some(file) if file.exists() => return Err("this file already exists".into()),
                Some(file) => {
                    store.backup(&file)?;
                    Store::check(&file)?;
                    file
                }
                None => {
                    let info = backup::create(&store, &config).map_err(|e| e.message)?;
                    config.backup_dir().join(info.name)
                }
            };
            println!("{}", path.display());
            Ok(())
        }
        Command::Restore { file } => {
            let _lock = lock_data(&config.data_dir)?;
            let before = backup::restore(&config, &file).map_err(|e| e.to_string())?;
            println!("Restored. The previous database was saved as {}.", before.display());
            Ok(())
        }
        Command::ImportComments { file, apply, overwrite, skip_invalid } => {
            let store = existing(&config)?;
            let csv =
                std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
            let preview = import_comments_csv(&store, &csv, None, true, overwrite, skip_invalid)
                .map_err(|e| e.message)?;
            for r in preview.rows.iter().filter(|r| r.action == CommentImportAction::Invalid) {
                let id = r.track.map_or_else(|| "?".into(), |n| format!("#{n}"));
                eprintln!(
                    "Row {} ({id} {} — {}): {}",
                    r.row,
                    r.artist,
                    r.title,
                    r.problem.as_deref().unwrap_or("invalid")
                );
            }
            for r in preview.rows.iter().filter(|r| r.action == CommentImportAction::Protected) {
                println!(
                    "Protected row {} (#{} {} — {}): kept existing comment",
                    r.row,
                    r.track.unwrap_or_default(),
                    r.artist,
                    r.title
                );
            }
            if !apply {
                for r in preview
                    .rows
                    .iter()
                    .filter(|r| {
                        matches!(
                            r.action,
                            CommentImportAction::Create | CommentImportAction::Overwrite
                        )
                    })
                    .take(10)
                {
                    let verb = if r.action == CommentImportAction::Overwrite {
                        "overwrite"
                    } else {
                        "add"
                    };
                    println!(
                        "Preview [{verb}] #{}: {} — {} => {}",
                        r.track.unwrap_or_default(),
                        r.artist,
                        r.title,
                        r.comment
                    );
                }
                if preview.changed > 10 {
                    println!("... and {} more track(s) to update.", preview.changed - 10);
                }
                println!(
                    "Preview: {} rows ({} new, {} overwrite, {} protected, {} unchanged, {} invalid).",
                    preview.total,
                    preview.create,
                    preview.overwrite,
                    preview.protected,
                    preview.unchanged,
                    preview.invalid
                );
                println!("No changes were written. Re-run with --apply to save.");
                return Ok(());
            }
            let report = import_comments_csv(&store, &csv, None, false, overwrite, skip_invalid)
                .map_err(|e| e.message)?;
            println!(
                "Imported {} editorial comment(s) ({} new, {} overwritten, {} protected, {} unchanged, {} invalid).",
                report.changed,
                report.create,
                report.overwrite,
                report.protected,
                report.unchanged,
                report.invalid
            );
            Ok(())
        }
        Command::Openapi | Command::Unpack { .. } => unreachable!("handled above"),
    }
}

fn existing(config: &Config) -> Result<Store> {
    let path = config.database();
    if !path.exists() {
        return Err(format!("there is no database at {}", path.display()).into());
    }
    Ok(Store::open(path)?)
}

/// Two servers with the same data would destroy each other's work.
fn lock_data(data_dir: &Path) -> Result<std::fs::File> {
    std::fs::create_dir_all(data_dir).map_err(|e| format!("{}: {e}", data_dir.display()))?;
    let path = data_dir.join("lock");
    let file = std::fs::File::create(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    file.try_lock().map_err(|_| "a server is already running with this data folder")?;
    Ok(file)
}

fn healthcheck(config: &Config) -> Result<()> {
    let mut address = config.listen;
    if address.ip().is_unspecified() {
        address.set_ip(if address.is_ipv4() {
            [127, 0, 0, 1].into()
        } else {
            std::net::Ipv6Addr::LOCALHOST.into()
        });
    }
    let timeout = Duration::from_secs(5);
    let mut stream = std::net::TcpStream::connect_timeout(&address, timeout)?;
    stream.set_read_timeout(Some(timeout))?;
    write!(stream, "GET /healthz HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer)?;
    if answer.starts_with("HTTP/1.1 200") {
        Ok(())
    } else {
        Err("the server does not answer correctly".into())
    }
}

/// Whoever can read the log or the data folder is the owner and may create the first account.
fn offer_setup(app: &App) -> Result<()> {
    let file = app.config.data_dir.join("setup-code");
    let _ = std::fs::remove_file(&file);
    if app.store.has_users()? {
        return Ok(());
    }
    // Without characters that look alike.
    const LETTERS: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let code: String = rand::random::<[u8; 8]>()
        .iter()
        .map(|b| LETTERS[*b as usize % LETTERS.len()] as char)
        .collect();
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    writeln!(options.open(file)?, "{code}")?;
    *lock(&app.setup_code) = Some(code.clone());
    println!(
        "\n  Open the panel in a browser to create the first account.\n  Setup code: {code}\n"
    );
    Ok(())
}

async fn stop_signal() {
    let ctrl_c = tokio::signal::ctrl_c();
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let Ok(mut terminate) = signal(SignalKind::terminate()) else {
            let _ = ctrl_c.await;
            return;
        };
        tokio::select! { _ = ctrl_c => {}, _ = terminate.recv() => {} }
    }
    #[cfg(not(unix))]
    let _ = ctrl_c.await;
}

fn serve(config: Config) -> Result<()> {
    let filter = EnvFilter::try_from_env("RUSTYCAST_LOG")
        .unwrap_or_else(|_| EnvFilter::new("info,symphonia=error,lofty=error,mdns_sd=error"));
    // The system log adds the time by itself.
    let log = tracing_subscriber::fmt().with_env_filter(filter).with_target(false);
    if std::env::var_os("JOURNAL_STREAM").is_some() {
        log.without_time().with_ansi(false).init();
    } else {
        log.init();
    }
    let _lock = lock_data(&config.data_dir)?;
    let workers = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(2, 4);
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(workers).enable_all().build()?;
    let result = runtime.block_on(async {
        let app = App::new(config)?;
        let address = app.config.listen;
        let listener = tokio::net::TcpListener::bind(address)
            .await
            .map_err(|e| format!("cannot listen on {address}: {e}"))?;
        offer_setup(&app)?;
        start(&app).await?;
        let mdns = if app.config.mdns {
            mdns::announce(&app)
                .map_err(|e| tracing::warn!("not announced on the network: {e}"))
                .ok()
        } else {
            None
        };
        tracing::info!(version = env!("CARGO_PKG_VERSION"), "listening on http://{address}");
        let stopped = Arc::new(OnceLock::new());
        let begin = stopped.clone();
        let stop = async move {
            stop_signal().await;
            let _ = begin.set(Instant::now());
        };
        http::serve(app.clone(), listener, stop).await?;
        if let Some(mdns) = mdns {
            let _ = mdns.shutdown();
        }
        wait_for_threads(&app, *stopped.get_or_init(Instant::now)).await;
        Ok(())
    });
    runtime.shutdown_timeout(Duration::from_secs(2));
    result
}

/// Gives analysis and file operations a moment to finish. Counted from the signal, because the
/// server has already waited for its connections and for the download module: Docker ends everything
/// after ten seconds.
async fn wait_for_threads(app: &Arc<App>, stopped: Instant) {
    while Arc::strong_count(app) > 1 && stopped.elapsed() < Duration::from_secs(5) {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
