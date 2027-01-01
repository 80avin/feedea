pub mod api;
pub mod app_db;
pub mod assets;
pub mod auth;
pub mod config;
pub mod dto;
pub mod engine;
pub mod memtrim;
pub mod proxy;

use config::Config;

#[derive(Clone)]
pub struct AppState {
    pub engine: engine::Engine,
    pub app_db: std::sync::Arc<tokio::sync::Mutex<app_db::AppDb>>,
    pub allow_private_proxy: bool,
}

pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Formats a timestamp like chrono's `to_rfc3339()` (`...T...+00:00`), or with a
/// space separator for news-flash's SQLite text format. The exact `+00:00` suffix
/// and 3/6/9-digit fraction are needed because our SQL compares these strings
/// lexicographically against rows written before the jiff port.
pub fn format_utc(ts: jiff::Timestamp, sep: char) -> String {
    use std::fmt::Write;
    let utc = ts.to_zoned_datetime(jiff::tz::TimeZone::UTC);
    let mut text = utc.strftime("%F").to_string();
    text.push(sep);
    text.push_str(&utc.strftime("%T").to_string());
    let nanos = utc.subsec_nanosecond();
    if nanos != 0 {
        if nanos % 1_000_000 == 0 {
            write!(text, ".{:03}", nanos / 1_000_000)
        } else if nanos % 1_000 == 0 {
            write!(text, ".{:06}", nanos / 1_000)
        } else {
            write!(text, ".{nanos:09}")
        }
        .expect("writing to a String cannot fail");
    }
    text.push_str("+00:00");
    text
}

pub async fn run(config: Config) -> anyhow::Result<()> {
    config.ensure_data_dir()?;
    let engine = engine::Engine::new(&config).await?;
    let app_db = std::sync::Arc::new(tokio::sync::Mutex::new(app_db::open(&config.data_dir)?));
    tokio::spawn(engine::sync::scheduler_loop(
        engine.clone(),
        app_db.clone(),
        engine::sync::DEFAULT_SYNC_INTERVAL,
    ));
    let trim_interval = std::time::Duration::from_secs(config.memory_trim_minutes * 60);
    if config.memory_trim_minutes > 0 {
        tokio::spawn(memtrim::trim_loop(trim_interval));
    }
    let state = AppState {
        engine,
        app_db,
        allow_private_proxy: config.allow_private_proxy,
    };
    auth::ensure_password_setup(&state).await?;
    let listener = tokio::net::TcpListener::bind((config.host.as_str(), config.port)).await?;
    tracing::info!(
        "feedea {} listening on {}",
        crate::version(),
        listener.local_addr()?
    );
    axum::serve(listener, api::router(state)).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn format_utc_matches_chrono_text_contract() {
        let ts: jiff::Timestamp = "2026-09-17T20:20:06.130Z".parse().unwrap();
        assert_eq!(crate::format_utc(ts, 'T'), "2026-09-17T20:20:06.130+00:00");
        assert_eq!(crate::format_utc(ts, ' '), "2026-09-17 20:20:06.130+00:00");
        let whole: jiff::Timestamp = "2026-09-17T20:20:06Z".parse().unwrap();
        assert_eq!(crate::format_utc(whole, 'T'), "2026-09-17T20:20:06+00:00");
    }
}
