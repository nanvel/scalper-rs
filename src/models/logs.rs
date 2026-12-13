use super::sound::Sound;
use super::timestamp::Timestamp;
use console::{Term, style};
use std::sync::mpsc::Receiver;

/// How long the most recent log message stays visible in the window.
pub const RECENT_LOG_MS: u64 = 5_000;

#[derive(Debug, Clone)]
pub enum LogLevel {
    Info,
    Warning,
    Error(String), // message
}

/// Errors that need attention stay here until dismissed. Short-lived warnings only
/// show in the toast.
#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    Ok,
    Critical(String),
}

#[derive(Debug, Clone)]
pub struct Log {
    pub level: LogLevel,
    pub message: String,
    pub sound: Option<Sound>,
    pub created_at: Timestamp,
}

impl Log {
    pub fn new(level: LogLevel, message: String, sound: Option<Sound>) -> Self {
        Log {
            level,
            message,
            sound,
            created_at: Timestamp::now(),
        }
    }
}

pub struct LogManager {
    receiver: Receiver<Log>,
    term: Term,
    status: Status,
    with_sound: bool,
    last_log: Option<Log>,
}

impl LogManager {
    pub fn new(receiver: Receiver<Log>, term: Term, with_sound: bool) -> Self {
        LogManager {
            receiver,
            term,
            status: Status::Ok,
            with_sound,
            last_log: None,
        }
    }

    pub fn set_with_sound(&mut self, with_sound: bool) {
        self.with_sound = with_sound;
    }

    pub fn log_info(&self, message: &str) {
        let _ = self.term.write_line(&format!(
            "{} {} {}",
            style("[INFO]").green(),
            Timestamp::now().to_utc_string(),
            message
        ));
    }

    pub fn log_warning(&self, message: &str) {
        let _ = self.term.write_line(&format!(
            "{} {} {}",
            style("[WARNING]").yellow(),
            Timestamp::now().to_utc_string(),
            message
        ));
    }

    pub fn log_error(&self, message: &str) {
        let _ = self.term.write_line(&format!(
            "{} {} {}",
            style("[ERROR]").red(),
            Timestamp::now().to_utc_string(),
            message
        ));
    }

    pub fn status(&self) -> Status {
        self.status.clone()
    }

    /// Clears a sticky error once the user has seen it.
    pub fn dismiss(&mut self) {
        self.status = Status::Ok;
    }

    /// The most recent log message, if it arrived less than `RECENT_LOG_MS` before `now`.
    pub fn recent_log(&self, now: Timestamp) -> Option<&Log> {
        self.last_log.as_ref().filter(|log| {
            now.milliseconds()
                .saturating_sub(log.created_at.milliseconds())
                < RECENT_LOG_MS
        })
    }

    pub fn consume(&mut self) {
        while let Ok(alert) = self.receiver.try_recv() {
            self.last_log = Some(alert.clone());
            match alert.level {
                LogLevel::Info => {
                    self.log_info(&alert.message);
                }
                LogLevel::Warning => {
                    self.log_warning(&alert.message);
                }
                LogLevel::Error(message) => {
                    self.log_error(&alert.message);
                    self.status = Status::Critical(message);
                }
            }
            if self.with_sound
                && let Some(sound) = alert.sound
            {
                let sound_clone = sound.clone();
                std::thread::spawn(move || {
                    // A missing sound is not worth a log line.
                    let _ = sound_clone.play();
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn recent_log_expires() {
        let (sender, receiver) = mpsc::channel();
        let mut manager = LogManager::new(receiver, Term::stdout(), false);
        assert!(manager.recent_log(Timestamp::now()).is_none());

        let log = Log::new(LogLevel::Error("SL".to_string()), "boom".to_string(), None);
        let created = log.created_at.milliseconds();
        sender.send(log).unwrap();
        manager.consume();

        let recent = manager.recent_log(Timestamp::from_milliseconds(created + 1_000));
        assert_eq!(recent.map(|l| l.message.as_str()), Some("boom"));
        assert!(
            manager
                .recent_log(Timestamp::from_milliseconds(created + RECENT_LOG_MS))
                .is_none()
        );
    }

    #[test]
    fn warnings_do_not_change_status() {
        let (sender, receiver) = mpsc::channel();
        let mut manager = LogManager::new(receiver, Term::stdout(), false);
        let warning = LogLevel::Warning;
        sender
            .send(Log::new(warning, "w".to_string(), None))
            .unwrap();
        manager.consume();
        assert_eq!(manager.status(), Status::Ok);
    }

    #[test]
    fn errors_stay_until_dismissed() {
        let (sender, receiver) = mpsc::channel();
        let mut manager = LogManager::new(receiver, Term::stdout(), false);
        let error = LogLevel::Error("SL HIT".to_string());
        sender.send(Log::new(error, "e".to_string(), None)).unwrap();
        manager.consume();
        assert_eq!(manager.status(), Status::Critical("SL HIT".to_string()));
        assert_eq!(manager.status(), Status::Critical("SL HIT".to_string()));
        manager.dismiss();
        assert_eq!(manager.status(), Status::Ok);
    }
}
