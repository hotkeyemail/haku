//! Output format and filter for the services' log lines.

use std::io;

use thiserror::Error;
use tracing::Subscriber;
use tracing_subscriber::{EnvFilter, fmt::MakeWriter, util::SubscriberInitExt};

/// The filter used when `RUST_LOG` is unset.
const DEFAULT_FILTER: &str = "info";

/// How each log line is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogFormat {
    /// One JSON object per line, for log collectors. The default.
    Json,
    /// Human-readable lines, for local use.
    Text,
}

impl LogFormat {
    /// Reads the value of `HAKU_LOG_FORMAT`, where an absent value means JSON.
    ///
    /// # Errors
    ///
    /// Returns [`LoggingError::UnknownFormat`] for any value other than `json` or `text`.
    pub fn parse(value: Option<&str>) -> Result<Self, LoggingError> {
        match value {
            None | Some("json") => Ok(Self::Json),
            Some("text") => Ok(Self::Text),
            Some(_) => Err(LoggingError::UnknownFormat),
        }
    }
}

/// The logging settings a service reads at startup.
#[derive(Debug)]
pub struct Logging {
    format: LogFormat,
    filter: EnvFilter,
}

impl Logging {
    /// Reads the logging settings from the values of `HAKU_LOG_FORMAT` and `RUST_LOG`.
    ///
    /// An absent `RUST_LOG` means `info`.
    ///
    /// # Errors
    ///
    /// Returns an error when either value is not a valid setting.
    pub fn new(format: Option<&str>, filter: Option<&str>) -> Result<Self, LoggingError> {
        Ok(Self {
            format: LogFormat::parse(format)?,
            filter: EnvFilter::try_new(filter.unwrap_or(DEFAULT_FILTER))
                .map_err(LoggingError::InvalidFilter)?,
        })
    }

    /// Installs the process-wide subscriber, which writes to standard output.
    ///
    /// # Errors
    ///
    /// Returns [`LoggingError::AlreadyInstalled`] when a subscriber is already set.
    pub fn install(self) -> Result<(), LoggingError> {
        subscriber(self.format, self.filter, io::stdout)
            .try_init()
            .map_err(|_already_set| LoggingError::AlreadyInstalled)
    }
}

/// Logging settings that cannot be used.
#[derive(Debug, Error)]
pub enum LoggingError {
    /// `HAKU_LOG_FORMAT` names no format.
    #[error("HAKU_LOG_FORMAT must be json or text")]
    UnknownFormat,
    /// `RUST_LOG` is not a valid filter.
    #[error("RUST_LOG must be a valid log filter")]
    InvalidFilter(#[source] tracing_subscriber::filter::ParseError),
    /// Another subscriber is already installed.
    #[error("logging is already set up")]
    AlreadyInstalled,
}

/// Builds a subscriber that writes to `writer`.
fn subscriber<W>(
    format: LogFormat,
    filter: EnvFilter,
    writer: W,
) -> Box<dyn Subscriber + Send + Sync>
where
    W: for<'writer> MakeWriter<'writer> + Send + Sync + 'static,
{
    match format {
        LogFormat::Json => Box::new(
            tracing_subscriber::fmt()
                .json()
                .flatten_event(true)
                .with_writer(writer)
                .with_env_filter(filter)
                .finish(),
        ),
        LogFormat::Text => Box::new(
            tracing_subscriber::fmt()
                .with_writer(writer)
                .with_env_filter(filter)
                .finish(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use std::{
        io,
        sync::{Arc, Mutex},
    };

    use super::{LogFormat, Logging, subscriber};
    use tracing_subscriber::EnvFilter;

    /// Collects written log lines so a test can read them back.
    #[derive(Clone, Default)]
    struct Captured(Arc<Mutex<Vec<u8>>>);

    impl io::Write for Captured {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0
                .lock()
                .map_err(|_poisoned| io::Error::other("log buffer poisoned"))?
                .extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Captured {
        fn text(&self) -> String {
            self.0.lock().map_or_else(
                |_poisoned| String::new(),
                |bytes| String::from_utf8_lossy(&bytes).into_owned(),
            )
        }
    }

    fn capture(format: LogFormat, filter: &str, emit: impl FnOnce()) -> String {
        let captured = Captured::default();
        let writer = captured.clone();
        let subscriber = subscriber(format, EnvFilter::new(filter), move || writer.clone());
        tracing::subscriber::with_default(subscriber, emit);
        captured.text()
    }

    #[test]
    fn format_defaults_to_json_and_accepts_text() {
        assert_eq!(LogFormat::parse(None).ok(), Some(LogFormat::Json));
        assert_eq!(LogFormat::parse(Some("json")).ok(), Some(LogFormat::Json));
        assert_eq!(LogFormat::parse(Some("text")).ok(), Some(LogFormat::Text));
    }

    #[test]
    fn unknown_format_fails_with_the_setting_named() {
        let error = LogFormat::parse(Some("yaml")).err();
        assert_eq!(
            error.map(|error| error.to_string()).as_deref(),
            Some("HAKU_LOG_FORMAT must be json or text")
        );
    }

    #[test]
    fn invalid_filter_fails_at_startup() {
        assert!(Logging::new(None, Some("info=[")).is_err());
    }

    #[test]
    fn json_lines_carry_the_event_name_as_a_top_level_field() {
        let output = capture(LogFormat::Json, "info", || {
            tracing::warn!(event = "job.claimed", "claimed");
        });
        let line: serde_json::Value = serde_json::from_str(output.trim_end()).unwrap_or_default();
        assert_eq!(line["event"], "job.claimed");
        assert_eq!(line["level"], "WARN");
    }

    #[test]
    fn text_lines_are_not_json() {
        let output = capture(LogFormat::Text, "info", || {
            tracing::info!(event = "x.y", "text");
        });
        assert!(output.contains("text"), "{output}");
        assert!(serde_json::from_str::<serde_json::Value>(output.trim_end()).is_err());
    }

    #[test]
    fn unset_filter_logs_info_and_not_debug() {
        let logging = Logging::new(None, None);
        assert!(logging.is_ok());
        let output = capture(LogFormat::Text, "info", || {
            tracing::debug!("hidden");
            tracing::info!("shown");
        });
        assert!(
            output.contains("shown") && !output.contains("hidden"),
            "{output}"
        );
    }
}
