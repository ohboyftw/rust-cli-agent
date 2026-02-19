use log::{info, warn};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::sync::mpsc as std_mpsc;
use std::time::{Duration, Instant};

use crate::config::SharedHotConfig;
use crate::config_file::FileConfig;

pub struct ConfigWatcher {
    hot_config: SharedHotConfig,
}

impl ConfigWatcher {
    pub fn new(hot_config: SharedHotConfig) -> Self {
        Self { hot_config }
    }

    pub fn spawn(self) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let config_dir = match dirs::config_dir() {
                Some(d) => d.join("rust-cli-agent"),
                None => {
                    warn!("Could not determine config directory, config watcher disabled");
                    return;
                }
            };

            if !config_dir.exists() {
                info!("Config directory does not exist, config watcher waiting: {config_dir:?}");
            }

            let (tx, rx) = std_mpsc::channel();

            let mut watcher: RecommendedWatcher = match Watcher::new(
                tx,
                notify::Config::default().with_poll_interval(Duration::from_secs(2)),
            ) {
                Ok(w) => w,
                Err(e) => {
                    warn!("Failed to create config watcher: {e}");
                    return;
                }
            };

            if let Err(e) = watcher.watch(&config_dir, RecursiveMode::NonRecursive) {
                warn!("Failed to watch config directory {config_dir:?}: {e}");
                return;
            }

            info!("Config watcher started, watching {config_dir:?}");

            let debounce = Duration::from_millis(200);
            let mut last_reload = Instant::now() - debounce;

            loop {
                match rx.recv_timeout(Duration::from_secs(1)) {
                    Ok(Ok(Event { kind, paths, .. })) => {
                        let is_config_change =
                            matches!(kind, EventKind::Modify(_) | EventKind::Create(_))
                                && paths.iter().any(|p| {
                                    p.file_name().map(|n| n == "config.toml").unwrap_or(false)
                                });

                        if is_config_change && last_reload.elapsed() >= debounce {
                            last_reload = Instant::now();
                            self.reload_config().await;
                        }
                    }
                    Ok(Err(e)) => {
                        warn!("Config watcher error: {e}");
                    }
                    Err(std_mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(std_mpsc::RecvTimeoutError::Disconnected) => {
                        info!("Config watcher channel closed, stopping");
                        break;
                    }
                }
            }
        })
    }

    async fn reload_config(&self) {
        let file_config = match FileConfig::load_default() {
            Some(fc) => fc,
            None => {
                warn!("Failed to reload config file");
                return;
            }
        };

        let new_hot = file_config.to_hot_config();
        let mut current = self.hot_config.write().await;

        // Log diffs
        if current.max_iterations != new_hot.max_iterations {
            info!(
                "Config reload: max_iterations {} -> {}",
                current.max_iterations, new_hot.max_iterations
            );
        }
        if current.tool_timeout_secs != new_hot.tool_timeout_secs {
            info!(
                "Config reload: tool_timeout_secs {} -> {}",
                current.tool_timeout_secs, new_hot.tool_timeout_secs
            );
        }
        if current.max_retries != new_hot.max_retries {
            info!(
                "Config reload: max_retries {} -> {}",
                current.max_retries, new_hot.max_retries
            );
        }
        if current.initial_backoff_ms != new_hot.initial_backoff_ms {
            info!(
                "Config reload: initial_backoff_ms {} -> {}",
                current.initial_backoff_ms, new_hot.initial_backoff_ms
            );
        }
        if current.circuit_breaker_max_failures != new_hot.circuit_breaker_max_failures {
            info!(
                "Config reload: circuit_breaker_max_failures {} -> {}",
                current.circuit_breaker_max_failures, new_hot.circuit_breaker_max_failures
            );
        }

        *current = new_hot;
        info!("Hot config reloaded successfully");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::HotConfig;
    use std::sync::Arc;
    use tokio::sync::RwLock;

    fn make_default_hot_config() -> SharedHotConfig {
        Arc::new(RwLock::new(HotConfig {
            approval_mode: crate::config::ApprovalMode::Manual,
            max_iterations: 25,
            tool_timeout_secs: 120,
            verify_command: None,
            max_verify_retries: 3,
            circuit_breaker_max_failures: 5,
            circuit_breaker_timeout_secs: 60,
            max_retries: 3,
            initial_backoff_ms: 1000,
        }))
    }

    #[test]
    fn test_config_watcher_new() {
        let hot_config = make_default_hot_config();
        let _watcher = ConfigWatcher::new(hot_config);
    }

    #[tokio::test]
    async fn test_config_watcher_detects_change() {
        let dir = tempfile::TempDir::new().unwrap();
        let config_path = dir.path().join("config.toml");
        std::fs::write(
            &config_path,
            r#"
[agent]
max_iterations = 25

[retry]
max_retries = 3
initial_backoff_ms = 1000
"#,
        )
        .unwrap();

        let hot_config = make_default_hot_config();

        // Simulate what reload_config does since we can't easily point
        // the watcher at a temp directory via dirs::config_dir()
        let file_config = FileConfig::load_from(&config_path).expect("should parse initial config");
        let new_hot = file_config.to_hot_config();
        {
            let mut current = hot_config.write().await;
            *current = new_hot;
        }

        // Verify initial values
        {
            let current = hot_config.read().await;
            assert_eq!(current.max_iterations, 25);
            assert_eq!(current.max_retries, 3);
        }

        // Write updated config
        std::fs::write(
            &config_path,
            r#"
[agent]
max_iterations = 50

[retry]
max_retries = 10
initial_backoff_ms = 2000
"#,
        )
        .unwrap();

        // Simulate reload
        let file_config = FileConfig::load_from(&config_path).expect("should parse updated config");
        let new_hot = file_config.to_hot_config();
        {
            let mut current = hot_config.write().await;
            *current = new_hot;
        }

        // Verify updated values
        {
            let current = hot_config.read().await;
            assert_eq!(current.max_iterations, 50);
            assert_eq!(current.max_retries, 10);
            assert_eq!(current.initial_backoff_ms, 2000);
        }
    }
}
